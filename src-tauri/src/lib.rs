//! Camada Tauri: expõe o motor (`pf-core`) para a interface.
//! Nenhuma regra de negócio aqui; apenas estado, threads e eventos.

mod commands;
mod develop;
mod export;
mod previews;
mod state;

use state::AppState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // No macOS o menu do app fica no topo da tela; o padrão do Tauri é em inglês.
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu_pt_br);
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let data_dir = app.path().app_data_dir()?;
            let pictures = app.path().picture_dir().ok();
            let state = AppState::new(config_dir, data_dir, pictures);
            state.restore_last_catalog();
            app.manage(state);
            previews::request_previews(app.handle());
            export::ensure_worker(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_status,
            commands::open_catalog,
            commands::close_catalog,
            commands::catalog_stats,
            commands::list_folders,
            commands::folder_removal_info,
            commands::remove_folder,
            commands::list_events,
            commands::create_event,
            commands::assign_event,
            commands::list_photos,
            commands::set_rating,
            commands::set_flag,
            commands::cull_counts,
            commands::list_import_sessions,
            commands::start_import,
            commands::cancel_import,
            commands::verify_files,
            commands::integrity_check,
            commands::backup_catalog,
            commands::hardware_info,
            commands::hardware_usage,
            commands::get_setting,
            commands::set_setting,
            commands::raw_engine_info,
            develop::develop_open,
            develop::develop_render,
            develop::develop_render_region,
            develop::develop_save,
            develop::edit_history,
            develop::list_presets,
            develop::create_preset,
            develop::delete_preset,
            develop::import_presets,
            develop::export_preset,
            develop::apply_edit,
            export::export_profiles,
            export::save_export_profile,
            export::delete_export_profile,
            export::export_config,
            export::set_export_config,
            export::watermark_preview,
            export::photo_ids,
            export::start_export,
            export::export_jobs,
            export::export_job_errors,
            export::pause_export,
            export::cancel_export,
            export::resume_export,
            export::delete_export_job,
        ])
        .run(tauri::generate_context!())
        .expect("falha ao iniciar o PhotoFlow Studio");
}

/// Menu do app em português (macOS). Compilado em todas as plataformas para ser conferido,
/// usado só no macOS (no Windows e no Linux não há barra de menus).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn menu_pt_br<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{Menu, PredefinedMenuItem as P, Submenu};
    let app_menu = Submenu::with_items(
        app,
        "PhotoFlow Studio",
        true,
        &[
            &P::about(app, Some("Sobre o PhotoFlow Studio"), None)?,
            &P::separator(app)?,
            &P::services(app, Some("Serviços"))?,
            &P::separator(app)?,
            &P::hide(app, Some("Ocultar PhotoFlow Studio"))?,
            &P::hide_others(app, Some("Ocultar outros"))?,
            &P::show_all(app, Some("Mostrar tudo"))?,
            &P::separator(app)?,
            &P::quit(app, Some("Sair do PhotoFlow Studio"))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Editar",
        true,
        &[
            &P::undo(app, Some("Desfazer"))?,
            &P::redo(app, Some("Refazer"))?,
            &P::separator(app)?,
            &P::cut(app, Some("Recortar"))?,
            &P::copy(app, Some("Copiar"))?,
            &P::paste(app, Some("Colar"))?,
            &P::select_all(app, Some("Selecionar tudo"))?,
        ],
    )?;
    let window = Submenu::with_items(
        app,
        "Janela",
        true,
        &[
            &P::minimize(app, Some("Minimizar"))?,
            &P::maximize(app, Some("Zoom"))?,
            &P::fullscreen(app, Some("Tela cheia"))?,
            &P::separator(app)?,
            &P::close_window(app, Some("Fechar janela"))?,
        ],
    )?;
    Menu::with_items(app, &[&app_menu, &edit, &window])
}
