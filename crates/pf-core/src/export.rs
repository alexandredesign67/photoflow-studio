//! Exportação (Fase 5): perfis, fila de trabalhos, marca d'água, nomes e gravação segura.
//!
//! - Cada foto é revelada a partir do original com a edição atual (mesmo motor do
//!   Develop), redimensionada em espaço linear e só então codificada.
//! - O arquivo é gravado em temporário na pasta de destino e renomeado **sem sobrescrever**:
//!   se o nome existir, ganha " (2)", " (3)"…
//! - Um trabalho guarda uma cópia da configuração usada e o estado de cada foto; se o app
//!   fechar no meio, o trabalho fica "interrompido" e pode ser retomado (as prontas não são
//!   refeitas).
//! - Exportação inteligente: opcionalmente pula fotos já exportadas para a mesma pasta com a
//!   mesma edição e a mesma configuração, cujo arquivo ainda existe.
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use image::imageops::FilterType;
use image::{RgbImage, RgbaImage};
use rayon::prelude::*;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::Catalog;
use crate::develop::{DevelopParams, WorkingImage, decode_linear_ex, render, render_rgb8_image};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::now_rfc3339;

// ---------------------------------------------------------------- configuração

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resize {
    /// long_edge | short_edge | width | height
    pub mode: String,
    pub pixels: u32,
}

impl Default for Resize {
    fn default() -> Self {
        Resize {
            mode: "long_edge".into(),
            pixels: 2048,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetadataOptions {
    /// Câmera, lente, exposição e data (EXIF).
    pub exif: bool,
    /// Autor e direitos autorais (campos IPTC Core, gravados em XMP).
    pub iptc: bool,
    /// Nota (estrelas) e evento (XMP).
    pub xmp: bool,
    /// O PhotoFlow ainda não guarda GPS no catálogo: nunca é gravado. Mantido no perfil
    /// por compatibilidade.
    pub strip_gps: bool,
}

impl Default for MetadataOptions {
    fn default() -> Self {
        MetadataOptions {
            exif: true,
            iptc: true,
            xmp: true,
            strip_gps: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    /// Só "jpeg" por enquanto.
    pub format: String,
    pub quality: u8,
    pub resize: Option<Resize>,
    pub allow_upscale: bool,
    pub watermark: bool,
    /// Só "sRGB".
    pub color_space: String,
    pub metadata: MetadataOptions,
    /// Padrão de nome: {original} {seq} {date} {time} {event} {camera} {rating}
    pub rename: String,
    /// Resolução gravada no arquivo (pixels por polegada). Não muda os pixels; só informa
    /// o tamanho de impressão.
    pub dpi: u16,
    /// Nitidez de saída, aplicada depois do redimensionamento.
    pub sharpen: Option<OutputSharpen>,
    /// Limite de tamanho do arquivo (KB). A qualidade é reduzida até caber.
    pub max_kb: Option<u32>,
}

/// Nitidez de saída. `target`: screen | matte | glossy; `amount`: low | standard | high.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSharpen {
    pub target: String,
    pub amount: String,
}

impl Default for OutputSharpen {
    fn default() -> Self {
        OutputSharpen {
            target: "screen".into(),
            amount: "standard".into(),
        }
    }
}

impl OutputSharpen {
    /// (raio em pixels, intensidade) da máscara de nitidez.
    pub fn strength(&self, long_edge: u32) -> (f32, f32) {
        // No papel o ponto é maior: raio maior em imagens grandes; brilhante pede menos
        // intensidade que fosco (o papel fosco espalha a tinta).
        let radius = match self.target.as_str() {
            "matte" | "glossy" => (long_edge as f32 / 3000.0).clamp(0.8, 1.6),
            _ => 0.6,
        };
        let base = match self.target.as_str() {
            "matte" => 0.9,
            "glossy" => 0.7,
            _ => 0.6,
        };
        let k = match self.amount.as_str() {
            "low" => 0.6,
            "high" => 1.6,
            _ => 1.0,
        };
        (radius, base * k)
    }
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            format: "jpeg".into(),
            quality: 90,
            resize: None,
            allow_upscale: false,
            watermark: false,
            color_space: "sRGB".into(),
            metadata: MetadataOptions::default(),
            rename: "{original}".into(),
            dpi: 72,
            sharpen: None,
            max_kb: None,
        }
    }
}

impl ExportSettings {
    pub fn validate(&self) -> Result<()> {
        if self.format != "jpeg" {
            return Err(Error::Other(format!(
                "formato não suportado: {} (por enquanto só JPEG)",
                self.format
            )));
        }
        if !(1..=100).contains(&self.quality) {
            return Err(Error::Other("qualidade deve ficar entre 1 e 100".into()));
        }
        if let Some(r) = &self.resize {
            if !["long_edge", "short_edge", "width", "height"].contains(&r.mode.as_str()) {
                return Err(Error::Other(format!(
                    "modo de tamanho inválido: {}",
                    r.mode
                )));
            }
            if !(16..=20000).contains(&r.pixels) {
                return Err(Error::Other(
                    "tamanho deve ficar entre 16 e 20000 pixels".into(),
                ));
            }
        }
        if !(1..=3000).contains(&self.dpi) {
            return Err(Error::Other(
                "resolução deve ficar entre 1 e 3000 ppi".into(),
            ));
        }
        if let Some(sh) = &self.sharpen
            && (!["screen", "matte", "glossy"].contains(&sh.target.as_str())
                || !["low", "standard", "high"].contains(&sh.amount.as_str()))
        {
            return Err(Error::Other("opção de nitidez de saída inválida".into()));
        }
        if let Some(kb) = self.max_kb
            && !(10..=1_000_000).contains(&kb)
        {
            return Err(Error::Other(
                "limite de tamanho deve ficar entre 10 e 1000000 K".into(),
            ));
        }
        if self.rename.trim().is_empty() || self.rename.chars().count() > 200 {
            return Err(Error::Other("padrão de nome vazio ou longo demais".into()));
        }
        Ok(())
    }

    /// Tamanho final para uma imagem `w`×`h` (orientação já aplicada).
    pub fn target_size(&self, w: u32, h: u32) -> (u32, u32) {
        let Some(r) = &self.resize else { return (w, h) };
        let (w_f, h_f) = (w as f64, h as f64);
        let scale = match r.mode.as_str() {
            "short_edge" => r.pixels as f64 / w_f.min(h_f),
            "width" => r.pixels as f64 / w_f,
            "height" => r.pixels as f64 / h_f,
            _ => r.pixels as f64 / w_f.max(h_f),
        };
        if scale >= 1.0 && !self.allow_upscale {
            return (w, h);
        }
        (
            ((w_f * scale).round() as u32).max(1),
            ((h_f * scale).round() as u32).max(1),
        )
    }
}

/// Marca d'água: imagem PNG (com transparência) do fotógrafo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatermarkConfig {
    pub path: Option<String>,
    /// top_left | top | top_right | left | center | right | bottom_left | bottom | bottom_right
    pub position: String,
    /// Largura da marca em % da largura da foto.
    pub scale_pct: f32,
    /// 0–1.
    pub opacity: f32,
    /// Margem em % do lado menor.
    pub margin_pct: f32,
}

impl Default for WatermarkConfig {
    fn default() -> Self {
        WatermarkConfig {
            path: None,
            position: "bottom_right".into(),
            scale_pct: 20.0,
            opacity: 0.8,
            margin_pct: 3.0,
        }
    }
}

/// Autoria gravada nos metadados.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    pub author: String,
    pub copyright: String,
}

pub const WATERMARK_KEY: &str = "export.watermark";
pub const IDENTITY_KEY: &str = "export.identity";

#[derive(Debug, Clone, Serialize)]
pub struct ExportProfile {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub settings: ExportSettings,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportJobRow {
    pub id: String,
    pub profile_name: String,
    pub dest_path: String,
    pub status: String,
    pub total: i64,
    pub done: i64,
    pub failed: i64,
    pub skipped: i64,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportProgress {
    pub job_id: String,
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub skipped: usize,
    pub current: Option<String>,
    pub status: String,
    /// Fotos concluídas (prontas, puladas ou com erro) desde que este trabalho começou ou
    /// foi retomado, e o tempo gasto nisso: a interface mostra fotos/s e o tempo restante.
    pub run_done: usize,
    pub elapsed_ms: u64,
    /// Fotos em paralelo neste trabalho.
    pub threads: usize,
    /// Tempo somado de cada etapa ([`STAGE_NAMES`]), em ms, das fotos feitas nesta rodada.
    pub stages_ms: Vec<u64>,
}

/// Exportações em andamento. Trabalhos em segundo plano (prévias) esperam enquanto houver
/// alguma, para a exportação ter todos os núcleos.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

pub fn export_running() -> bool {
    RUNNING.load(Ordering::Relaxed) > 0
}

/// Espera enquanto houver exportação em andamento (ou até `cancel`). Para laços de fundo.
pub fn yield_to_export(cancel: &AtomicBool) {
    while export_running() && !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

struct RunningGuard;
impl RunningGuard {
    fn new() -> Self {
        RUNNING.fetch_add(1, Ordering::Relaxed);
        RunningGuard
    }
}
impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Etapas medidas da exportação, na ordem de [`STAGE_NAMES`].
pub const STAGE_NAMES: [&str; 7] = [
    "ler",
    "decodificar",
    "redimensionar",
    "revelar",
    "nitidez de saída e marca",
    "codificar",
    "gravar",
];

thread_local! {
    static STAGES: Cell<[u64; 7]> = const { Cell::new([0; 7]) };
}

/// Soma o tempo desde `t` à etapa `i` desta thread e devolve um novo marco.
fn stage(i: usize, t: Instant) -> Instant {
    let now = Instant::now();
    STAGES.with(|s| {
        let mut v = s.get();
        v[i] += (now - t).as_micros() as u64;
        s.set(v);
    });
    now
}

fn take_stages() -> [u64; 7] {
    STAGES.with(|s| s.replace([0; 7]))
}

/// Uma foto a exportar, com tudo o que é preciso para revelá-la e nomeá-la.
#[derive(Debug, Clone)]
pub struct ExportItem {
    pub photo_id: String,
    pub position: i64,
    pub path: PathBuf,
    pub format: Format,
    pub file_name: String,
    pub missing: bool,
    pub capture_time: Option<String>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<i64>,
    pub exposure_time: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub rating: i64,
    pub event: Option<String>,
    pub edit_version: Option<i64>,
    pub params: DevelopParams,
    /// Dimensões do catálogo (RAW: do sensor), se conhecidas.
    pub width: Option<i64>,
    pub height: Option<i64>,
}

// ---------------------------------------------------------------- catálogo

impl Catalog {
    pub fn export_profiles(&self) -> Result<Vec<ExportProfile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, builtin, settings_json FROM export_profiles ORDER BY builtin DESC, name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, i64>(2)? == 1,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<(String, String, bool, String)>>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, name, builtin, json)| ExportProfile {
                id,
                name,
                builtin,
                settings: serde_json::from_str(&json).unwrap_or_default(),
            })
            .collect())
    }

    /// Cria (id = None) ou atualiza um perfil. Devolve o id.
    pub fn save_export_profile(
        &self,
        id: Option<&str>,
        name: &str,
        settings: &ExportSettings,
    ) -> Result<String> {
        settings.validate()?;
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Other(
                "o nome do perfil deve ter de 1 a 100 caracteres".into(),
            ));
        }
        let json = serde_json::to_string(settings).map_err(|e| Error::Other(e.to_string()))?;
        let now = now_rfc3339();
        let dup: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM export_profiles WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        if dup.as_deref().is_some_and(|d| Some(d) != id) {
            return Err(Error::Other(format!(
                "já existe um perfil chamado “{name}”"
            )));
        }
        match id {
            Some(id) => {
                let n = self.conn.execute(
                    "UPDATE export_profiles SET name = ?2, settings_json = ?3, updated_at = ?4 WHERE id = ?1",
                    params![id, name, json, now],
                )?;
                if n == 0 {
                    return Err(Error::Other("perfil não encontrado".into()));
                }
                Ok(id.to_string())
            }
            None => {
                let id = uuid::Uuid::now_v7().to_string();
                self.conn.execute(
                    "INSERT INTO export_profiles (id, name, builtin, settings_json, created_at, updated_at) VALUES (?1, ?2, 0, ?3, ?4, ?4)",
                    params![id, name, json, now],
                )?;
                Ok(id)
            }
        }
    }

    pub fn delete_export_profile(&self, id: &str) -> Result<()> {
        let builtin: Option<i64> = self
            .conn
            .query_row(
                "SELECT builtin FROM export_profiles WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if builtin == Some(1) {
            return Err(Error::Other(
                "perfis padrão não podem ser excluídos (podem ser editados)".into(),
            ));
        }
        self.conn
            .execute("DELETE FROM export_profiles WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Cria um trabalho na fila com uma cópia da configuração do perfil.
    pub fn create_export_job(
        &self,
        profile_id: &str,
        photo_ids: &[String],
        dest: &Path,
    ) -> Result<String> {
        if photo_ids.is_empty() {
            return Err(Error::Other("nenhuma foto para exportar".into()));
        }
        if !dest.is_absolute() {
            return Err(Error::Other("escolha uma pasta de destino".into()));
        }
        let (name, json): (String, String) = self
            .conn
            .query_row(
                "SELECT name, settings_json FROM export_profiles WHERE id = ?1",
                params![profile_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| Error::Other("perfil não encontrado".into()))?;
        let settings: ExportSettings =
            serde_json::from_str(&json).map_err(|e| Error::Other(e.to_string()))?;
        settings.validate()?;
        let id = uuid::Uuid::now_v7().to_string();
        let now = now_rfc3339();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO export_jobs (id, profile_id, settings_json, dest_path, status, total, created_at, profile_name)
             VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?6, ?7)",
            params![id, profile_id, json, dest.to_string_lossy(), photo_ids.len() as i64, now, name],
        )?;
        {
            let mut ins = tx.prepare(
                "INSERT OR IGNORE INTO export_history (id, job_id, photo_id, status, position) VALUES (?1, ?2, ?3, 'pending', ?4)",
            )?;
            for (i, pid) in photo_ids.iter().enumerate() {
                ins.execute(params![
                    uuid::Uuid::now_v7().to_string(),
                    id,
                    pid,
                    i as i64 + 1
                ])?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn export_jobs(&self, limit: i64) -> Result<Vec<ExportJobRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT j.id, j.profile_name, j.dest_path, j.status, j.total,
                    (SELECT count(*) FROM export_history h WHERE h.job_id = j.id AND h.status = 'done'),
                    (SELECT count(*) FROM export_history h WHERE h.job_id = j.id AND h.status = 'failed'),
                    (SELECT count(*) FROM export_history h WHERE h.job_id = j.id AND h.status = 'skipped'),
                    j.created_at, j.started_at, j.finished_at
             FROM export_jobs j ORDER BY j.created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit.clamp(1, 500)], |r| {
                Ok(ExportJobRow {
                    id: r.get(0)?,
                    profile_name: r.get(1)?,
                    dest_path: r.get(2)?,
                    status: r.get(3)?,
                    total: r.get(4)?,
                    done: r.get(5)?,
                    failed: r.get(6)?,
                    skipped: r.get(7)?,
                    created_at: r.get(8)?,
                    started_at: r.get(9)?,
                    finished_at: r.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Erros de um trabalho: (arquivo, mensagem).
    pub fn export_job_errors(&self, job_id: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.file_name, coalesce(h.error, '') FROM export_history h JOIN photos p ON p.id = h.photo_id
             WHERE h.job_id = ?1 AND h.status = 'failed' ORDER BY h.position LIMIT 500",
        )?;
        let rows = stmt
            .query_map(params![job_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Próximo trabalho da fila (o mais antigo).
    pub fn next_queued_export(&self) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM export_jobs WHERE status = 'queued' ORDER BY created_at LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Volta à fila um trabalho pausado, interrompido, cancelado ou com falhas.
    /// As fotos com falha são tentadas de novo; as prontas não são refeitas.
    pub fn resume_export_job(&self, job_id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE export_history SET status = 'pending', error = NULL WHERE job_id = ?1 AND status = 'failed'",
            params![job_id],
        )?;
        let n = tx.execute(
            "UPDATE export_jobs SET status = 'queued', finished_at = NULL
             WHERE id = ?1 AND status IN ('paused', 'interrupted', 'cancelled', 'failed', 'completed')",
            params![job_id],
        )?;
        tx.commit()?;
        if n == 0 {
            return Err(Error::Other(
                "este trabalho não pode ser retomado agora".into(),
            ));
        }
        Ok(())
    }

    /// Tira da fila um trabalho que ainda não começou.
    pub fn cancel_queued_export(&self, job_id: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE export_jobs SET status = 'cancelled', finished_at = ?2 WHERE id = ?1 AND status = 'queued'",
            params![job_id, now_rfc3339()],
        )? > 0)
    }

    /// Todos os ids de uma consulta (sem paginação), na ordem da consulta.
    pub fn photo_ids(&self, q: &crate::catalog::PhotoQuery) -> Result<Vec<String>> {
        let mut out = Vec::new();
        loop {
            let page = self.list_photos(&crate::catalog::PhotoQuery {
                offset: Some(out.len() as i64),
                limit: Some(2000),
                ..q.clone()
            })?;
            let n = page.items.len();
            out.extend(page.items.into_iter().map(|p| p.id));
            if n == 0 || out.len() as i64 >= page.total {
                return Ok(out);
            }
        }
    }

    pub fn delete_export_job(&self, job_id: &str) -> Result<()> {
        let n = self.conn.execute(
            "DELETE FROM export_jobs WHERE id = ?1 AND status <> 'running'",
            params![job_id],
        )?;
        if n == 0 {
            return Err(Error::Other(
                "trabalho em andamento não pode ser removido".into(),
            ));
        }
        Ok(())
    }

    fn set_job_status(&self, job_id: &str, status: &str) -> Result<()> {
        let now = now_rfc3339();
        let finished = matches!(status, "completed" | "failed" | "cancelled" | "paused");
        self.conn.execute(
            "UPDATE export_jobs SET status = ?2,
               started_at = CASE WHEN ?2 = 'running' AND started_at IS NULL THEN ?3 ELSE started_at END,
               finished_at = CASE WHEN ?4 THEN ?3 ELSE NULL END,
               done = (SELECT count(*) FROM export_history h WHERE h.job_id = ?1 AND h.status IN ('done', 'skipped')),
               failed = (SELECT count(*) FROM export_history h WHERE h.job_id = ?1 AND h.status = 'failed')
             WHERE id = ?1",
            params![job_id, status, now, finished],
        )?;
        Ok(())
    }

    fn pending_items(&self, job_id: &str) -> Result<Vec<ExportItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, h.position, f.path, p.rel_path, p.format, p.file_name, p.missing, p.capture_time,
                    p.camera_make, p.camera_model, p.lens, p.iso, p.exposure_time, p.f_number, p.focal_length,
                    p.rating, ev.name, p.current_edit_version,
                    (SELECT e.params_json FROM edits e WHERE e.photo_id = p.id AND e.version = p.current_edit_version),
                    p.width, p.height
             FROM export_history h
             JOIN photos p ON p.id = h.photo_id
             JOIN folders f ON f.id = p.folder_id
             LEFT JOIN events ev ON ev.id = p.event_id
             WHERE h.job_id = ?1 AND h.status = 'pending'
             ORDER BY h.position",
        )?;
        let rows = stmt
            .query_map(params![job_id], |r| {
                let folder: String = r.get(2)?;
                let rel: String = r.get(3)?;
                let fmt: String = r.get(4)?;
                let json: Option<String> = r.get(18)?;
                Ok((
                    ExportItem {
                        photo_id: r.get(0)?,
                        position: r.get(1)?,
                        path: Path::new(&folder).join(rel),
                        format: Format::from_db(&fmt).unwrap_or(Format::Jpeg),
                        file_name: r.get(5)?,
                        missing: r.get::<_, i64>(6)? == 1,
                        capture_time: r.get(7)?,
                        camera_make: r.get(8)?,
                        camera_model: r.get(9)?,
                        lens: r.get(10)?,
                        iso: r.get(11)?,
                        exposure_time: r.get(12)?,
                        f_number: r.get(13)?,
                        focal_length: r.get(14)?,
                        rating: r.get(15)?,
                        event: r.get(16)?,
                        edit_version: r.get(17)?,
                        params: DevelopParams::default(),
                        width: r.get(19)?,
                        height: r.get(20)?,
                    },
                    json,
                    fmt,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(mut it, json, fmt)| {
                if Format::from_db(&fmt).is_none() {
                    return Err(Error::Other(format!("formato desconhecido: {fmt}")));
                }
                if let Some(j) = json {
                    it.params = DevelopParams::from_json(&j)?;
                }
                Ok(it)
            })
            .collect()
    }

    /// Exportação anterior idêntica cujo arquivo ainda existe na pasta de destino.
    fn previous_identical(
        &self,
        photo_id: &str,
        edit_version: Option<i64>,
        settings_hash: &str,
        dest: &Path,
    ) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT h.output_path FROM export_history h
             WHERE h.photo_id = ?1 AND h.status = 'done' AND h.settings_hash = ?2 AND h.edit_version IS ?3
             ORDER BY h.finished_at DESC LIMIT 20",
        )?;
        let paths = stmt
            .query_map(params![photo_id, settings_hash, edit_version], |r| {
                r.get::<_, Option<String>>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(paths.into_iter().flatten().find(|p| {
            let p = Path::new(p);
            p.parent() == Some(dest) && p.is_file()
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_item(
        &self,
        job_id: &str,
        photo_id: &str,
        status: &str,
        output: Option<&str>,
        bytes: Option<u64>,
        ms: Option<u128>,
        error: Option<&str>,
        edit_version: Option<i64>,
        settings_hash: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE export_history SET status = ?3, output_path = ?4, bytes = ?5, duration_ms = ?6, error = ?7,
               finished_at = ?8, edit_version = ?9, settings_hash = ?10
             WHERE job_id = ?1 AND photo_id = ?2",
            params![
                job_id,
                photo_id,
                status,
                output,
                bytes.map(|b| b as i64),
                ms.map(|m| m as i64),
                error,
                now_rfc3339(),
                edit_version,
                settings_hash
            ],
        )?;
        Ok(())
    }
}

// ---------------------------------------------------------------- nomes

/// Monta o nome (sem extensão) a partir do padrão.
pub fn file_stem_for(pattern: &str, it: &ExportItem) -> String {
    let original = Path::new(&it.file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| it.file_name.clone());
    let date = it
        .capture_time
        .as_deref()
        .map(|t| t.get(0..10).unwrap_or(t).to_string());
    let time = it
        .capture_time
        .as_deref()
        .and_then(|t| t.get(11..19))
        .map(|t| t.replace(':', ""));
    let out = pattern
        .replace("{original}", &original)
        .replace("{seq}", &format!("{:04}", it.position))
        .replace("{date}", date.as_deref().unwrap_or("sem-data"))
        .replace("{time}", time.as_deref().unwrap_or("000000"))
        .replace("{event}", it.event.as_deref().unwrap_or("sem-evento"))
        .replace("{camera}", it.camera_model.as_deref().unwrap_or("camera"))
        .replace("{rating}", &it.rating.to_string());
    let clean: String = out
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    let clean: String = clean.chars().take(150).collect();
    // Nomes reservados do Windows.
    let upper = clean.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    if clean.is_empty() || reserved {
        format!("{original}-{:04}", it.position)
    } else {
        clean
    }
}

/// Nome livre na pasta (não existe no disco nem foi reservado neste lote).
fn unique_name(dest: &Path, stem: &str, ext: &str, taken: &mut HashSet<String>) -> String {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let key = name.to_lowercase();
        if !taken.contains(&key) && !dest.join(&name).exists() {
            taken.insert(key);
            return name;
        }
        n += 1;
    }
}

// ---------------------------------------------------------------- imagem

/// Aplica a marca d'água (PNG com alfa) sobre a foto.
pub fn apply_watermark(img: &mut RgbImage, mark: &RgbaImage, cfg: &WatermarkConfig) {
    let (w, h) = img.dimensions();
    let target_w = ((w as f32 * cfg.scale_pct.clamp(1.0, 100.0) / 100.0).round() as u32).max(1);
    let target_h = ((mark.height() as f32 * target_w as f32 / mark.width().max(1) as f32).round()
        as u32)
        .max(1);
    if target_w > w || target_h > h {
        return;
    }
    let mark = image::imageops::resize(mark, target_w, target_h, FilterType::CatmullRom);
    let margin = (w.min(h) as f32 * cfg.margin_pct.clamp(0.0, 25.0) / 100.0).round() as u32;
    let (left, center_x, right) = (
        margin,
        (w - target_w) / 2,
        w - target_w - margin.min(w - target_w),
    );
    let (top, center_y, bottom) = (
        margin,
        (h - target_h) / 2,
        h - target_h - margin.min(h - target_h),
    );
    let (x, y) = match cfg.position.as_str() {
        "top_left" => (left, top),
        "top" => (center_x, top),
        "top_right" => (right, top),
        "left" => (left, center_y),
        "center" => (center_x, center_y),
        "right" => (right, center_y),
        "bottom_left" => (left, bottom),
        "bottom" => (center_x, bottom),
        _ => (right, bottom),
    };
    let x = x.min(w - target_w);
    let y = y.min(h - target_h);
    let opacity = cfg.opacity.clamp(0.0, 1.0);
    for (mx, my, p) in mark.enumerate_pixels() {
        let a = p.0[3] as f32 / 255.0 * opacity;
        if a <= 0.0 {
            continue;
        }
        let d = img.get_pixel_mut(x + mx, y + my);
        for c in 0..3 {
            d.0[c] = (d.0[c] as f32 * (1.0 - a) + p.0[c] as f32 * a).round() as u8;
        }
    }
}

fn rational_from_exposure(s: &str) -> Option<exif::Rational> {
    let s = s.trim();
    if let Some((n, d)) = s.split_once('/') {
        let (n, d) = (n.trim().parse::<u32>().ok()?, d.trim().parse::<u32>().ok()?);
        (d > 0).then_some(exif::Rational { num: n, denom: d })
    } else {
        let v: f64 = s.parse().ok()?;
        (v > 0.0).then(|| exif::Rational {
            num: (v * 1000.0).round() as u32,
            denom: 1000,
        })
    }
}

/// Bloco TIFF do EXIF com os dados do catálogo. Orientação = 1 (pixels já girados).
fn exif_block(it: &ExportItem, ident: &Identity, w: u32, h: u32) -> Option<Vec<u8>> {
    use exif::experimental::Writer;
    use exif::{Field, In, Rational, Tag, Value};
    let ascii = |tag: Tag, s: &str| Field {
        tag,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![s.as_bytes().to_vec()]),
    };
    let mut fields = vec![
        ascii(Tag::Software, "PhotoFlow Studio"),
        Field {
            tag: Tag::Orientation,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![1]),
        },
        Field {
            tag: Tag::PixelXDimension,
            ifd_num: In::PRIMARY,
            value: Value::Long(vec![w]),
        },
        Field {
            tag: Tag::PixelYDimension,
            ifd_num: In::PRIMARY,
            value: Value::Long(vec![h]),
        },
    ];
    if let Some(v) = &it.camera_make {
        fields.push(ascii(Tag::Make, v));
    }
    if let Some(v) = &it.camera_model {
        fields.push(ascii(Tag::Model, v));
    }
    if let Some(v) = &it.lens {
        fields.push(ascii(Tag::LensModel, v));
    }
    if let Some(t) = it.capture_time.as_deref().and_then(|t| t.get(0..19)) {
        let exif_dt = format!("{}:{}:{} {}", &t[0..4], &t[5..7], &t[8..10], &t[11..19]);
        fields.push(ascii(Tag::DateTimeOriginal, &exif_dt));
    }
    if let Some(r) = it.exposure_time.as_deref().and_then(rational_from_exposure) {
        fields.push(Field {
            tag: Tag::ExposureTime,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![r]),
        });
    }
    if let Some(f) = it.f_number.filter(|f| *f > 0.0) {
        fields.push(Field {
            tag: Tag::FNumber,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![Rational {
                num: (f * 10.0).round() as u32,
                denom: 10,
            }]),
        });
    }
    if let Some(f) = it.focal_length.filter(|f| *f > 0.0) {
        fields.push(Field {
            tag: Tag::FocalLength,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![Rational {
                num: (f * 10.0).round() as u32,
                denom: 10,
            }]),
        });
    }
    if let Some(iso) = it.iso.and_then(|v| u16::try_from(v).ok()) {
        fields.push(Field {
            tag: Tag::PhotographicSensitivity,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![iso]),
        });
    }
    if !ident.author.trim().is_empty() {
        fields.push(ascii(Tag::Artist, ident.author.trim()));
    }
    if !ident.copyright.trim().is_empty() {
        fields.push(ascii(Tag::Copyright, ident.copyright.trim()));
    }
    let mut w = Writer::new();
    for f in &fields {
        w.push_field(f);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    w.write(&mut out, false).ok()?;
    Some(out.into_inner())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xmp_packet(it: &ExportItem, ident: &Identity, m: &MetadataOptions) -> String {
    let mut attrs = String::from(r#" xmp:CreatorTool="PhotoFlow Studio""#);
    let mut body = String::new();
    if m.xmp && it.rating > 0 {
        attrs.push_str(&format!(r#" xmp:Rating="{}""#, it.rating));
    }
    if m.iptc && !ident.author.trim().is_empty() {
        body.push_str(&format!(
            "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>",
            xml_escape(ident.author.trim())
        ));
    }
    if m.iptc && !ident.copyright.trim().is_empty() {
        body.push_str(&format!(
            r#"<dc:rights><rdf:Alt><rdf:li xml:lang="x-default">{}</rdf:li></rdf:Alt></dc:rights>"#,
            xml_escape(ident.copyright.trim())
        ));
    }
    if m.xmp
        && let Some(ev) = &it.event
    {
        body.push_str(&format!(
            "<dc:subject><rdf:Bag><rdf:li>{}</rdf:li></rdf:Bag></dc:subject>",
            xml_escape(ev)
        ));
    }
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"{attrs}>{body}</rdf:Description>\
</rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
    )
}

/// Insere segmentos APP1 logo depois do SOI do JPEG (e do JFIF/APP0, se houver, que
/// pela norma vem primeiro).
fn insert_app1(jpeg: Vec<u8>, segments: &[Vec<u8>]) -> Vec<u8> {
    if segments.is_empty() || jpeg.len() < 2 || jpeg[0..2] != [0xFF, 0xD8] {
        return jpeg;
    }
    let mut at = 2;
    if jpeg.len() > 6 && jpeg[2..4] == [0xFF, 0xE0] {
        at = (4 + u16::from_be_bytes([jpeg[4], jpeg[5]]) as usize).min(jpeg.len());
    }
    let mut out =
        Vec::with_capacity(jpeg.len() + segments.iter().map(|s| s.len() + 4).sum::<usize>());
    out.extend_from_slice(&jpeg[0..at]);
    for s in segments {
        let len = s.len() + 2;
        if len > 0xFFFF {
            continue;
        }
        out.extend_from_slice(&[0xFF, 0xE1, (len >> 8) as u8, (len & 0xFF) as u8]);
        out.extend_from_slice(s);
    }
    out.extend_from_slice(&jpeg[at..]);
    out
}

/// Caminho rápido para JPEG: decodifica já reduzido (DCT em M/8), redimensiona em 8 bits
/// com SIMD direto para o tamanho final e revela nesse tamanho pela tabela 3D
/// ([`render_rgb8_image`]). `None`: não é JPEG ou o libjpeg-turbo recusou o arquivo.
fn fast_jpeg_render(
    it: &ExportItem,
    settings: &ExportSettings,
    need_long: Option<u32>,
) -> Result<Option<RgbImage>> {
    if it.format != Format::Jpeg {
        return Ok(None);
    }
    let t = Instant::now();
    let bytes = std::fs::read(&it.path).map_err(|e| Error::io(&it.path, e))?;
    let t = stage(0, t);
    let Some(dec) = crate::jpeg::decode_bytes(&bytes, need_long) else {
        return Ok(None);
    };
    drop(bytes);
    let t = stage(1, t);
    let (tw, th) = settings.target_size(dec.image.width(), dec.image.height());
    let img = crate::jpeg::resize_rgb8(&dec.image, tw, th, true)?;
    drop(dec.image);
    let t = stage(2, t);
    let scale = tw.max(th) as f32 / dec.full_long.max(1) as f32;
    let out = render_rgb8_image(&img, scale, &it.params);
    stage(3, t);
    Ok(Some(out))
}

/// Revela, redimensiona, aplica marca d'água e codifica uma foto. Devolve o JPEG.
pub fn render_for_export(
    it: &ExportItem,
    settings: &ExportSettings,
    mark: Option<(&RgbaImage, &WatermarkConfig)>,
    ident: &Identity,
) -> Result<Vec<u8>> {
    // Se a saída precisar de no máximo metade da resolução do sensor, o RAW é decodificado
    // em meia resolução (bem mais rápido). Como a orientação pode trocar largura e altura,
    // usa o maior lado possível entre as duas orientações.
    let need_long = match (&settings.resize, it.width, it.height) {
        (Some(_), Some(w), Some(h)) if w > 0 && h > 0 => {
            let (w, h) = (w as u32, h as u32);
            let (a, b) = settings.target_size(w, h);
            let (c, d) = settings.target_size(h, w);
            Some(a.max(b).max(c).max(d))
        }
        _ => None,
    };
    let mut img = match fast_jpeg_render(it, settings, need_long)? {
        Some(img) => img,
        None => {
            let t = Instant::now();
            let (lin, kind, full_long) = decode_linear_ex(&it.path, it.format, need_long)?;
            let (tw, th) = settings.target_size(lin.width(), lin.height());
            let lin = if (tw, th) != lin.dimensions() {
                image::imageops::resize(&lin, tw, th, FilterType::Lanczos3)
            } else {
                lin
            };
            let scale = lin.width().max(lin.height()) as f32 / full_long.max(1) as f32;
            let img = render(
                &WorkingImage::from_linear(lin, kind).with_scale(scale),
                &it.params,
            )
            .image;
            stage(3, t);
            img
        }
    };
    let t = Instant::now();
    if let Some(sh) = &settings.sharpen {
        let (radius, amount) = sh.strength(img.width().max(img.height()));
        unsharp_luma(&mut img, radius, amount);
    }
    if let Some((m, cfg)) = mark {
        apply_watermark(&mut img, m, cfg);
    }
    stage(4, t);
    let mut segs = Vec::new();
    if settings.metadata.exif
        && let Some(tiff) = exif_block(it, ident, img.width(), img.height())
    {
        let mut s = b"Exif\0\0".to_vec();
        s.extend_from_slice(&tiff);
        segs.push(s);
    }
    if settings.metadata.xmp || settings.metadata.iptc {
        let mut s = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        s.extend_from_slice(xmp_packet(it, ident, &settings.metadata).as_bytes());
        segs.push(s);
    }
    let encode = |q: u8| -> Result<Vec<u8>> {
        let t = Instant::now();
        let out = insert_app1(crate::jpeg::encode(&img, q, settings.dpi)?, &segs);
        stage(5, t);
        Ok(out)
    };
    let first = encode(settings.quality)?;
    let Some(kb) = settings.max_kb else {
        return Ok(first);
    };
    let limit = kb as usize * 1024;
    if first.len() <= limit {
        return Ok(first);
    }
    // Maior qualidade que cabe no limite (mínimo 10). Busca por interpolação entre a última
    // qualidade que coube e a última que não coube (o tamanho cresce com a qualidade): em
    // geral 2–4 codificações em vez das ~6 de uma busca binária. Aceita logo que ficar
    // entre 95% e 100% do limite.
    let (mut lo, mut lo_size) = (9u8, 0usize); // 9: "nada coube ainda"
    let (mut hi, mut hi_size) = (settings.quality, first.len());
    let mut best: Option<Vec<u8>> = None;
    while hi - lo > 1 {
        let q = if lo < 10 {
            // Primeiro palpite: tamanho ~ proporcional à qualidade abaixo de 90.
            let guess = (settings.quality as f64 * limit as f64 / hi_size as f64 * 0.9) as i64;
            guess.clamp(10, hi as i64 - 1) as u8
        } else {
            let t = (limit - lo_size) as f64 / (hi_size - lo_size).max(1) as f64;
            ((lo as f64 + t * (hi - lo) as f64).floor() as u8).clamp(lo + 1, hi - 1)
        };
        let out = encode(q)?;
        if out.len() <= limit {
            let close = out.len() * 100 >= limit * 95;
            (lo, lo_size) = (q, out.len());
            best = Some(out);
            if close {
                break;
            }
        } else {
            if q == 10 {
                break;
            }
            (hi, hi_size) = (q, out.len());
        }
    }
    best.ok_or_else(|| {
        Error::Other(format!(
            "não coube em {kb} K nem com qualidade 10; reduza o tamanho em pixels"
        ))
    })
}

/// Máscara de nitidez só na luminância (sem franjas coloridas).
pub fn unsharp_luma(img: &mut RgbImage, radius: f32, amount: f32) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 3 || h < 3 || amount <= 0.0 {
        return;
    }
    let k = gaussian_kernel(radius);
    let r = k.len() / 2;
    // Faixas de linhas em paralelo; cada faixa lê `r` linhas a mais em cima e embaixo e
    // trabalha só com buffers pequenos (cabem no cache), sem cópias da foto inteira.
    const STRIP: usize = 32;
    let src = img.as_raw().clone();
    let luma_row = |y: usize, out: &mut [f32]| {
        let row = &src[y * w * 3..(y + 1) * w * 3];
        for (o, p) in out.iter_mut().zip(row.chunks_exact(3)) {
            *o = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
        }
    };
    // Limiar pequeno: não realça o ruído de áreas lisas.
    const THRESHOLD: f32 = 1.5;
    let data: &mut [u8] = img;
    data.par_chunks_mut(w * 3 * STRIP)
        .enumerate()
        .for_each(|(s, dst)| {
            let y0 = s * STRIP;
            let rows = dst.len() / (w * 3);
            // Linhas y0-r .. y0+rows+r (bordas repetidas), luma e desfoque horizontal.
            let total = rows + 2 * r;
            let mut luma = vec![0f32; w];
            let mut hb = vec![0f32; total * w];
            let mut center = vec![0f32; rows * w];
            for t in 0..total {
                let y = (y0 as isize + t as isize - r as isize).clamp(0, h as isize - 1) as usize;
                luma_row(y, &mut luma);
                blur_line(&luma, &mut hb[t * w..(t + 1) * w], &k);
                if t >= r && t < r + rows {
                    center[(t - r) * w..(t - r + 1) * w].copy_from_slice(&luma);
                }
            }
            let mut acc = vec![0f32; w];
            for row in 0..rows {
                acc.iter_mut().for_each(|v| *v = 0.0);
                for (j, kv) in k.iter().enumerate() {
                    for (a, b) in acc.iter_mut().zip(&hb[(row + j) * w..(row + j + 1) * w]) {
                        *a += b * kv;
                    }
                }
                let out = &mut dst[row * w * 3..(row + 1) * w * 3];
                for ((p, l), b) in out
                    .chunks_exact_mut(3)
                    .zip(&center[row * w..(row + 1) * w])
                    .zip(&acc)
                {
                    let d = l - b;
                    if d.abs() <= THRESHOLD {
                        continue;
                    }
                    let add = amount * (d - THRESHOLD * d.signum());
                    for c in p.iter_mut() {
                        *c = (*c as f32 + add + 0.5).clamp(0.0, 255.0) as u8;
                    }
                }
            }
        });
}

fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil().max(1.0) as usize;
    let mut k: Vec<f32> = (0..=2 * r)
        .map(|i| {
            let d = i as f32 - r as f32;
            (-(d * d) / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    k
}

/// Desfoque de uma linha (bordas repetem o último pixel; o miolo roda sem testes).
fn blur_line(line: &[f32], out: &mut [f32], k: &[f32]) {
    let (w, r) = (line.len(), k.len() / 2);
    let at = |x: isize| line[x.clamp(0, w as isize - 1) as usize];
    for (x, o) in out.iter_mut().enumerate() {
        *o = if x >= r && x + r < w {
            line[x - r..=x + r].iter().zip(k).map(|(a, b)| a * b).sum()
        } else {
            k.iter()
                .enumerate()
                .map(|(j, kv)| at(x as isize + j as isize - r as isize) * kv)
                .sum()
        };
    }
}

/// Grava em temporário na pasta e renomeia sem sobrescrever.
fn write_new_file(dest: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let tmp = tempfile::Builder::new()
        .prefix(".pf-export-")
        .suffix(".part")
        .tempfile_in(dest)
        .map_err(|e| Error::io(dest, e))?;
    std::io::Write::write_all(&mut tmp.as_file(), bytes).map_err(|e| Error::io(tmp.path(), e))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| Error::io(tmp.path(), e))?;
    // O temporário nasce com permissão só do dono (0600); a foto entregue precisa poder ser
    // lida por outros programas e usuários, como qualquer arquivo novo (0644).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o644))
            .map_err(|e| Error::io(tmp.path(), e))?;
    }
    let target = dest.join(name);
    tmp.persist_noclobber(&target)
        .map_err(|e| Error::Other(format!("{}: {}", target.display(), e.error)))?;
    Ok(target)
}

// ---------------------------------------------------------------- execução

/// Controles de um trabalho em andamento.
#[derive(Default)]
pub struct JobControl {
    pub cancel: AtomicBool,
    pub pause: AtomicBool,
}

/// Opções que não fazem parte do perfil.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub threads: usize,
    /// Memória disponível (bytes); limita quantas fotos são processadas ao mesmo tempo.
    pub available_memory: u64,
    pub skip_unchanged: bool,
}

/// Quantas fotos ao mesmo tempo cabem na memória (metade da memória livre). Estimativa
/// de pico por foto de 24 MP:
/// - RAW em resolução total ~0,8 GB (16 bits + ponto flutuante); em meia, ~0,25 GB;
/// - JPEG pelo caminho rápido (8 bits): ~0,3 GB em resolução total, ~0,15 GB reduzido.
pub fn parallelism(threads: usize, available_memory: u64, has_raw: bool, full_res: bool) -> usize {
    let per: u64 = match (has_raw, full_res) {
        (true, true) => 800,
        (true, false) => 250,
        (false, true) => 300,
        (false, false) => 150,
    } << 20;
    let by_mem = if available_memory == 0 {
        2
    } else {
        ((available_memory / 2) / per).max(1) as usize
    };
    threads.max(1).min(by_mem)
}

fn settings_hash(
    settings_json: &str,
    wm: &WatermarkConfig,
    wm_bytes: Option<&[u8]>,
    ident: &Identity,
) -> String {
    let mut h = blake3::Hasher::new();
    h.update(settings_json.as_bytes());
    h.update(serde_json::to_string(wm).unwrap_or_default().as_bytes());
    if let Some(b) = wm_bytes {
        h.update(blake3::hash(b).as_bytes());
    }
    h.update(serde_json::to_string(ident).unwrap_or_default().as_bytes());
    h.finalize().to_hex()[..32].to_string()
}

/// Executa um trabalho da fila até terminar, pausar ou ser cancelado.
pub fn run_export_job(
    cat: &Catalog,
    job_id: &str,
    opts: &RunOptions,
    ctl: &JobControl,
    mut on_progress: impl FnMut(&ExportProgress),
) -> Result<String> {
    let (settings_json, dest): (String, String) = cat.conn.query_row(
        "SELECT settings_json, dest_path FROM export_jobs WHERE id = ?1",
        params![job_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let settings: ExportSettings =
        serde_json::from_str(&settings_json).map_err(|e| Error::Other(e.to_string()))?;
    let dest = PathBuf::from(dest);
    let fail_job = |msg: String| -> Result<String> {
        cat.set_job_status(job_id, "failed")?;
        Err(Error::Other(msg))
    };
    if let Err(e) = settings.validate() {
        return fail_job(e.to_string());
    }
    if let Err(e) = std::fs::create_dir_all(&dest) {
        return fail_job(format!(
            "não foi possível usar a pasta {}: {e}",
            dest.display()
        ));
    }
    let ident: Identity = cat
        .get_setting(IDENTITY_KEY)?
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let wm_cfg: WatermarkConfig = cat
        .get_setting(WATERMARK_KEY)?
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let (mark, wm_bytes) = if settings.watermark {
        let Some(p) = wm_cfg.path.as_deref().filter(|p| !p.is_empty()) else {
            return fail_job("o perfil usa marca d'água, mas nenhuma imagem foi escolhida".into());
        };
        let bytes = match std::fs::read(p) {
            Ok(b) => b,
            Err(e) => return fail_job(format!("marca d'água {p}: {e}")),
        };
        match image::load_from_memory(&bytes) {
            Ok(img) => (Some(img.to_rgba8()), Some(bytes)),
            Err(e) => return fail_job(format!("marca d'água {p}: {e}")),
        }
    } else {
        (None, None)
    };
    let hash = settings_hash(&settings_json, &wm_cfg, wm_bytes.as_deref(), &ident);

    cat.set_job_status(job_id, "running")?;
    let items = cat.pending_items(job_id)?;
    let count = |status: &str| -> Result<usize> {
        Ok(cat.conn.query_row(
            "SELECT count(*) FROM export_history WHERE job_id = ?1 AND status = ?2",
            params![job_id, status],
            |r| r.get::<_, i64>(0),
        )? as usize)
    };
    let total: usize = cat.conn.query_row(
        "SELECT count(*) FROM export_history WHERE job_id = ?1",
        params![job_id],
        |r| r.get::<_, i64>(0),
    )? as usize;
    let mut prog = ExportProgress {
        job_id: job_id.into(),
        total,
        done: count("done")?,
        failed: count("failed")?,
        skipped: count("skipped")?,
        current: None,
        status: "running".into(),
        run_done: 0,
        elapsed_ms: 0,
        threads: 0,
        stages_ms: vec![0; STAGE_NAMES.len()],
    };
    let _running = RunningGuard::new();
    let mut stage_us = [0u64; 7];
    let run_start = Instant::now();
    let base_count = prog.done + prog.failed + prog.skipped;
    on_progress(&prog);

    let full_res = settings.resize.is_none();
    let has_raw = items.iter().any(|it| it.format.is_raw());
    let par = parallelism(opts.threads, opts.available_memory, has_raw, full_res);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(par)
        .thread_name(|i| format!("pf-export-{i}"))
        .build()
        .map_err(|e| Error::Other(e.to_string()))?;
    prog.threads = par;
    let mut taken = HashSet::new();
    let mark_ref = mark.as_ref().map(|m| (m, &wm_cfg));

    // Lotes de algumas fotos por thread: menos esperas pela foto mais lenta de cada lote,
    // e pausar/cancelar continua respondendo em poucos segundos.
    for chunk in items.chunks(par * 4) {
        if ctl.cancel.load(Ordering::Relaxed) {
            cat.set_job_status(job_id, "cancelled")?;
            prog.status = "cancelled".into();
            prog.current = None;
            on_progress(&prog);
            return Ok("cancelled".into());
        }
        if ctl.pause.load(Ordering::Relaxed) {
            cat.set_job_status(job_id, "paused")?;
            prog.status = "paused".into();
            prog.current = None;
            on_progress(&prog);
            return Ok("paused".into());
        }
        // Pula o que já foi exportado igual; nomeia o resto (em ordem, sem colisões).
        let mut work = Vec::new();
        for it in chunk {
            if it.missing || !it.path.is_file() {
                cat.finish_item(
                    job_id,
                    &it.photo_id,
                    "failed",
                    None,
                    None,
                    None,
                    Some("arquivo original não encontrado"),
                    it.edit_version,
                    &hash,
                )?;
                prog.failed += 1;
                continue;
            }
            if opts.skip_unchanged
                && let Some(prev) =
                    cat.previous_identical(&it.photo_id, it.edit_version, &hash, &dest)?
            {
                cat.finish_item(
                    job_id,
                    &it.photo_id,
                    "skipped",
                    Some(&prev),
                    None,
                    None,
                    None,
                    it.edit_version,
                    &hash,
                )?;
                prog.skipped += 1;
                continue;
            }
            let stem = file_stem_for(&settings.rename, it);
            work.push((it, unique_name(&dest, &stem, "jpg", &mut taken)));
        }
        prog.current = work.first().map(|(it, _)| it.file_name.clone());
        prog.run_done = prog.done + prog.failed + prog.skipped - base_count;
        prog.elapsed_ms = run_start.elapsed().as_millis() as u64;
        on_progress(&prog);
        let results: Vec<_> = pool.install(|| {
            work.par_iter()
                .map(|(it, name)| {
                    let t = Instant::now();
                    take_stages();
                    let r = render_for_export(it, &settings, mark_ref, &ident).and_then(|bytes| {
                        let n = bytes.len() as u64;
                        let tw = Instant::now();
                        let r = write_new_file(&dest, name, &bytes).map(|p| (p, n));
                        stage(6, tw);
                        r
                    });
                    (r, t.elapsed().as_millis(), take_stages())
                })
                .collect()
        });
        for ((it, _), (r, ms, st)) in work.iter().zip(results) {
            stage_us.iter_mut().zip(st).for_each(|(a, b)| *a += b);
            match r {
                Ok((path, bytes)) => {
                    cat.finish_item(
                        job_id,
                        &it.photo_id,
                        "done",
                        Some(&path.to_string_lossy()),
                        Some(bytes),
                        Some(ms),
                        None,
                        it.edit_version,
                        &hash,
                    )?;
                    prog.done += 1;
                }
                Err(e) => {
                    cat.finish_item(
                        job_id,
                        &it.photo_id,
                        "failed",
                        None,
                        None,
                        Some(ms),
                        Some(&e.to_string()),
                        it.edit_version,
                        &hash,
                    )?;
                    prog.failed += 1;
                }
            }
        }
        prog.run_done = prog.done + prog.failed + prog.skipped - base_count;
        prog.elapsed_ms = run_start.elapsed().as_millis() as u64;
        prog.stages_ms = stage_us.iter().map(|u| u / 1000).collect();
        on_progress(&prog);
    }
    let status = if prog.failed > 0 {
        "failed"
    } else {
        "completed"
    };
    cat.set_job_status(job_id, status)?;
    prog.status = status.into();
    prog.current = None;
    prog.run_done = prog.done + prog.failed + prog.skipped - base_count;
    prog.elapsed_ms = run_start.elapsed().as_millis() as u64;
    on_progress(&prog);
    Ok(status.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> ExportItem {
        ExportItem {
            photo_id: "x".into(),
            position: 7,
            path: PathBuf::from("/nao/existe/IMG_0001.CR3"),
            format: Format::Cr3,
            file_name: "IMG_0001.CR3".into(),
            missing: false,
            capture_time: Some("2026-11-15T08:31:02".into()),
            camera_make: Some("Canon".into()),
            camera_model: Some("Canon EOS 250D".into()),
            lens: None,
            iso: Some(3200),
            exposure_time: Some("1/1000".into()),
            f_number: Some(2.8),
            focal_length: Some(50.0),
            rating: 4,
            event: Some("Final: Sub/15".into()),
            edit_version: None,
            params: DevelopParams::default(),
            width: Some(6000),
            height: Some(4000),
        }
    }

    #[test]
    fn names_from_pattern_are_safe() {
        let it = item();
        assert_eq!(file_stem_for("{original}", &it), "IMG_0001");
        assert_eq!(file_stem_for("{event}_{seq}", &it), "Final- Sub-15_0007");
        assert_eq!(file_stem_for("{date}-{time}", &it), "2026-11-15-083102");
        assert_eq!(file_stem_for("..", &it), "IMG_0001-0007");
        assert_eq!(file_stem_for("con", &it), "IMG_0001-0007");
    }

    #[test]
    fn unique_names_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), b"x").unwrap();
        let mut taken = HashSet::new();
        assert_eq!(unique_name(dir.path(), "a", "jpg", &mut taken), "a (2).jpg");
        assert_eq!(unique_name(dir.path(), "a", "jpg", &mut taken), "a (3).jpg");
        assert_eq!(unique_name(dir.path(), "b", "jpg", &mut taken), "b.jpg");
        assert!(
            write_new_file(dir.path(), "a.jpg", b"y").is_err(),
            "não sobrescreve"
        );
        assert_eq!(std::fs::read(dir.path().join("a.jpg")).unwrap(), b"x");
    }

    #[test]
    fn target_sizes() {
        let mut s = ExportSettings {
            resize: Some(Resize {
                mode: "long_edge".into(),
                pixels: 2048,
            }),
            ..Default::default()
        };
        assert_eq!(s.target_size(6000, 4000), (2048, 1365));
        assert_eq!(s.target_size(4000, 6000), (1365, 2048));
        assert_eq!(s.target_size(1000, 800), (1000, 800), "sem ampliar");
        s.allow_upscale = true;
        assert_eq!(s.target_size(1000, 800), (2048, 1638));
        s.resize = Some(Resize {
            mode: "short_edge".into(),
            pixels: 1080,
        });
        assert_eq!(s.target_size(6000, 4000), (1620, 1080));
        s.resize = Some(Resize {
            mode: "width".into(),
            pixels: 1350,
        });
        assert_eq!(s.target_size(4000, 6000), (1350, 2025));
    }

    #[test]
    fn output_sharpening_raises_edge_contrast_only() {
        let mut img = RgbImage::from_fn(40, 40, |x, _| {
            if x < 20 {
                image::Rgb([80, 80, 80])
            } else {
                image::Rgb([160, 160, 160])
            }
        });
        unsharp_luma(&mut img, 1.0, 1.0);
        assert!(
            img.get_pixel(19, 20)[0] < 80,
            "lado escuro da borda escurece"
        );
        assert!(
            img.get_pixel(20, 20)[0] > 160,
            "lado claro da borda clareia"
        );
        assert_eq!(img.get_pixel(5, 20)[0], 80, "área lisa não muda");
        assert_eq!(img.get_pixel(35, 20)[0], 160);
    }

    #[test]
    fn watermark_blends_in_corner() {
        let mut img = RgbImage::from_pixel(200, 100, image::Rgb([0, 0, 0]));
        let mark = RgbaImage::from_pixel(10, 10, image::Rgba([255, 255, 255, 255]));
        let cfg = WatermarkConfig {
            scale_pct: 10.0,
            opacity: 0.5,
            margin_pct: 0.0,
            ..Default::default()
        };
        apply_watermark(&mut img, &mark, &cfg);
        assert_eq!(img.get_pixel(199, 99).0[0], 128);
        assert_eq!(img.get_pixel(0, 0).0[0], 0);
    }

    #[test]
    fn metadata_segments_are_readable() {
        let it = item();
        let ident = Identity {
            author: "Fotógrafo <Teste>".into(),
            copyright: "© 2026".into(),
        };
        let img = RgbImage::from_pixel(32, 16, image::Rgb([90, 120, 150]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&img)
            .unwrap();
        let mut exif_seg = b"Exif\0\0".to_vec();
        exif_seg.extend_from_slice(&exif_block(&it, &ident, 32, 16).unwrap());
        let mut xmp = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        xmp.extend_from_slice(xmp_packet(&it, &ident, &MetadataOptions::default()).as_bytes());
        let out = insert_app1(jpeg, &[exif_seg, xmp]);
        let ex = exif::Reader::new()
            .read_from_container(&mut std::io::Cursor::new(&out))
            .unwrap();
        let get = |t| {
            ex.get_field(t, exif::In::PRIMARY)
                .map(|f| f.display_value().to_string())
        };
        assert_eq!(get(exif::Tag::Model).as_deref(), Some("\"Canon EOS 250D\""));
        assert_eq!(
            get(exif::Tag::PhotographicSensitivity).as_deref(),
            Some("3200")
        );
        assert_eq!(get(exif::Tag::ExposureTime).as_deref(), Some("1/1000"));
        assert_eq!(
            get(exif::Tag::Orientation).as_deref(),
            Some("row 0 at top and column 0 at left")
        );
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("xmp:Rating=\"4\""));
        assert!(s.contains("Fotógrafo &lt;Teste&gt;"));
        assert!(image::load_from_memory(&out).is_ok());
    }
}
