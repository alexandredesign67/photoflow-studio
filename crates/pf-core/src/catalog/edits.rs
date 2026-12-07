//! Edições não destrutivas (versões imutáveis) e presets de revelação.
use super::Catalog;
use crate::develop::DevelopParams;
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::now_rfc3339;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Uma versão de edição de uma foto.
#[derive(Debug, Clone, Serialize)]
pub struct EditRow {
    pub version: i64,
    pub params: DevelopParams,
    pub label: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PresetRow {
    pub id: String,
    pub name: String,
    pub group_name: String,
    pub params: DevelopParams,
    pub created_at: String,
}

/// O que é preciso para abrir o original de uma foto.
#[derive(Debug, Clone)]
pub struct PhotoSource {
    pub id: String,
    pub path: PathBuf,
    pub format: Format,
    pub content_hash: String,
    pub missing: bool,
}

/// Caminhos de prévias substituídas (para apagar depois de registrar as novas).
pub type StalePreviews = Vec<String>;

impl Catalog {
    pub fn photo_source(&self, photo_id: &str) -> Result<PhotoSource> {
        self.conn
            .query_row(
                "SELECT p.id, f.path, p.rel_path, p.format, p.content_hash, p.missing
                 FROM photos p JOIN folders f ON f.id = p.folder_id WHERE p.id = ?1",
                params![photo_id],
                |r| {
                    let folder: String = r.get(1)?;
                    let rel: String = r.get(2)?;
                    let fmt: String = r.get(3)?;
                    Ok((
                        r.get(0)?,
                        Path::new(&folder).join(rel),
                        fmt,
                        r.get(4)?,
                        r.get::<_, i64>(5)? == 1,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| Error::Other("foto não encontrada no catálogo".into()))
            .and_then(|(id, path, fmt, content_hash, missing)| {
                let format = Format::from_db(&fmt)
                    .ok_or_else(|| Error::Other(format!("formato desconhecido: {fmt}")))?;
                Ok(PhotoSource {
                    id,
                    path,
                    format,
                    content_hash,
                    missing,
                })
            })
    }

    /// Edição atual da foto (None = sem edição; vale o padrão).
    pub fn current_edit(&self, photo_id: &str) -> Result<Option<EditRow>> {
        let row = self
            .conn
            .query_row(
                "SELECT e.version, e.params_json, e.label, e.created_at FROM edits e
                 JOIN photos p ON p.id = e.photo_id AND p.current_edit_version = e.version
                 WHERE e.photo_id = ?1",
                params![photo_id],
                |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        row.map(|(version, json, label, created_at)| {
            Ok(EditRow {
                version,
                params: DevelopParams::from_json(&json)?,
                label,
                created_at,
            })
        })
        .transpose()
    }

    /// Todas as versões, da mais recente para a mais antiga.
    pub fn edit_history(&self, photo_id: &str) -> Result<Vec<EditRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT version, params_json, label, created_at FROM edits WHERE photo_id = ?1 ORDER BY version DESC LIMIT 500",
        )?;
        let rows = stmt
            .query_map(params![photo_id], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<rusqlite::Result<Vec<(i64, String, String, String)>>>()?;
        rows.into_iter()
            .map(|(version, json, label, created_at)| {
                Ok(EditRow {
                    version,
                    params: DevelopParams::from_json(&json)?,
                    label,
                    created_at,
                })
            })
            .collect()
    }

    /// Grava uma nova versão de edição para cada foto (em uma transação) e a torna atual.
    /// Fotos cuja edição atual já é igual não ganham versão nova.
    /// Devolve (foto, versão nova) para as que mudaram.
    pub fn save_edit(
        &self,
        photo_ids: &[String],
        params: &DevelopParams,
        label: &str,
    ) -> Result<Vec<(String, i64)>> {
        let json = params.to_json();
        let label: String = label.chars().take(200).collect();
        let now = now_rfc3339();
        let tx = self.conn.unchecked_transaction()?;
        let mut changed = Vec::new();
        for id in photo_ids {
            let cur: Option<(Option<i64>, Option<String>)> = tx
                .query_row(
                    "SELECT p.current_edit_version,
                            (SELECT e.params_json FROM edits e WHERE e.photo_id = p.id AND e.version = p.current_edit_version)
                     FROM photos p WHERE p.id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((_, cur_json)) = cur else {
                return Err(Error::Other(format!("foto não encontrada: {id}")));
            };
            let same = match &cur_json {
                Some(j) => DevelopParams::from_json(j)
                    .map(|p| p == params.sanitized())
                    .unwrap_or(false),
                None => params.is_default(),
            };
            if same {
                continue;
            }
            let next: i64 = tx.query_row(
                "SELECT coalesce(max(version), 0) + 1 FROM edits WHERE photo_id = ?1",
                params![id],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO edits (id, photo_id, version, format_version, params_json, label, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    uuid::Uuid::now_v7().to_string(),
                    id,
                    next,
                    crate::develop::PARAMS_VERSION,
                    json,
                    label,
                    now
                ],
            )?;
            tx.execute(
                "UPDATE photos SET current_edit_version = ?2 WHERE id = ?1",
                params![id, next],
            )?;
            changed.push((id.clone(), next));
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Registra as prévias geradas a partir de uma edição; devolve os caminhos antigos
    /// (relativos à pasta de prévias) que deixaram de ser usados.
    pub fn set_edited_previews(
        &self,
        photo_id: &str,
        version: i64,
        standard: &(String, u32, u32),
        thumb: &(String, u32, u32),
    ) -> Result<StalePreviews> {
        let now = now_rfc3339();
        let tx = self.conn.unchecked_transaction()?;
        let mut stale = Vec::new();
        for (size, (path, w, h)) in [("standard", standard), ("thumb", thumb)] {
            let old: Option<String> = tx
                .query_row(
                    "SELECT cache_path FROM previews WHERE photo_id = ?1 AND size = ?2",
                    params![photo_id, size],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute(
                "INSERT INTO previews (photo_id, size, content_hash, edit_version, cache_path, width, height, created_at)
                 SELECT ?1, ?2, content_hash, ?3, ?4, ?5, ?6, ?7 FROM photos WHERE id = ?1
                 ON CONFLICT (photo_id, size) DO UPDATE SET content_hash = excluded.content_hash,
                   edit_version = excluded.edit_version, cache_path = excluded.cache_path,
                   width = excluded.width, height = excluded.height, created_at = excluded.created_at",
                params![photo_id, size, version, path, w, h, now],
            )?;
            if let Some(o) = old
                && o != *path
            {
                stale.push(o);
            }
        }
        tx.commit()?;
        Ok(stale)
    }

    /// Caminhos absolutos atuais da miniatura e da prévia padrão.
    pub fn preview_paths(&self, photo_id: &str) -> Result<(Option<String>, Option<String>)> {
        let dir = crate::previews::previews_dir(self.path());
        let get = |size: &str| -> Result<Option<String>> {
            Ok(self
                .conn
                .query_row(
                    "SELECT cache_path FROM previews WHERE photo_id = ?1 AND size = ?2",
                    params![photo_id, size],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .map(|rel| dir.join(rel).to_string_lossy().into_owned()))
        };
        Ok((get("thumb")?, get("standard")?))
    }

    pub fn list_presets(&self) -> Result<Vec<PresetRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, group_name, params_json, created_at FROM presets ORDER BY group_name, name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<(String, String, String, String, String)>>>()?;
        rows.into_iter()
            .map(|(id, name, group_name, json, created_at)| {
                Ok(PresetRow {
                    id,
                    name,
                    group_name,
                    params: DevelopParams::from_json(&json)?,
                    created_at,
                })
            })
            .collect()
    }

    pub fn create_preset(
        &self,
        name: &str,
        group: &str,
        params: &DevelopParams,
    ) -> Result<PresetRow> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Other(
                "o nome do preset deve ter de 1 a 100 caracteres".into(),
            ));
        }
        let group: String = group.trim().chars().take(100).collect();
        let id = uuid::Uuid::now_v7().to_string();
        let now = now_rfc3339();
        self.conn.execute(
            "INSERT INTO presets (id, name, group_name, format_version, params_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, name, group, crate::develop::PARAMS_VERSION, params.to_json(), now],
        )?;
        Ok(PresetRow {
            id,
            name: name.into(),
            group_name: group,
            params: params.sanitized(),
            created_at: now,
        })
    }

    pub fn delete_preset(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM presets WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn preset(&self, id: &str) -> Result<PresetRow> {
        self.list_presets()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::Other("preset não encontrado".into()))
    }
}
