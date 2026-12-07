//! Catálogo SQLite: abertura segura, migrações, backup e verificação de integridade.

mod edits;
mod queries;
pub use edits::*;
pub use queries::*;

use crate::{Error, Result, now_rfc3339};
use rusqlite::{Connection, OpenFlags, params};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Versão de esquema que este binário entende.
pub const SCHEMA_VERSION: i64 = 2;

const MIGRATIONS: &[&str] = &[include_str!("schema_v1.sql"), include_str!("schema_v2.sql")];

pub struct Catalog {
    pub(crate) conn: Connection,
    path: PathBuf,
}

impl Catalog {
    /// Abre (ou cria) o catálogo no caminho escolhido pelo usuário.
    ///
    /// - WAL: leituras concorrentes e recuperação após encerramento inesperado;
    /// - `synchronous=NORMAL` com WAL: sem corromper o banco em queda de energia;
    /// - chaves estrangeiras ativas.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        let mut cat = Catalog {
            conn,
            path: path.to_path_buf(),
        };
        cat.migrate()?;
        cat.recover_interrupted()?;
        Ok(cat)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn migrate(&mut self) -> Result<()> {
        let current: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        if current > SCHEMA_VERSION {
            return Err(Error::SchemaTooNew {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }
        for (idx, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (idx + 1) as i64)?;
            if idx == 0 {
                seed_v1(&tx)?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    /// Tarefas que estavam "em andamento" quando o app fechou viram "interrompidas".
    fn recover_interrupted(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE import_sessions SET status = 'interrupted', finished_at = ?1 WHERE status = 'running'",
            params![now_rfc3339()],
        )?;
        self.conn.execute(
            "UPDATE export_jobs SET status = 'interrupted' WHERE status = 'running'",
            [],
        )?;
        Ok(())
    }

    /// `PRAGMA integrity_check` + chaves estrangeiras. Retorna lista vazia se tudo OK.
    pub fn integrity_check(&self) -> Result<Vec<String>> {
        let mut problems = Vec::new();
        let mut stmt = self.conn.prepare("PRAGMA integrity_check")?;
        for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let line = row?;
            if line != "ok" {
                problems.push(line);
            }
        }
        let mut fk = self.conn.prepare("PRAGMA foreign_key_check")?;
        for row in fk.query_map([], |r| {
            Ok(format!(
                "chave estrangeira inválida em {}",
                r.get::<_, String>(0)?
            ))
        })? {
            problems.push(row?);
        }
        Ok(problems)
    }

    /// Backup consistente (API de backup do SQLite) para `dir`, com nome datado.
    /// Grava em temporário e renomeia; mantém os `keep` mais recentes.
    pub fn backup_to(&self, dir: &Path, keep: usize) -> Result<PathBuf> {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        let stamp = time::OffsetDateTime::now_utc()
            .format(time::macros::format_description!(
                "[year][month][day]-[hour][minute][second]"
            ))
            .unwrap_or_default();
        let final_path = dir.join(format!("photoflow-catalog-{stamp}.pfcat"));
        let tmp_path = dir.join(format!(".photoflow-catalog-{stamp}.part"));
        {
            let mut dst = Connection::open(&tmp_path)?;
            let backup = rusqlite::backup::Backup::new(&self.conn, &mut dst)?;
            backup.run_to_completion(256, Duration::from_millis(5), None)?;
        }
        // valida a cópia antes de publicá-la
        {
            let check = Connection::open_with_flags(&tmp_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let res: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            if res != "ok" {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(Error::Integrity(format!("backup inválido: {res}")));
            }
        }
        std::fs::rename(&tmp_path, &final_path).map_err(|e| Error::io(&final_path, e))?;
        prune_backups(dir, keep);
        Ok(final_path)
    }
}

fn prune_backups(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("photoflow-catalog-") && n.ends_with(".pfcat"))
        })
        .collect();
    backups.sort();
    while backups.len() > keep {
        let old = backups.remove(0);
        let _ = std::fs::remove_file(old);
    }
}

/// Perfis de exportação iniciais (configurações; o motor de exportação é a Fase 5).
fn seed_v1(tx: &rusqlite::Transaction) -> Result<()> {
    let now = now_rfc3339();
    let profiles = [
        (
            "Esportivo Full",
            serde_json::json!({"format":"jpeg","quality":92,"resize":null,"allow_upscale":false,"watermark":true,"color_space":"sRGB","metadata":{"exif":true,"iptc":true,"xmp":true,"strip_gps":false},"rename":"{original}"}),
        ),
        (
            "Instagram",
            serde_json::json!({"format":"jpeg","quality":88,"resize":{"mode":"long_edge","pixels":1350},"allow_upscale":false,"watermark":true,"color_space":"sRGB","metadata":{"exif":false,"iptc":true,"xmp":false,"strip_gps":true},"rename":"{original}"}),
        ),
        (
            "Entrega HD",
            serde_json::json!({"format":"jpeg","quality":90,"resize":{"mode":"long_edge","pixels":2048},"allow_upscale":false,"watermark":false,"color_space":"sRGB","metadata":{"exif":true,"iptc":true,"xmp":true,"strip_gps":false},"rename":"{original}"}),
        ),
        (
            "Sem marca d'água",
            serde_json::json!({"format":"jpeg","quality":95,"resize":null,"allow_upscale":false,"watermark":false,"color_space":"sRGB","metadata":{"exif":true,"iptc":true,"xmp":true,"strip_gps":false},"rename":"{original}"}),
        ),
    ];
    for (name, settings) in profiles {
        tx.execute(
            "INSERT INTO export_profiles (id, name, builtin, settings_json, created_at, updated_at) VALUES (?1, ?2, 1, ?3, ?4, ?4)",
            params![uuid::Uuid::now_v7().to_string(), name, settings.to_string(), now],
        )?;
    }
    tx.execute(
        "INSERT INTO collections (id, name, is_favorites, created_at) VALUES (?1, 'Favoritas', 1, ?2)",
        params![uuid::Uuid::now_v7().to_string(), now],
    )?;
    Ok(())
}
