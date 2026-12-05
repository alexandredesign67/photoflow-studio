//! Detecção de hardware e configuração adaptativa de paralelismo.

use serde::Serialize;
use sysinfo::{Disks, System};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub total_memory_bytes: u64,
    pub available_memory_bytes: u64,
    pub disks: Vec<DiskInfo>,
    /// Threads sugeridas para trabalho de E/S + CPU (importação).
    pub suggested_import_threads: usize,
    /// Threads sugeridas para processamento de imagem (exportação, Fase 5/6).
    pub suggested_render_threads: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    pub name: String,
    pub mount_point: String,
    pub kind: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub removable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveUsage {
    pub cpu_percent: f32,
    pub per_core_percent: Vec<f32>,
    pub used_memory_bytes: u64,
    pub total_memory_bytes: u64,
    pub process_memory_bytes: u64,
}

pub fn detect() -> HardwareInfo {
    let fallback_logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let sys = System::new().ok().map(|mut s| {
        s.refresh_cpu_all();
        s.refresh_memory();
        s
    });
    let logical = sys
        .as_ref()
        .map(|s| s.cpus().len())
        .filter(|n| *n > 0)
        .unwrap_or(fallback_logical);
    let physical = System::physical_core_count()
        .ok()
        .filter(|n| *n > 0)
        .unwrap_or(logical);
    let total_mem = sys.as_ref().map(|s| s.total_memory()).unwrap_or(0);
    let disks = Disks::new_with_refreshed_list()
        .map(|d| list_disks(d.iter()))
        .unwrap_or_default();
    HardwareInfo {
        os: System::name().unwrap_or_else(|_| std::env::consts::OS.into()),
        os_version: System::os_version().unwrap_or_default(),
        arch: std::env::consts::ARCH.into(),
        cpu_brand: sys
            .as_ref()
            .and_then(|s| s.cpus().first().map(|c| c.brand().trim().to_string()))
            .unwrap_or_default(),
        physical_cores: physical,
        logical_cores: logical,
        total_memory_bytes: total_mem,
        available_memory_bytes: sys.as_ref().map(|s| s.available_memory()).unwrap_or(0),
        disks,
        suggested_import_threads: suggested_import_threads(physical, logical),
        suggested_render_threads: suggested_render_threads(physical, total_mem),
    }
}

/// Importação mistura leitura de disco e hash: alguns threads acima dos núcleos
/// físicos ajudam a esconder latência de E/S, mas deixamos folga para a UI.
/// Só volumes reais onde fotos podem morar: ignora sistemas de arquivos virtuais
/// (overlay, tmpfs…), volumes de sistema do macOS e montagens repetidas do mesmo dispositivo.
fn list_disks<'a>(disks: impl Iterator<Item = &'a sysinfo::Disk>) -> Vec<DiskInfo> {
    const VIRTUAL_FS: [&str; 9] = [
        "overlay", "tmpfs", "devtmpfs", "squashfs", "proc", "sysfs", "devfs", "autofs", "nullfs",
    ];
    let mut out: Vec<DiskInfo> = Vec::new();
    for d in disks {
        let fs = d.file_system().to_string_lossy().to_lowercase();
        let mount = d.mount_point().display().to_string();
        if d.total_space() == 0 || VIRTUAL_FS.contains(&fs.as_str()) {
            continue;
        }
        if mount.starts_with("/System/Volumes/") && mount != "/System/Volumes/Data" {
            continue;
        }
        let info = DiskInfo {
            name: d.name().to_string_lossy().into_owned(),
            mount_point: mount,
            kind: match d.kind() {
                sysinfo::DiskKind::SSD => "SSD".into(),
                sysinfo::DiskKind::HDD => "HDD".into(),
                _ => "—".into(),
            },
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
            removable: d.is_removable(),
        };
        // Mesmo dispositivo montado em vários lugares: fica o ponto de montagem mais curto.
        if let Some(prev) = out
            .iter_mut()
            .find(|p| !info.name.is_empty() && p.name == info.name)
        {
            if info.mount_point.len() < prev.mount_point.len() {
                *prev = info;
            }
            continue;
        }
        out.push(info);
    }
    out
}

pub fn suggested_import_threads(physical: usize, logical: usize) -> usize {
    (physical + 1)
        .min(logical.saturating_sub(1).max(1))
        .clamp(1, 12)
}

/// Renderização é limitada por CPU e memória: núcleos físicos − 1, e no máximo
/// ~1 worker a cada 1,5 GB de RAM (uma imagem de 24 MP em float32 RGBA ocupa ~380 MB
/// com buffers intermediários). Valor inicial; a Fase 6 ajusta por medição.
pub fn suggested_render_threads(physical: usize, total_mem: u64) -> usize {
    let by_cpu = physical.saturating_sub(1).max(1);
    let by_mem = ((total_mem as f64) / (1.5 * 1024.0 * 1024.0 * 1024.0))
        .floor()
        .max(1.0) as usize;
    by_cpu.min(by_mem).clamp(1, 16)
}

/// Amostrador de uso: mantém o estado entre chamadas (a CPU é medida por diferença).
pub struct Sampler {
    sys: Option<System>,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        Sampler {
            sys: System::new().ok(),
        }
    }

    pub fn sample(&mut self) -> Option<LiveUsage> {
        let sys = self.sys.as_mut()?;
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let pid = sysinfo::get_current_pid().ok();
        if let Some(pid) = pid {
            sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        }
        Some(LiveUsage {
            cpu_percent: sys.global_cpu_usage(),
            per_core_percent: sys.cpus().iter().map(|c| c.usage()).collect(),
            used_memory_bytes: sys.used_memory(),
            total_memory_bytes: sys.total_memory(),
            process_memory_bytes: pid
                .and_then(|p| sys.process(p))
                .map(|p| p.memory())
                .unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_suggestions_are_conservative() {
        // Ryzen 5 5600G: 6 núcleos / 12 threads, 32 GB
        assert_eq!(suggested_import_threads(6, 12), 7);
        assert_eq!(suggested_render_threads(6, 32 * 1024 * 1024 * 1024), 5);
        // máquina de 4 threads, 8 GB
        assert_eq!(suggested_import_threads(2, 4), 3);
        assert_eq!(suggested_render_threads(2, 8 * 1024 * 1024 * 1024), 1);
        assert_eq!(suggested_render_threads(1, 512 * 1024 * 1024), 1);
    }
}
