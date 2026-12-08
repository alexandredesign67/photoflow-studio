//! Comandos do módulo Export e a fila de exportação em segundo plano.
//!
//! Um trabalhador por vez processa a fila (o mais antigo primeiro). Pausar/cancelar valem
//! entre um lote de fotos e o próximo; fotos já gravadas ficam registradas.
use std::sync::Arc;

use pf_core::Catalog;
use pf_core::catalog::PhotoQuery;
use pf_core::export::{
    ExportJobRow, ExportProfile, ExportProgress, ExportSettings, IDENTITY_KEY, Identity,
    JobControl, RunOptions, WATERMARK_KEY, WatermarkConfig, apply_watermark, run_export_job,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{CmdError, CmdResult, with_catalog};
use crate::state::AppState;

#[derive(Default)]
pub struct ExportCtl {
    running: bool,
    current: Option<(String, Arc<JobControl>)>,
    skip_unchanged: std::collections::HashMap<String, bool>,
}

#[tauri::command]
pub fn export_profiles(state: State<AppState>) -> CmdResult<Vec<ExportProfile>> {
    with_catalog(&state, |c| c.export_profiles())
}

#[tauri::command]
pub fn save_export_profile(
    state: State<AppState>,
    id: Option<String>,
    name: String,
    settings: ExportSettings,
) -> CmdResult<String> {
    with_catalog(&state, |c| {
        c.save_export_profile(id.as_deref(), &name, &settings)
    })
}

#[tauri::command]
pub fn delete_export_profile(state: State<AppState>, id: String) -> CmdResult<()> {
    with_catalog(&state, |c| c.delete_export_profile(&id))
}

#[derive(Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportConfig {
    watermark: WatermarkConfig,
    identity: Identity,
}

#[tauri::command]
pub fn export_config(state: State<AppState>) -> CmdResult<ExportConfig> {
    with_catalog(&state, |c| {
        Ok(ExportConfig {
            watermark: c
                .get_setting(WATERMARK_KEY)?
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            identity: c
                .get_setting(IDENTITY_KEY)?
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
        })
    })
}

#[tauri::command]
pub fn set_export_config(state: State<AppState>, config: ExportConfig) -> CmdResult<()> {
    if let Some(p) = config.watermark.path.as_deref().filter(|p| !p.is_empty()) {
        image::open(p)
            .map_err(|e| CmdError::Msg(format!("Não foi possível abrir a marca d'água: {e}")))?;
    }
    with_catalog(&state, |c| {
        c.set_setting(
            WATERMARK_KEY,
            &serde_json::to_value(&config.watermark).unwrap_or_default(),
        )?;
        c.set_setting(
            IDENTITY_KEY,
            &serde_json::to_value(&config.identity).unwrap_or_default(),
        )
    })
}

/// Prévia da marca d'água sobre a prévia padrão da foto (JPEG).
#[tauri::command]
pub fn watermark_preview(
    state: State<AppState>,
    photo_id: String,
    watermark: WatermarkConfig,
) -> CmdResult<tauri::ipc::Response> {
    let (_, standard) = with_catalog(&state, |c| c.preview_paths(&photo_id))?;
    let standard =
        standard.ok_or_else(|| CmdError::Msg("A prévia desta foto ainda não foi gerada".into()))?;
    let mut img = image::open(&standard)
        .map_err(|e| CmdError::Msg(e.to_string()))?
        .to_rgb8();
    if let Some(p) = watermark.path.as_deref().filter(|p| !p.is_empty()) {
        let mark = image::open(p)
            .map_err(|e| CmdError::Msg(format!("Marca d'água: {e}")))?
            .to_rgba8();
        apply_watermark(&mut img, &mark, &watermark);
    }
    Ok(tauri::ipc::Response::new(pf_core::develop::to_jpeg(
        &img, 85,
    )?))
}

/// Todos os ids de uma consulta (o que vai ser exportado).
#[tauri::command]
pub fn photo_ids(state: State<AppState>, query: PhotoQuery) -> CmdResult<Vec<String>> {
    with_catalog(&state, |c| c.photo_ids(&query))
}

#[tauri::command]
pub fn start_export(
    app: AppHandle,
    state: State<AppState>,
    profile_id: String,
    photo_ids: Vec<String>,
    dest: String,
    skip_unchanged: bool,
) -> CmdResult<String> {
    let job = with_catalog(&state, |c| {
        c.create_export_job(&profile_id, &photo_ids, std::path::Path::new(&dest))
    })?;
    state
        .export
        .lock()
        .unwrap()
        .skip_unchanged
        .insert(job.clone(), skip_unchanged);
    ensure_worker(&app);
    Ok(job)
}

#[tauri::command]
pub fn export_jobs(state: State<AppState>) -> CmdResult<Vec<ExportJobRow>> {
    with_catalog(&state, |c| c.export_jobs(50))
}

#[tauri::command]
pub fn export_job_errors(
    state: State<AppState>,
    job_id: String,
) -> CmdResult<Vec<(String, String)>> {
    with_catalog(&state, |c| c.export_job_errors(&job_id))
}

#[tauri::command]
pub fn pause_export(state: State<AppState>, job_id: String) -> bool {
    let ctl = state.export.lock().unwrap();
    match &ctl.current {
        Some((id, c)) if *id == job_id => {
            c.pause.store(true, std::sync::atomic::Ordering::Relaxed);
            true
        }
        _ => false,
    }
}

#[tauri::command]
pub fn cancel_export(state: State<AppState>, job_id: String) -> CmdResult<bool> {
    {
        let ctl = state.export.lock().unwrap();
        if let Some((id, c)) = &ctl.current
            && *id == job_id
        {
            c.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(true);
        }
    }
    with_catalog(&state, |c| c.cancel_queued_export(&job_id))
}

#[tauri::command]
pub fn resume_export(app: AppHandle, state: State<AppState>, job_id: String) -> CmdResult<()> {
    with_catalog(&state, |c| c.resume_export_job(&job_id))?;
    ensure_worker(&app);
    Ok(())
}

#[tauri::command]
pub fn delete_export_job(state: State<AppState>, job_id: String) -> CmdResult<()> {
    with_catalog(&state, |c| c.delete_export_job(&job_id))
}

/// Liga o trabalhador da fila, se ainda não estiver rodando.
pub fn ensure_worker(app: &AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut ctl = state.export.lock().unwrap();
        if ctl.running {
            return;
        }
        ctl.running = true;
    }
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("pf-export".into())
        .spawn(move || {
            let app = handle;
            let state = app.state::<AppState>();
            let result = (|| -> pf_core::Result<()> {
                let Some(path) = state.catalog_path() else {
                    return Ok(());
                };
                let cat = Catalog::open(&path)?;
                while let Some(job) = cat.next_queued_export()? {
                    let control = Arc::new(JobControl::default());
                    let skip = {
                        let mut ctl = state.export.lock().unwrap();
                        ctl.current = Some((job.clone(), control.clone()));
                        ctl.skip_unchanged.remove(&job).unwrap_or(false)
                    };
                    let mem = pf_core::hardware::detect().available_memory_bytes;
                    let opts = RunOptions {
                        // Exportação usa todos os threads lógicos (no Ryzen 5 5600G, 12):
                        // cada foto é independente; a memória limita o resto.
                        threads: state.hardware.logical_cores.max(1),
                        available_memory: mem,
                        skip_unchanged: skip,
                    };
                    let app2 = app.clone();
                    let r =
                        run_export_job(&cat, &job, &opts, &control, move |p: &ExportProgress| {
                            let _ = app2.emit("export://progress", p);
                        });
                    if let Err(e) = r {
                        let _ = app.emit("export://failed", format!("{e}"));
                    }
                    state.export.lock().unwrap().current = None;
                }
                Ok(())
            })();
            if let Err(e) = result {
                let _ = app.emit("export://failed", e.to_string());
            }
            {
                let mut ctl = state.export.lock().unwrap();
                ctl.running = false;
                ctl.current = None;
            }
            let _ = app.emit("export://idle", ());
        });
    if spawned.is_err() {
        app.state::<AppState>().export.lock().unwrap().running = false;
    }
}
