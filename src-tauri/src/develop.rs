//! Comandos do módulo Develop.
//!
//! A imagem de trabalho da foto aberta fica em memória (uma por vez) para que cada
//! movimento de controle só refaça a revelação (dezenas de ms), sem reler o RAW.
use std::sync::Arc;

use pf_core::catalog::{EditRow, PhotoSource, PresetRow};
use pf_core::develop::{
    DevelopParams, FullSource, WORKING_SIDE, WorkingImage, load_working, render, rerender_previews,
    store_edited_previews, to_jpeg,
};
use pf_core::previews::PreviewProgress;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{CmdError, CmdResult, with_catalog};
use crate::state::AppState;

/// Imagem de trabalho em memória: (foto, hash do original, imagem).
pub type WorkingCache = Option<(String, String, Arc<WorkingImage>)>;
/// Original em resolução total (zoom 1:1): (foto, hash, imagem). Uma foto por vez.
pub type FullCache = Option<(String, String, Arc<FullSource>)>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevelopOpen {
    params: DevelopParams,
    version: Option<i64>,
    width: u32,
    height: u32,
    /// Tamanho da foto em resolução total (para o zoom 1:1).
    full_width: u32,
    full_height: u32,
    is_raw: bool,
}

async fn working(app: &AppHandle, photo_id: &str) -> CmdResult<(PhotoSource, Arc<WorkingImage>)> {
    let state = app.state::<AppState>();
    let src = with_catalog(&state, |c| c.photo_source(photo_id))?;
    if let Some((id, hash, img)) = state.develop.lock().unwrap().as_ref()
        && *id == src.id
        && *hash == src.content_hash
    {
        return Ok((src, img.clone()));
    }
    if src.missing || !src.path.is_file() {
        return Err(CmdError::Msg(format!(
            "Arquivo original não encontrado: {}",
            src.path.display()
        )));
    }
    let (path, format) = (src.path.clone(), src.format);
    let img = tauri::async_runtime::spawn_blocking(move || {
        load_working(&path, format, Some(WORKING_SIDE))
    })
    .await
    .map_err(|e| CmdError::Msg(e.to_string()))??;
    let img = Arc::new(img);
    *state.develop.lock().unwrap() = Some((src.id.clone(), src.content_hash.clone(), img.clone()));
    Ok((src, img))
}

/// Abre a foto no Develop: carrega o original e devolve a edição atual.
#[tauri::command]
pub async fn develop_open(app: AppHandle, photo_id: String) -> CmdResult<DevelopOpen> {
    let (src, img) = working(&app, &photo_id).await?;
    let state = app.state::<AppState>();
    let edit = with_catalog(&state, |c| c.current_edit(&photo_id))?;
    Ok(DevelopOpen {
        params: edit.as_ref().map(|e| e.params.clone()).unwrap_or_default(),
        version: edit.map(|e| e.version),
        width: img.width,
        height: img.height,
        full_width: (img.width as f32 / img.scale).round() as u32,
        full_height: (img.height as f32 / img.scale).round() as u32,
        is_raw: src.format.is_raw(),
    })
}

/// Revela com os ajustes dados. Resposta binária: histograma (768 × u32 LE) + JPEG.
#[tauri::command]
pub async fn develop_render(
    app: AppHandle,
    photo_id: String,
    params: DevelopParams,
) -> CmdResult<tauri::ipc::Response> {
    let (_, img) = working(&app, &photo_id).await?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let r = render(&img, &params);
        let jpeg = to_jpeg(&r.image, 88)?;
        let mut out = Vec::with_capacity(768 * 4 + jpeg.len());
        for v in &r.histogram {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&jpeg);
        Ok::<_, pf_core::Error>(out)
    })
    .await
    .map_err(|e| CmdError::Msg(e.to_string()))??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Revela uma região da foto em 100% (zoom 1:1). Resposta binária: x, y, largura e
/// altura efetivas (4 × u32 LE) + JPEG.
#[tauri::command]
pub async fn develop_render_region(
    app: AppHandle,
    photo_id: String,
    params: DevelopParams,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> CmdResult<tauri::ipc::Response> {
    let state = app.state::<AppState>();
    let src = with_catalog(&state, |c| c.photo_source(&photo_id))?;
    let cached = state
        .develop_full
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(id, hash, _)| *id == src.id && *hash == src.content_hash)
        .map(|(_, _, f)| f.clone());
    let full = match cached {
        Some(f) => f,
        None => {
            if src.missing || !src.path.is_file() {
                return Err(CmdError::Msg(format!(
                    "Arquivo original não encontrado: {}",
                    src.path.display()
                )));
            }
            // Libera a anterior antes de carregar (24 MP ocupam 72–144 MB).
            *state.develop_full.lock().unwrap() = None;
            let (path, format) = (src.path.clone(), src.format);
            let f = Arc::new(
                tauri::async_runtime::spawn_blocking(move || FullSource::load(&path, format))
                    .await
                    .map_err(|e| CmdError::Msg(e.to_string()))??,
            );
            *state.develop_full.lock().unwrap() =
                Some((src.id.clone(), src.content_hash.clone(), f.clone()));
            f
        }
    };
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let x = x.min(full.width.saturating_sub(1));
        let y = y.min(full.height.saturating_sub(1));
        let img = full.render_region(&params, x, y, width, height);
        let jpeg = to_jpeg(&img, 90)?;
        let mut out = Vec::with_capacity(16 + jpeg.len());
        for v in [x, y, img.width(), img.height()] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&jpeg);
        Ok::<_, pf_core::Error>(out)
    })
    .await
    .map_err(|e| CmdError::Msg(e.to_string()))??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    version: i64,
    thumb_path: Option<String>,
    preview_path: Option<String>,
}

/// Grava os ajustes como nova versão (se mudaram) e atualiza as prévias da foto.
#[tauri::command]
pub async fn develop_save(
    app: AppHandle,
    photo_id: String,
    params: DevelopParams,
    label: String,
) -> CmdResult<Option<Saved>> {
    let state = app.state::<AppState>();
    let changed = with_catalog(&state, |c| {
        c.save_edit(std::slice::from_ref(&photo_id), &params, &label)
    })?;
    let Some((_, version)) = changed.into_iter().next() else {
        return Ok(None);
    };
    let (_, img) = working(&app, &photo_id).await?;
    let rendered = tauri::async_runtime::spawn_blocking(move || render(&img, &params).image)
        .await
        .map_err(|e| CmdError::Msg(e.to_string()))?;
    let (thumb_path, preview_path) = with_catalog(&state, |c| {
        store_edited_previews(c, &photo_id, version, &rendered)?;
        c.preview_paths(&photo_id)
    })?;
    Ok(Some(Saved {
        version,
        thumb_path,
        preview_path,
    }))
}

#[tauri::command]
pub fn edit_history(state: State<AppState>, photo_id: String) -> CmdResult<Vec<EditRow>> {
    with_catalog(&state, |c| c.edit_history(&photo_id))
}

#[tauri::command]
pub fn list_presets(state: State<AppState>) -> CmdResult<Vec<PresetRow>> {
    with_catalog(&state, |c| c.list_presets())
}

#[tauri::command]
pub fn create_preset(
    state: State<AppState>,
    name: String,
    group: String,
    params: DevelopParams,
) -> CmdResult<PresetRow> {
    with_catalog(&state, |c| c.create_preset(&name, &group, &params))
}

#[tauri::command]
pub fn delete_preset(state: State<AppState>, id: String) -> CmdResult<()> {
    with_catalog(&state, |c| c.delete_preset(&id))
}

/// Importa presets do Lightroom (.xmp, .lrtemplate) ou do PhotoFlow (.pfpreset).
#[tauri::command]
pub async fn import_presets(
    app: AppHandle,
    paths: Vec<String>,
) -> CmdResult<Vec<pf_core::presets_io::PresetImportResult>> {
    let paths: Vec<std::path::PathBuf> = paths.into_iter().map(Into::into).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        with_catalog(&state, |c| {
            pf_core::presets_io::import_into_catalog(c, &paths)
        })
    })
    .await
    .map_err(|e| CmdError::Msg(e.to_string()))?
}

/// Grava um preset como arquivo .pfpreset (para levar a outro computador).
#[tauri::command]
pub fn export_preset(state: State<AppState>, id: String, path: String) -> CmdResult<()> {
    with_catalog(&state, |c| {
        pf_core::presets_io::export_from_catalog(c, &id, std::path::Path::new(&path))
    })
}

/// Aplica os mesmos ajustes a várias fotos (preset ou "colar ajustes"). As prévias são
/// refeitas em segundo plano; o progresso usa os eventos de prévias da interface.
#[tauri::command]
pub fn apply_edit(
    app: AppHandle,
    state: State<AppState>,
    photo_ids: Vec<String>,
    params: DevelopParams,
    label: String,
) -> CmdResult<usize> {
    let changed = with_catalog(&state, |c| c.save_edit(&photo_ids, &params, &label))?;
    let ids: Vec<String> = changed.into_iter().map(|(id, _)| id).collect();
    let n = ids.len();
    if n == 0 {
        return Ok(0);
    }
    let Some(path) = state.catalog_path() else {
        return Ok(n);
    };
    // Prévias em lote (sincronizar/aplicar preset): todos os threads lógicos.
    let threads = state.hardware.logical_cores.max(1);
    let _ = std::thread::Builder::new()
        .name("pf-develop-batch".into())
        .spawn(move || {
            let result = pf_core::Catalog::open(&path).and_then(|cat| {
                rerender_previews(&cat, &ids, threads, |done, total| {
                    let _ = app.emit(
                        "previews://progress",
                        PreviewProgress {
                            total,
                            done,
                            errors: 0,
                        },
                    );
                })
            });
            match result {
                Ok(_) => {
                    let _ = app.emit("previews://done", ());
                }
                Err(e) => {
                    let _ = app.emit("previews://failed", e.to_string());
                }
            }
        });
    Ok(n)
}
