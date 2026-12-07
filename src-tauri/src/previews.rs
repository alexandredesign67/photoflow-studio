//! Geração de prévias em segundo plano.
//!
//! Um único trabalhador por vez. Pedidos que chegam enquanto ele roda (nova importação,
//! por exemplo) ficam marcados e ele faz mais uma passada ao terminar. Ao trocar de
//! catálogo, a passada atual é cancelada.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pf_core::Catalog;
use pf_core::previews::{PreviewProgress, build_previews, previews_dir};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

#[derive(Default)]
pub struct PreviewCtl {
    running: bool,
    pending: bool,
    cancel: Option<Arc<AtomicBool>>,
}

/// Libera a pasta de prévias do catálogo atual para o protocolo `asset:` da interface.
pub fn allow_previews_dir(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(path) = state.catalog_path() {
        let dir = previews_dir(&path);
        let _ = std::fs::create_dir_all(&dir);
        let _ = app.asset_protocol_scope().allow_directory(&dir, true);
    }
}

/// Cancela a passada em andamento (troca ou fechamento de catálogo).
pub fn cancel_previews(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut ctl = state.previews.lock().unwrap();
    ctl.pending = false;
    if let Some(c) = &ctl.cancel {
        c.store(true, Ordering::Relaxed);
    }
}

/// Pede uma passada de geração de prévias para o catálogo aberto.
pub fn request_previews(app: &AppHandle) {
    allow_previews_dir(app);
    let state = app.state::<AppState>();
    {
        let mut ctl = state.previews.lock().unwrap();
        if ctl.running {
            ctl.pending = true;
            return;
        }
        ctl.running = true;
    }
    let threads = state.hardware.suggested_render_threads;
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("pf-previews".into())
        .spawn(move || {
            let app = handle;
            loop {
                let state = app.state::<AppState>();
                let cancel = Arc::new(AtomicBool::new(false));
                state.previews.lock().unwrap().cancel = Some(cancel.clone());
                if let Some(path) = state.catalog_path() {
                    let result = Catalog::open(&path).and_then(|cat| {
                        let app2 = app.clone();
                        let mut last = Instant::now() - Duration::from_secs(1);
                        build_previews(&cat, threads, cancel, move |p: &PreviewProgress| {
                            if p.done == p.total || last.elapsed() >= Duration::from_millis(250) {
                                last = Instant::now();
                                let _ = app2.emit("previews://progress", p);
                            }
                        })
                    });
                    match result {
                        Ok(report) => {
                            let _ = app.emit("previews://done", &report);
                        }
                        Err(e) => {
                            let _ = app.emit("previews://failed", e.to_string());
                        }
                    }
                }
                let mut ctl = state.previews.lock().unwrap();
                ctl.cancel = None;
                if ctl.pending {
                    ctl.pending = false;
                    continue;
                }
                ctl.running = false;
                break;
            }
        });
    if spawned.is_err() {
        app.state::<AppState>().previews.lock().unwrap().running = false;
    }
}
