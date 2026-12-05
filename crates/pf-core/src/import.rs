//! Importação de pastas e cartões de memória.
//!
//! Dois modos, escolhidos pelo usuário a cada importação:
//! - `Reference`: o arquivo fica onde está; o catálogo guarda o caminho.
//! - `Copy`: cópia atômica e verificada para a biblioteca gerenciada,
//!   organizada em `AAAA/AAAA-MM-DD/` pela data de captura.
//!
//! Os originais são abertos somente para leitura e nunca são alterados.
//! O trabalho pesado (hash, leitura de EXIF, cópia) roda em paralelo num pool
//! com número limitado de threads; o banco é escrito em lotes numa transação.

use crate::catalog::{Catalog, NewPhoto};
use crate::formats::{self, Format};
use crate::metadata::{self, BasicMetadata};
use crate::paths;
use crate::{Error, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImportMode {
    Reference,
    #[serde(rename_all = "camelCase")]
    Copy {
        dest_root: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    pub source: PathBuf,
    pub mode: ImportMode,
    pub event_id: Option<String>,
    #[serde(default = "yes")]
    pub recursive: bool,
    /// Não importar arquivos cujo conteúdo (hash) já está no catálogo.
    #[serde(default = "yes")]
    pub skip_duplicates: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub phase: &'static str, // "scanning" | "processing" | "done"
    pub total: usize,
    pub processed: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub errors: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub session_id: String,
    pub status: String,
    pub files_found: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub already_in_catalog: usize,
    pub unsupported: usize,
    pub errors: Vec<ImportError>,
    pub duration_ms: u128,
    pub threads: usize,
}

/// Resultado do estágio paralelo de análise de um arquivo.
struct Analyzed {
    src: PathBuf,
    format: Format,
    size: u64,
    modified: Option<String>,
    hash: String,
    meta: BasicMetadata,
}

const BATCH: usize = 128;
const MAX_ERRORS_KEPT: usize = 500;

pub fn run_import(
    catalog: &Catalog,
    opts: &ImportOptions,
    threads: usize,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(&ImportProgress),
) -> Result<ImportReport> {
    let started = Instant::now();
    let source = paths::canonical_dir(&opts.source)?;

    let (folder_root, managed) = match &opts.mode {
        ImportMode::Reference => (source.clone(), false),
        ImportMode::Copy { dest_root } => {
            std::fs::create_dir_all(dest_root).map_err(|e| Error::io(dest_root, e))?;
            let dest = paths::canonical_dir(dest_root)?;
            if paths::overlaps(&dest, &source) {
                return Err(Error::InvalidPath(
                    "a biblioteca de destino não pode estar dentro da pasta de origem (nem o contrário)".into(),
                ));
            }
            (dest, true)
        }
    };

    on_progress(&ImportProgress {
        phase: "scanning",
        total: 0,
        processed: 0,
        imported: 0,
        duplicates: 0,
        errors: 0,
    });
    let (candidates, scan_errors) = scan(&source, opts.recursive, &cancel);

    let mode_str = if managed { "copy" } else { "reference" };
    let session_id = catalog.start_import_session(
        &source,
        mode_str,
        managed.then_some(folder_root.as_path()),
        opts.event_id.as_deref(),
    )?;
    let folder_id = catalog.upsert_folder(&folder_root, managed)?;

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("pf-import-{i}"))
        .build()
        .map_err(|e| Error::Other(format!("não foi possível criar o pool de threads: {e}")))?;

    let mut errors: Vec<ImportError> = scan_errors;
    let mut imported = 0usize;
    let mut duplicates = 0usize;
    let mut already = 0usize;
    let unsupported = AtomicUsize::new(0);
    let mut processed = 0usize;
    let mut seen_hashes: HashSet<String> = HashSet::new();
    let total = candidates.len();

    for chunk in candidates.chunks(BATCH) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // Modo referência: arquivos já catalogados no mesmo lugar não são reprocessados.
        let mut todo: Vec<&PathBuf> = Vec::with_capacity(chunk.len());
        for p in chunk {
            if !managed {
                let rel = rel_string(&source, p);
                if catalog.photo_exists_at(&folder_id, &rel)? {
                    already += 1;
                    processed += 1;
                    continue;
                }
            }
            todo.push(p);
        }

        // Estágio 1 (paralelo): formato real, hash, metadados.
        let analyzed: Vec<std::result::Result<Option<Analyzed>, ImportError>> =
            pool.install(|| todo.par_iter().map(|p| analyze(p, &unsupported)).collect());

        // Estágio 2 (sequencial): duplicidade contra o catálogo e dentro da importação.
        let mut keep: Vec<Analyzed> = Vec::new();
        for r in analyzed {
            processed += 1;
            match r {
                Err(e) => push_err(&mut errors, e),
                Ok(None) => {}
                Ok(Some(a)) => {
                    let dup = seen_hashes.contains(&a.hash)
                        || catalog.find_photo_by_hash(&a.hash)?.is_some();
                    if dup && opts.skip_duplicates {
                        duplicates += 1;
                        continue;
                    }
                    seen_hashes.insert(a.hash.clone());
                    keep.push(a);
                }
            }
        }

        // Estágio 3 (paralelo, só no modo cópia): cópia atômica verificada.
        let placed: Vec<std::result::Result<(Analyzed, String), ImportError>> = match &opts.mode {
            ImportMode::Reference => keep
                .into_iter()
                .map(|a| {
                    let rel = rel_string(&source, &a.src);
                    Ok((a, rel))
                })
                .collect(),
            ImportMode::Copy { .. } => pool.install(|| {
                keep.into_par_iter()
                    .map(|a| {
                        let sub = date_subdir(&a);
                        let dest_dir = folder_root.join(&sub);
                        let name = a
                            .src
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        match paths::atomic_copy_verified(&a.src, &dest_dir, &name) {
                            Ok((final_path, hash)) if hash == a.hash => {
                                let rel = rel_string(&folder_root, &final_path);
                                Ok((a, rel))
                            }
                            Ok((final_path, _)) => {
                                // o original mudou durante a importação: descarta a cópia
                                let _ = std::fs::remove_file(&final_path);
                                Err(ImportError {
                                    path: a.src.display().to_string(),
                                    message: "o arquivo mudou durante a importação".into(),
                                })
                            }
                            Err(e) => Err(ImportError {
                                path: a.src.display().to_string(),
                                message: e.to_string(),
                            }),
                        }
                    })
                    .collect()
            }),
        };

        // Estágio 4: grava o lote no catálogo numa transação.
        let mut batch = Vec::new();
        for r in placed {
            match r {
                Err(e) => push_err(&mut errors, e),
                Ok((a, rel)) => batch.push(NewPhoto {
                    folder_id: folder_id.clone(),
                    file_name: Path::new(&rel)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    rel_path: rel,
                    format: a.format.as_str(),
                    is_raw: a.format.is_raw(),
                    size_bytes: a.size as i64,
                    file_modified_at: a.modified,
                    content_hash: a.hash,
                    meta: a.meta,
                    event_id: opts.event_id.clone(),
                    import_session_id: session_id.clone(),
                }),
            }
        }
        imported += catalog.insert_photos(&batch)?.len();

        on_progress(&ImportProgress {
            phase: "processing",
            total,
            processed,
            imported,
            duplicates,
            errors: errors.len(),
        });
    }

    let cancelled = cancel.load(Ordering::Relaxed);
    let status = if cancelled {
        "interrupted"
    } else {
        "completed"
    };
    let duration = started.elapsed().as_millis();
    catalog.finish_import_session(
        &session_id,
        status,
        total as i64,
        imported as i64,
        duplicates as i64,
        errors.len() as i64,
        duration as i64,
    )?;
    on_progress(&ImportProgress {
        phase: "done",
        total,
        processed,
        imported,
        duplicates,
        errors: errors.len(),
    });

    Ok(ImportReport {
        session_id,
        status: status.into(),
        files_found: total,
        imported,
        duplicates,
        already_in_catalog: already,
        unsupported: unsupported.load(Ordering::Relaxed),
        errors,
        duration_ms: duration,
        threads: threads.max(1),
    })
}

fn push_err(errors: &mut Vec<ImportError>, e: ImportError) {
    if errors.len() < MAX_ERRORS_KEPT {
        errors.push(e);
    }
}

/// Lista arquivos candidatos sem seguir links simbólicos e ignorando itens ocultos.
fn scan(root: &Path, recursive: bool, cancel: &AtomicBool) -> (Vec<PathBuf>, Vec<ImportError>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let walker = walkdir::WalkDir::new(root)
        .follow_links(false)
        .max_depth(if recursive { usize::MAX } else { 1 })
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_hidden(e.file_name()));
    for entry in walker {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match entry {
            Ok(e) if e.file_type().is_file() && formats::is_candidate_extension(e.path()) => {
                files.push(e.into_path())
            }
            Ok(_) => {}
            Err(err) => errors.push(ImportError {
                path: err
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                message: err.to_string(),
            }),
        }
    }
    files.sort();
    (files, errors)
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    let n = name.to_string_lossy();
    n.starts_with('.') || n == "$RECYCLE.BIN" || n == "System Volume Information"
}

fn analyze(
    p: &Path,
    unsupported: &AtomicUsize,
) -> std::result::Result<Option<Analyzed>, ImportError> {
    let err = |m: String| ImportError {
        path: p.display().to_string(),
        message: m,
    };
    let format = match formats::sniff(p) {
        Ok(Some(f)) => f,
        Ok(None) => {
            unsupported.fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }
        Err(e) => return Err(err(e.to_string())),
    };
    let md = std::fs::metadata(p).map_err(|e| err(e.to_string()))?;
    if md.len() == 0 {
        return Err(err("arquivo vazio".into()));
    }
    let modified = md.modified().ok().map(|t| {
        time::OffsetDateTime::from(t)
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    });
    let hash = paths::hash_file(p).map_err(|e| err(e.to_string()))?;
    let meta = metadata::read_basic(p, format);
    Ok(Some(Analyzed {
        src: p.to_path_buf(),
        format,
        size: md.len(),
        modified,
        hash,
        meta,
    }))
}

/// `AAAA/AAAA-MM-DD` pela data de captura; sem EXIF, usa a data de modificação.
fn date_subdir(a: &Analyzed) -> PathBuf {
    let src = a
        .meta
        .capture_time
        .as_deref()
        .or(a.modified.as_deref())
        .unwrap_or("");
    if src.len() >= 10 && src.as_bytes()[4] == b'-' && src.as_bytes()[7] == b'-' {
        PathBuf::from(&src[0..4]).join(&src[0..10])
    } else {
        PathBuf::from("sem-data")
    }
}

/// Caminho relativo com `/` (portável entre Windows e macOS no catálogo).
fn rel_string(root: &Path, p: &Path) -> String {
    let rel = p.strip_prefix(root).unwrap_or(p);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
