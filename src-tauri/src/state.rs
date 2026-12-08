use pf_core::Catalog;
use pf_core::hardware::{HardwareInfo, Sampler};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Preferências do app fora do catálogo (qual catálogo abrir ao iniciar).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPrefs {
    pub last_catalog: Option<PathBuf>,
}

pub struct AppState {
    pub catalog: Mutex<Option<Catalog>>,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub pictures_dir: Option<PathBuf>,
    pub import_cancel: Mutex<Option<Arc<AtomicBool>>>,
    pub sampler: Mutex<Sampler>,
    pub hardware: HardwareInfo,
    pub previews: Mutex<crate::previews::PreviewCtl>,
    /// Imagem de trabalho da foto aberta no Develop.
    pub develop: Mutex<crate::develop::WorkingCache>,
    /// Original em resolução total da foto aberta, para o zoom 1:1.
    pub develop_full: Mutex<crate::develop::FullCache>,
    pub export: Mutex<crate::export::ExportCtl>,
}

impl AppState {
    pub fn new(config_dir: PathBuf, data_dir: PathBuf, pictures_dir: Option<PathBuf>) -> Self {
        AppState {
            catalog: Mutex::new(None),
            config_dir,
            data_dir,
            pictures_dir,
            import_cancel: Mutex::new(None),
            sampler: Mutex::new(Sampler::new()),
            hardware: pf_core::hardware::detect(),
            previews: Mutex::new(Default::default()),
            develop: Mutex::new(None),
            develop_full: Mutex::new(None),
            export: Mutex::new(Default::default()),
        }
    }

    fn prefs_path(&self) -> PathBuf {
        self.config_dir.join("preferences.json")
    }

    pub fn load_prefs(&self) -> AppPrefs {
        std::fs::read(self.prefs_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Grava preferências de forma atômica (temporário + rename).
    pub fn save_prefs(&self, prefs: &AppPrefs) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.config_dir)?;
        let tmp = self.config_dir.join("preferences.json.part");
        std::fs::write(&tmp, serde_json::to_vec_pretty(prefs).unwrap_or_default())?;
        std::fs::rename(tmp, self.prefs_path())
    }

    pub fn restore_last_catalog(&self) {
        if let Some(p) = self.load_prefs().last_catalog
            && p.is_file()
            && let Ok(cat) = Catalog::open(&p)
        {
            *self.catalog.lock().unwrap() = Some(cat);
        }
    }

    pub fn default_catalog_path(&self) -> PathBuf {
        self.pictures_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.clone())
            .join("PhotoFlow")
            .join("Catalogo.pfcat")
    }

    pub fn default_library_path(&self) -> PathBuf {
        self.pictures_dir
            .clone()
            .unwrap_or_else(|| self.data_dir.clone())
            .join("PhotoFlow")
            .join("Biblioteca")
    }

    pub fn catalog_path(&self) -> Option<PathBuf> {
        self.catalog
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.path().to_path_buf())
    }
}

pub fn backups_dir_for(catalog: &Path) -> PathBuf {
    catalog
        .parent()
        .map(|p| p.join("Backups"))
        .unwrap_or_else(|| PathBuf::from("Backups"))
}
