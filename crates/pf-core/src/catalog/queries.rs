use super::Catalog;
use crate::{Error, Result, now_rfc3339};
use rusqlite::{OptionalExtension, params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct FolderRow {
    pub id: String,
    pub path: String,
    pub managed: bool,
    pub added_at: String,
    pub photo_count: i64,
    pub missing_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderRemovalInfo {
    pub path: String,
    pub photos: i64,
    /// Fotos com edição gravada.
    pub edited: i64,
    /// Fotos com estrelas, seleção/rejeição ou rótulo de cor.
    pub marked: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRow {
    pub id: String,
    pub name: String,
    pub event_date: Option<String>,
    pub location: String,
    pub photo_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhotoRow {
    pub id: String,
    pub folder_id: String,
    pub abs_path: String,
    pub file_name: String,
    pub format: String,
    pub is_raw: bool,
    pub size_bytes: i64,
    pub capture_time: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<i64>,
    pub exposure_time: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub rating: i64,
    pub flag: i64,
    pub event_id: Option<String>,
    pub missing: bool,
    pub content_hash: String,
    /// Caminhos absolutos das prévias (None enquanto não forem geradas).
    pub thumb_path: Option<String>,
    pub preview_path: Option<String>,
    /// Versão de edição atual (None = nunca revelada no PhotoFlow).
    pub edit_version: Option<i64>,
}

/// Foto que precisa de prévia.
#[derive(Debug, Clone)]
pub struct PreviewJob {
    pub id: String,
    pub abs_path: String,
    pub format: String,
    pub content_hash: String,
    /// Orientação EXIF (1–8), se conhecida.
    pub orientation: Option<i64>,
}

/// Prévias geradas para uma foto: (caminho relativo, largura, altura).
#[derive(Debug, Clone)]
pub struct PreviewResult {
    pub photo_id: String,
    pub content_hash: String,
    pub standard: (String, u32, u32),
    pub thumb: (String, u32, u32),
    /// Dimensões reais do sensor, informadas pelo LibRaw (só RAW).
    pub raw_dims: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CatalogStats {
    pub photos: i64,
    pub raw: i64,
    pub folders: i64,
    pub events: i64,
    pub total_bytes: i64,
    pub missing: i64,
    pub duplicate_groups: i64,
    pub picked: i64,
    pub rejected: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CullCounts {
    pub total: i64,
    pub picked: i64,
    pub rejected: i64,
    pub unflagged: i64,
    pub rated: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportSessionRow {
    pub id: String,
    pub source_path: String,
    pub mode: String,
    pub dest_path: Option<String>,
    pub status: String,
    pub files_found: i64,
    pub files_imported: i64,
    pub duplicates: i64,
    pub errors: i64,
    pub started_at: String,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoQuery {
    pub folder_id: Option<String>,
    pub event_id: Option<String>,
    pub search: Option<String>,
    pub min_rating: Option<i64>,
    pub flag: Option<i64>,
    /// Somente fotos sem estrelas.
    pub unrated: Option<bool>,
    /// Esconde as rejeitadas.
    pub exclude_rejected: Option<bool>,
    pub only_duplicates: Option<bool>,
    pub sort: Option<String>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhotoPage {
    pub total: i64,
    pub items: Vec<PhotoRow>,
}

/// Dados de uma foto a inserir (produzidos pelo importador).
#[derive(Debug, Clone)]
pub struct NewPhoto {
    pub folder_id: String,
    pub rel_path: String,
    pub file_name: String,
    pub format: &'static str,
    pub is_raw: bool,
    pub size_bytes: i64,
    pub file_modified_at: Option<String>,
    pub content_hash: String,
    pub meta: crate::metadata::BasicMetadata,
    pub event_id: Option<String>,
    pub import_session_id: String,
}

impl Catalog {
    // ---------------------------------------------------------------- pastas
    pub fn upsert_folder(&self, path: &Path, managed: bool) -> Result<String> {
        let p = path.to_string_lossy().to_string();
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM folders WHERE path = ?1", params![p], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        {
            return Ok(id);
        }
        let id = uuid::Uuid::now_v7().to_string();
        self.conn.execute(
            "INSERT INTO folders (id, path, managed, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, p, managed as i64, now_rfc3339()],
        )?;
        Ok(id)
    }

    pub fn list_folders(&self) -> Result<Vec<FolderRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.path, f.managed, f.added_at,
                    (SELECT count(*) FROM photos p WHERE p.folder_id = f.id),
                    (SELECT count(*) FROM photos p WHERE p.folder_id = f.id AND p.missing = 1)
             FROM folders f ORDER BY f.path",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(FolderRow {
                id: r.get(0)?,
                path: r.get(1)?,
                managed: r.get::<_, i64>(2)? == 1,
                added_at: r.get(3)?,
                photo_count: r.get(4)?,
                missing_count: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// O que se perde ao tirar uma pasta do catálogo (para a confirmação).
    pub fn folder_removal_info(&self, folder_id: &str) -> Result<FolderRemovalInfo> {
        let r = self.conn.query_row(
            "SELECT f.path,
                    (SELECT count(*) FROM photos p WHERE p.folder_id = f.id),
                    (SELECT count(*) FROM photos p WHERE p.folder_id = f.id AND p.current_edit_version IS NOT NULL),
                    (SELECT count(*) FROM photos p WHERE p.folder_id = f.id AND (p.rating > 0 OR p.flag <> 0 OR p.color_label IS NOT NULL))
             FROM folders f WHERE f.id = ?1",
            params![folder_id],
            |r| {
                Ok(FolderRemovalInfo {
                    path: r.get(0)?,
                    photos: r.get(1)?,
                    edited: r.get(2)?,
                    marked: r.get(3)?,
                })
            },
        );
        match r {
            Ok(i) => Ok(i),
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                Err(Error::Other("pasta não encontrada no catálogo".into()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Tira uma pasta do catálogo: as fotos dela, edições, marcações e prévias somem do
    /// catálogo e o cache de prévias delas é apagado. **Nenhum arquivo da pasta é tocado**;
    /// importar a pasta de novo traz as fotos de volta (sem as edições).
    pub fn remove_folder(&self, folder_id: &str) -> Result<FolderRemovalInfo> {
        let info = self.folder_removal_info(folder_id)?;
        let importing: i64 = self.conn.query_row(
            "SELECT count(*) FROM import_sessions WHERE status = 'running'",
            [],
            |r| r.get(0),
        )?;
        if importing > 0 {
            return Err(Error::Other(
                "há uma importação em andamento; espere terminar para remover a pasta".into(),
            ));
        }
        let exporting: i64 = self.conn.query_row(
            "SELECT count(*) FROM export_history h
               JOIN export_jobs j ON j.id = h.job_id
               JOIN photos p ON p.id = h.photo_id
             WHERE p.folder_id = ?1 AND h.status = 'pending'
               AND j.status IN ('queued', 'running', 'paused', 'interrupted')",
            params![folder_id],
            |r| r.get(0),
        )?;
        if exporting > 0 {
            return Err(Error::Other(format!(
                "{exporting} foto(s) desta pasta estão numa exportação não concluída; termine ou exclua a exportação antes"
            )));
        }
        let tx = self.conn.unchecked_transaction()?;
        let stale: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT v.cache_path FROM previews v JOIN photos p ON p.id = v.photo_id WHERE p.folder_id = ?1",
            )?;
            st.query_map(params![folder_id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        // Tabelas filhas (edições, metadados, prévias, coleções, histórico de exportação)
        // saem por ON DELETE CASCADE.
        tx.execute(
            "DELETE FROM photos WHERE folder_id = ?1",
            params![folder_id],
        )?;
        tx.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])?;
        tx.commit()?;
        // Só arquivos dentro da pasta de prévias do catálogo (nunca um caminho absoluto
        // ou com "..").
        let dir = crate::previews::previews_dir(self.path());
        for rel in stale {
            let r = Path::new(&rel);
            if r.is_relative()
                && r.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                let _ = std::fs::remove_file(dir.join(r));
            }
        }
        Ok(info)
    }

    fn folder_path(&self, folder_id: &str) -> Result<PathBuf> {
        let p: String = self.conn.query_row(
            "SELECT path FROM folders WHERE id = ?1",
            params![folder_id],
            |r| r.get(0),
        )?;
        Ok(PathBuf::from(p))
    }

    // ---------------------------------------------------------------- eventos
    pub fn create_event(
        &self,
        name: &str,
        event_date: Option<&str>,
        location: &str,
    ) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 200 {
            return Err(Error::Other("Nome do evento inválido".into()));
        }
        if let Some(d) = event_date {
            time::Date::parse(d, time::macros::format_description!("[year]-[month]-[day]"))
                .map_err(|_| Error::Other("Data do evento inválida (use AAAA-MM-DD)".into()))?;
        }
        let id = uuid::Uuid::now_v7().to_string();
        self.conn.execute(
            "INSERT INTO events (id, name, event_date, location, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, event_date, location.trim(), now_rfc3339()],
        )?;
        Ok(id)
    }

    pub fn list_events(&self) -> Result<Vec<EventRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.id, e.name, e.event_date, e.location, (SELECT count(*) FROM photos p WHERE p.event_id = e.id)
             FROM events e ORDER BY e.event_date DESC, e.name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(EventRow {
                id: r.get(0)?,
                name: r.get(1)?,
                event_date: r.get(2)?,
                location: r.get(3)?,
                photo_count: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn assign_event(&self, photo_ids: &[String], event_id: Option<&str>) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare("UPDATE photos SET event_id = ?1 WHERE id = ?2")?;
            for id in photo_ids {
                n += stmt.execute(params![event_id, id])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    // ---------------------------------------------------------------- fotos
    pub fn find_photo_by_hash(&self, hash: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM photos WHERE content_hash = ?1 LIMIT 1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn photo_exists_at(&self, folder_id: &str, rel_path: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM photos WHERE folder_id = ?1 AND rel_path = ?2",
                params![folder_id, rel_path],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Insere um lote numa única transação (muito mais rápido no SQLite).
    pub fn insert_photos(&self, batch: &[NewPhoto]) -> Result<Vec<String>> {
        let tx = self.conn.unchecked_transaction()?;
        let now = now_rfc3339();
        let mut ids = Vec::with_capacity(batch.len());
        {
            let mut stmt = tx.prepare(
                "INSERT INTO photos (id, folder_id, rel_path, file_name, format, is_raw, size_bytes, file_modified_at,
                    content_hash, capture_time, camera_make, camera_model, lens, iso, exposure_time, f_number,
                    focal_length, width, height, orientation, event_id, import_session_id, imported_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
            )?;
            let mut meta_stmt =
                tx.prepare("INSERT OR REPLACE INTO metadata (photo_id, namespace, key, value) VALUES (?1, 'exif', ?2, ?3)")?;
            for p in batch {
                let id = uuid::Uuid::now_v7().to_string();
                let m = &p.meta;
                stmt.execute(params![
                    id,
                    p.folder_id,
                    p.rel_path,
                    p.file_name,
                    p.format,
                    p.is_raw as i64,
                    p.size_bytes,
                    p.file_modified_at,
                    p.content_hash,
                    m.capture_time,
                    m.camera_make,
                    m.camera_model,
                    m.lens,
                    m.iso,
                    m.exposure_time,
                    m.f_number,
                    m.focal_length,
                    m.width,
                    m.height,
                    m.orientation,
                    p.event_id,
                    p.import_session_id,
                    now
                ])?;
                for (k, v) in &m.extra {
                    meta_stmt.execute(params![id, k, v])?;
                }
                ids.push(id);
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn list_photos(&self, q: &PhotoQuery) -> Result<PhotoPage> {
        let mut where_ = vec!["1=1".to_string()];
        let mut args: Vec<Value> = Vec::new();
        if let Some(f) = &q.folder_id {
            where_.push("p.folder_id = ?".into());
            args.push(f.clone().into());
        }
        if let Some(e) = &q.event_id {
            where_.push("p.event_id = ?".into());
            args.push(e.clone().into());
        }
        if let Some(s) = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            where_.push("p.file_name LIKE ? ESCAPE '\\' COLLATE NOCASE".into());
            let esc = s
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            args.push(format!("%{esc}%").into());
        }
        if let Some(r) = q.min_rating {
            where_.push("p.rating >= ?".into());
            args.push(r.into());
        }
        if let Some(f) = q.flag {
            where_.push("p.flag = ?".into());
            args.push(f.into());
        }
        if q.unrated == Some(true) {
            where_.push("p.rating = 0".into());
        }
        if q.exclude_rejected == Some(true) {
            where_.push("p.flag <> -1".into());
        }
        if q.only_duplicates == Some(true) {
            where_.push("p.content_hash IN (SELECT content_hash FROM photos GROUP BY content_hash HAVING count(*) > 1)".into());
        }
        let order = match q.sort.as_deref() {
            Some("name") => "p.file_name COLLATE NOCASE, p.id",
            Some("imported") => "p.imported_at DESC, p.id",
            Some("size") => "p.size_bytes DESC, p.id",
            _ => "coalesce(p.capture_time, p.file_modified_at) , p.file_name COLLATE NOCASE",
        };
        let where_sql = where_.join(" AND ");
        let total: i64 = self.conn.query_row(
            &format!("SELECT count(*) FROM photos p WHERE {where_sql}"),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        let limit = q.limit.unwrap_or(200).clamp(1, 2000);
        let offset = q.offset.unwrap_or(0).max(0);
        let sql = format!(
            "SELECT p.id, p.folder_id, f.path, p.rel_path, p.file_name, p.format, p.is_raw, p.size_bytes, p.capture_time,
                    p.camera_model, p.lens, p.iso, p.exposure_time, p.f_number, p.focal_length, p.width, p.height,
                    p.rating, p.flag, p.event_id, p.missing, p.content_hash,
                    (SELECT v.cache_path FROM previews v WHERE v.photo_id = p.id AND v.size = 'thumb' AND v.content_hash = p.content_hash),
                    (SELECT v.cache_path FROM previews v WHERE v.photo_id = p.id AND v.size = 'standard' AND v.content_hash = p.content_hash),
                    p.current_edit_version
             FROM photos p JOIN folders f ON f.id = p.folder_id
             WHERE {where_sql} ORDER BY {order} LIMIT {limit} OFFSET {offset}"
        );
        let previews = crate::previews::previews_dir(self.path());
        let abs =
            |rel: Option<String>| rel.map(|r| previews.join(r).to_string_lossy().into_owned());
        let mut stmt = self.conn.prepare(&sql)?;
        let items = stmt
            .query_map(params_from_iter(args.iter()), |r| {
                let folder: String = r.get(2)?;
                let rel: String = r.get(3)?;
                Ok(PhotoRow {
                    id: r.get(0)?,
                    folder_id: r.get(1)?,
                    abs_path: Path::new(&folder).join(rel).to_string_lossy().into_owned(),
                    file_name: r.get(4)?,
                    format: r.get(5)?,
                    is_raw: r.get::<_, i64>(6)? == 1,
                    size_bytes: r.get(7)?,
                    capture_time: r.get(8)?,
                    camera_model: r.get(9)?,
                    lens: r.get(10)?,
                    iso: r.get(11)?,
                    exposure_time: r.get(12)?,
                    f_number: r.get(13)?,
                    focal_length: r.get(14)?,
                    width: r.get(15)?,
                    height: r.get(16)?,
                    rating: r.get(17)?,
                    flag: r.get(18)?,
                    event_id: r.get(19)?,
                    missing: r.get::<_, i64>(20)? == 1,
                    content_hash: r.get(21)?,
                    thumb_path: abs(r.get(22)?),
                    preview_path: abs(r.get(23)?),
                    edit_version: r.get(24)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(PhotoPage { total, items })
    }

    /// Grava a nota (0–5) de várias fotos numa transação. Devolve quantas mudaram.
    pub fn set_rating(&self, photo_ids: &[String], rating: i64) -> Result<usize> {
        if !(0..=5).contains(&rating) {
            return Err(crate::error::Error::Other(format!(
                "nota inválida: {rating}"
            )));
        }
        self.update_many(photo_ids, "rating", rating)
    }

    /// Grava a marcação (-1 rejeitada, 0 sem marca, 1 selecionada) de várias fotos.
    pub fn set_flag(&self, photo_ids: &[String], flag: i64) -> Result<usize> {
        if !(-1..=1).contains(&flag) {
            return Err(crate::error::Error::Other(format!(
                "marcação inválida: {flag}"
            )));
        }
        self.update_many(photo_ids, "flag", flag)
    }

    fn update_many(&self, photo_ids: &[String], column: &'static str, value: i64) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut changed = 0;
        {
            let mut stmt = tx.prepare(&format!(
                "UPDATE photos SET {column} = ?1 WHERE id = ?2 AND {column} <> ?1"
            ))?;
            for id in photo_ids {
                changed += stmt.execute(rusqlite::params![value, id])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Placar da triagem dentro de um recorte (pasta/evento/busca), ignorando filtros de nota/marcação.
    pub fn cull_counts(&self, q: &PhotoQuery) -> Result<CullCounts> {
        let scope = PhotoQuery {
            folder_id: q.folder_id.clone(),
            event_id: q.event_id.clone(),
            search: q.search.clone(),
            only_duplicates: q.only_duplicates,
            ..Default::default()
        };
        let count = |extra: PhotoQuery| -> Result<i64> {
            Ok(self
                .list_photos(&PhotoQuery {
                    limit: Some(1),
                    ..extra
                })?
                .total)
        };
        let mut c = CullCounts {
            picked: count(PhotoQuery {
                flag: Some(1),
                ..scope.clone()
            })?,
            rejected: count(PhotoQuery {
                flag: Some(-1),
                ..scope.clone()
            })?,
            unflagged: count(PhotoQuery {
                flag: Some(0),
                ..scope.clone()
            })?,
            rated: count(PhotoQuery {
                min_rating: Some(1),
                ..scope.clone()
            })?,
            ..Default::default()
        };
        c.total = c.picked + c.rejected + c.unflagged;
        Ok(c)
    }

    pub fn stats(&self) -> Result<CatalogStats> {
        Ok(self.conn.query_row(
            "SELECT
                (SELECT count(*) FROM photos),
                (SELECT count(*) FROM photos WHERE is_raw = 1),
                (SELECT count(*) FROM folders),
                (SELECT count(*) FROM events),
                (SELECT coalesce(sum(size_bytes), 0) FROM photos),
                (SELECT count(*) FROM photos WHERE missing = 1),
                (SELECT count(*) FROM (SELECT content_hash FROM photos GROUP BY content_hash HAVING count(*) > 1)),
                (SELECT count(*) FROM photos WHERE flag = 1),
                (SELECT count(*) FROM photos WHERE flag = -1)",
            [],
            |r| {
                Ok(CatalogStats {
                    photos: r.get(0)?,
                    raw: r.get(1)?,
                    folders: r.get(2)?,
                    events: r.get(3)?,
                    total_bytes: r.get(4)?,
                    missing: r.get(5)?,
                    duplicate_groups: r.get(6)?,
                    picked: r.get(7)?,
                    rejected: r.get(8)?,
                })
            },
        )?)
    }

    /// Confere se cada arquivo referenciado ainda existe e marca os ausentes.
    /// Não altera nem remove nada no disco.
    pub fn verify_files(&self) -> Result<(i64, i64)> {
        let folders = self.list_folders()?;
        let tx = self.conn.unchecked_transaction()?;
        let (mut checked, mut missing) = (0i64, 0i64);
        {
            let mut sel = tx.prepare("SELECT id, rel_path FROM photos WHERE folder_id = ?1")?;
            let mut upd = tx.prepare("UPDATE photos SET missing = ?1 WHERE id = ?2")?;
            for f in &folders {
                let base = PathBuf::from(&f.path);
                let rows: Vec<(String, String)> = sel
                    .query_map(params![f.id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                for (id, rel) in rows {
                    let exists = base.join(&rel).is_file();
                    checked += 1;
                    if !exists {
                        missing += 1;
                    }
                    upd.execute(params![(!exists) as i64, id])?;
                }
            }
        }
        tx.commit()?;
        Ok((checked, missing))
    }

    pub fn photo_abs_path(&self, photo_id: &str) -> Result<PathBuf> {
        let (folder_id, rel): (String, String) = self.conn.query_row(
            "SELECT folder_id, rel_path FROM photos WHERE id = ?1",
            params![photo_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(self.folder_path(&folder_id)?.join(rel))
    }

    // ---------------------------------------------------------------- prévias
    /// Fotos sem prévia atual (ou cujo conteúdo mudou), mais recentes primeiro.
    pub fn photos_needing_previews(&self) -> Result<Vec<PreviewJob>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, f.path, p.rel_path, p.format, p.content_hash, p.orientation
             FROM photos p JOIN folders f ON f.id = p.folder_id
             WHERE p.missing = 0 AND NOT EXISTS (
               SELECT 1 FROM previews v WHERE v.photo_id = p.id AND v.size = 'thumb' AND v.content_hash = p.content_hash)
             ORDER BY p.imported_at DESC, coalesce(p.capture_time, p.file_modified_at)",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let folder: String = r.get(1)?;
                let rel: String = r.get(2)?;
                Ok(PreviewJob {
                    id: r.get(0)?,
                    abs_path: Path::new(&folder).join(rel).to_string_lossy().into_owned(),
                    format: r.get(3)?,
                    content_hash: r.get(4)?,
                    orientation: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Registra prévias geradas (e as dimensões reais de RAW) numa transação.
    pub fn save_previews(&self, items: &[PreviewResult]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let now = crate::now_rfc3339();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut up = tx.prepare(
                // A foto pode ter saído do catálogo (pasta removida) enquanto a prévia era gerada.
                "INSERT INTO previews (photo_id, size, content_hash, edit_version, cache_path, width, height, created_at)
                 SELECT ?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7 WHERE EXISTS (SELECT 1 FROM photos WHERE id = ?1)
                 ON CONFLICT (photo_id, size) DO UPDATE SET content_hash = excluded.content_hash, edit_version = NULL,
                   cache_path = excluded.cache_path, width = excluded.width, height = excluded.height, created_at = excluded.created_at",
            )?;
            let mut dims = tx.prepare("UPDATE photos SET width = ?2, height = ?3 WHERE id = ?1")?;
            for it in items {
                for (size, (path, w, h)) in [("standard", &it.standard), ("thumb", &it.thumb)] {
                    up.execute(params![it.photo_id, size, it.content_hash, path, w, h, now])?;
                }
                if let Some((w, h)) = it.raw_dims {
                    dims.execute(params![it.photo_id, w, h])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ---------------------------------------------------------------- importações
    pub fn start_import_session(
        &self,
        source: &Path,
        mode: &str,
        dest: Option<&Path>,
        event_id: Option<&str>,
    ) -> Result<String> {
        let id = uuid::Uuid::now_v7().to_string();
        self.conn.execute(
            "INSERT INTO import_sessions (id, source_path, mode, dest_path, event_id, status, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
            params![id, source.to_string_lossy(), mode, dest.map(|d| d.to_string_lossy().into_owned()), event_id, now_rfc3339()],
        )?;
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish_import_session(
        &self,
        id: &str,
        status: &str,
        found: i64,
        imported: i64,
        duplicates: i64,
        errors: i64,
        duration_ms: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE import_sessions SET status = ?2, files_found = ?3, files_imported = ?4, duplicates = ?5, errors = ?6,
                    finished_at = ?7, duration_ms = ?8 WHERE id = ?1",
            params![id, status, found, imported, duplicates, errors, now_rfc3339(), duration_ms],
        )?;
        Ok(())
    }

    pub fn list_import_sessions(&self, limit: i64) -> Result<Vec<ImportSessionRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_path, mode, dest_path, status, files_found, files_imported, duplicates, errors, started_at, duration_ms
             FROM import_sessions ORDER BY started_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(ImportSessionRow {
                id: r.get(0)?,
                source_path: r.get(1)?,
                mode: r.get(2)?,
                dest_path: r.get(3)?,
                status: r.get(4)?,
                files_found: r.get(5)?,
                files_imported: r.get(6)?,
                duplicates: r.get(7)?,
                errors: r.get(8)?,
                started_at: r.get(9)?,
                duration_ms: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---------------------------------------------------------------- configurações
    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>> {
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value_json FROM application_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        self.conn.execute(
            "INSERT INTO application_settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, value.to_string(), now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn export_profile_names(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM export_profiles ORDER BY builtin DESC, name")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
