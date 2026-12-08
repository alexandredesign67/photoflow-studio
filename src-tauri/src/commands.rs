use crate::state::{AppState, backups_dir_for};
use pf_core::Catalog;
use pf_core::catalog::{
    CatalogStats, CullCounts, EventRow, FolderRemovalInfo, FolderRow, ImportSessionRow, PhotoPage,
    PhotoQuery,
};
use pf_core::hardware::{HardwareInfo, LiveUsage};
use pf_core::import::{ImportOptions, ImportReport};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, State};

/// Erro serializável para a interface (mensagem em português).
#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error(transparent)]
    Core(#[from] pf_core::Error),
    #[error("{0}")]
    Msg(String),
}

impl Serialize for CmdError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub(crate) type CmdResult<T> = Result<T, CmdError>;

pub(crate) fn with_catalog<T>(
    state: &AppState,
    f: impl FnOnce(&Catalog) -> pf_core::Result<T>,
) -> CmdResult<T> {
    let guard = state
        .catalog
        .lock()
        .map_err(|_| CmdError::Msg("estado interno indisponível".into()))?;
    let cat = guard
        .as_ref()
        .ok_or_else(|| CmdError::Msg("Nenhum catálogo aberto".into()))?;
    Ok(f(cat)?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    catalog_path: Option<String>,
    default_catalog_path: String,
    default_library_path: String,
    import_running: bool,
    version: String,
}

#[tauri::command]
pub fn app_status(state: State<AppState>) -> AppStatus {
    AppStatus {
        catalog_path: state.catalog_path().map(|p| p.display().to_string()),
        default_catalog_path: state.default_catalog_path().display().to_string(),
        default_library_path: state.default_library_path().display().to_string(),
        import_running: state.import_cancel.lock().unwrap().is_some(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

/// Abre um catálogo existente ou cria um novo no caminho escolhido.
#[tauri::command]
pub fn open_catalog(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<String> {
    if state.import_cancel.lock().unwrap().is_some() {
        return Err(CmdError::Msg(
            "Aguarde a importação em andamento terminar".into(),
        ));
    }
    let mut p = PathBuf::from(&path);
    if p.is_dir() {
        p = p.join("Catalogo.pfcat");
    }
    if p.extension().is_none() {
        p.set_extension("pfcat");
    }
    let cat = Catalog::open(&p)?;
    let shown = cat.path().display().to_string();
    crate::previews::cancel_previews(&app);
    *state.catalog.lock().unwrap() = Some(cat);
    let mut prefs = state.load_prefs();
    prefs.last_catalog = Some(p);
    state
        .save_prefs(&prefs)
        .map_err(|e| CmdError::Msg(format!("não foi possível salvar preferências: {e}")))?;
    crate::previews::request_previews(&app);
    crate::export::ensure_worker(&app);
    Ok(shown)
}

#[tauri::command]
pub fn close_catalog(app: AppHandle, state: State<AppState>) -> CmdResult<()> {
    if state.import_cancel.lock().unwrap().is_some() {
        return Err(CmdError::Msg(
            "Aguarde a importação em andamento terminar".into(),
        ));
    }
    crate::previews::cancel_previews(&app);
    *state.catalog.lock().unwrap() = None;
    Ok(())
}

#[tauri::command]
pub fn catalog_stats(state: State<AppState>) -> CmdResult<CatalogStats> {
    with_catalog(&state, |c| c.stats())
}

#[tauri::command]
pub fn list_folders(state: State<AppState>) -> CmdResult<Vec<FolderRow>> {
    with_catalog(&state, |c| c.list_folders())
}

#[tauri::command]
pub fn folder_removal_info(
    state: State<AppState>,
    folder_id: String,
) -> CmdResult<FolderRemovalInfo> {
    with_catalog(&state, |c| c.folder_removal_info(&folder_id))
}

/// Tira a pasta do catálogo. Os arquivos no disco não são tocados.
#[tauri::command]
pub fn remove_folder(state: State<AppState>, folder_id: String) -> CmdResult<FolderRemovalInfo> {
    let info = with_catalog(&state, |c| c.remove_folder(&folder_id))?;
    // A foto aberta no Develop pode ter sido desta pasta.
    *state.develop.lock().unwrap() = None;
    *state.develop_full.lock().unwrap() = None;
    Ok(info)
}

#[tauri::command]
pub fn list_events(state: State<AppState>) -> CmdResult<Vec<EventRow>> {
    with_catalog(&state, |c| c.list_events())
}

#[tauri::command]
pub fn create_event(
    state: State<AppState>,
    name: String,
    event_date: Option<String>,
    location: Option<String>,
) -> CmdResult<String> {
    let date = event_date.filter(|d| !d.trim().is_empty());
    with_catalog(&state, |c| {
        c.create_event(&name, date.as_deref(), location.as_deref().unwrap_or(""))
    })
}

#[tauri::command]
pub fn assign_event(
    state: State<AppState>,
    photo_ids: Vec<String>,
    event_id: Option<String>,
) -> CmdResult<usize> {
    with_catalog(&state, |c| c.assign_event(&photo_ids, event_id.as_deref()))
}

#[tauri::command]
pub fn set_rating(state: State<AppState>, photo_ids: Vec<String>, rating: i64) -> CmdResult<usize> {
    with_catalog(&state, |c| c.set_rating(&photo_ids, rating))
}

#[tauri::command]
pub fn set_flag(state: State<AppState>, photo_ids: Vec<String>, flag: i64) -> CmdResult<usize> {
    with_catalog(&state, |c| c.set_flag(&photo_ids, flag))
}

#[tauri::command]
pub fn cull_counts(state: State<AppState>, query: PhotoQuery) -> CmdResult<CullCounts> {
    with_catalog(&state, |c| c.cull_counts(&query))
}

#[tauri::command]
pub fn list_photos(state: State<AppState>, query: PhotoQuery) -> CmdResult<PhotoPage> {
    with_catalog(&state, |c| c.list_photos(&query))
}

#[tauri::command]
pub fn list_import_sessions(state: State<AppState>) -> CmdResult<Vec<ImportSessionRow>> {
    with_catalog(&state, |c| c.list_import_sessions(50))
}

/// Inicia a importação numa thread própria, com uma segunda conexão ao
/// catálogo (WAL permite leituras da interface durante a gravação).
/// Progresso: evento `import://progress`; fim: `import://done` ou `import://failed`.
#[tauri::command]
pub fn start_import(
    app: AppHandle,
    state: State<AppState>,
    options: ImportOptions,
) -> CmdResult<()> {
    let catalog_path = state
        .catalog_path()
        .ok_or_else(|| CmdError::Msg("Nenhum catálogo aberto".into()))?;
    let cancel = {
        let mut slot = state.import_cancel.lock().unwrap();
        if slot.is_some() {
            return Err(CmdError::Msg(
                "Já existe uma importação em andamento".into(),
            ));
        }
        let flag = Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        flag
    };
    let threads = state.hardware.suggested_import_threads;
    std::thread::Builder::new()
        .name("pf-import".into())
        .spawn(move || {
            let result: Result<ImportReport, String> = Catalog::open(&catalog_path)
                .and_then(|cat| {
                    let app2 = app.clone();
                    let mut last_emit =
                        std::time::Instant::now() - std::time::Duration::from_secs(1);
                    pf_core::import::run_import(&cat, &options, threads, cancel, move |p| {
                        // limita a ~10 eventos/s para não sobrecarregar a interface
                        if p.phase != "processing" || last_emit.elapsed().as_millis() >= 100 {
                            last_emit = std::time::Instant::now();
                            let _ = app2.emit("import://progress", p);
                        }
                    })
                })
                .map_err(|e| e.to_string());
            let state = tauri::Manager::state::<AppState>(&app);
            *state.import_cancel.lock().unwrap() = None;
            match result {
                Ok(report) => {
                    let _ = app.emit("import://done", report);
                    crate::previews::request_previews(&app);
                }
                Err(msg) => {
                    let _ = app.emit("import://failed", msg);
                }
            }
        })
        .map_err(|e| CmdError::Msg(format!("não foi possível iniciar a importação: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn cancel_import(state: State<AppState>) -> bool {
    if let Some(flag) = state.import_cancel.lock().unwrap().as_ref() {
        flag.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    checked: i64,
    missing: i64,
}

#[tauri::command]
pub async fn verify_files(state: State<'_, AppState>) -> CmdResult<VerifyResult> {
    let (checked, missing) = with_catalog(&state, |c| c.verify_files())?;
    Ok(VerifyResult { checked, missing })
}

#[tauri::command]
pub fn integrity_check(state: State<AppState>) -> CmdResult<Vec<String>> {
    with_catalog(&state, |c| c.integrity_check())
}

#[tauri::command]
pub fn backup_catalog(state: State<AppState>) -> CmdResult<String> {
    with_catalog(&state, |c| {
        let dir = backups_dir_for(c.path());
        c.backup_to(&dir, 10).map(|p| p.display().to_string())
    })
}

#[tauri::command]
pub fn hardware_info(state: State<AppState>) -> HardwareInfo {
    state.hardware.clone()
}

#[tauri::command]
pub fn hardware_usage(state: State<AppState>) -> Option<LiveUsage> {
    state.sampler.lock().ok()?.sample()
}

#[tauri::command]
pub fn get_setting(state: State<AppState>, key: String) -> CmdResult<Option<serde_json::Value>> {
    with_catalog(&state, |c| c.get_setting(&key))
}

#[tauri::command]
pub fn set_setting(state: State<AppState>, key: String, value: serde_json::Value) -> CmdResult<()> {
    if key.len() > 100 {
        return Err(CmdError::Msg("chave inválida".into()));
    }
    with_catalog(&state, |c| c.set_setting(&key, &value))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawEngineInfo {
    libraw: String,
}

#[tauri::command]
pub fn raw_engine_info() -> RawEngineInfo {
    RawEngineInfo {
        libraw: pf_core::raw::libraw_version(),
    }
}
