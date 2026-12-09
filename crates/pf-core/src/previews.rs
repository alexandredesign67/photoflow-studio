//! Cache de prévias: miniatura (grade) e prévia padrão (visualização ampliada).
//!
//! - RAW: usa o JPEG que a câmera embutiu no arquivo (LibRaw), sem revelar o sensor.
//!   Rápido e fiel ao que a câmera mostrou; a revelação própria vem na Fase 4.
//! - JPEG/PNG/TIFF: decodifica e reduz.
//! - Orientação aplicada na gravação: a interface só exibe.
//! - Dados derivados: ficam em "<catálogo> Previews/" ao lado do catálogo e podem ser
//!   apagados a qualquer momento (são refeitos). Os originais só são lidos.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};
use rayon::prelude::*;
use serde::Serialize;

use crate::catalog::{Catalog, PreviewJob, PreviewResult};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::raw::RawFile;

/// Lado maior da miniatura (grade).
pub const THUMB_SIDE: u32 = 360;
/// Lado maior da prévia padrão (lupa / tela cheia em monitores comuns).
pub const STANDARD_SIDE: u32 = 2048;
const JPEG_QUALITY: u8 = 85;
const BATCH: usize = 48;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewProgress {
    pub total: usize,
    pub done: usize,
    pub errors: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewReport {
    pub generated: usize,
    pub errors: Vec<(String, String)>,
    pub duration_ms: u128,
    pub cancelled: bool,
}

/// "Catalogo.pfcat" -> "Catalogo Previews/" na mesma pasta.
pub fn previews_dir(catalog_path: &Path) -> PathBuf {
    let stem = catalog_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Catalogo".into());
    catalog_path.with_file_name(format!("{stem} Previews"))
}

/// Caminhos relativos à pasta de prévias (guardados no catálogo).
pub fn relative_paths(photo_id: &str) -> (String, String) {
    let shard = photo_id
        .get(photo_id.len().saturating_sub(2)..)
        .unwrap_or("00");
    (
        format!("{shard}/{photo_id}-s.jpg"),
        format!("{shard}/{photo_id}-t.jpg"),
    )
}

/// Gera prévias que faltam (ou cujo original mudou), das fotos mais recentes para as antigas.
pub fn build_previews(
    catalog: &Catalog,
    threads: usize,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(&PreviewProgress),
) -> Result<PreviewReport> {
    let started = Instant::now();
    let dir = previews_dir(catalog.path());
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("pf-preview-{i}"))
        .build()
        .map_err(|e| Error::Other(e.to_string()))?;

    let jobs = catalog.photos_needing_previews()?;
    let total = jobs.len();
    let mut progress = PreviewProgress {
        total,
        done: 0,
        errors: 0,
    };
    let mut report = PreviewReport {
        generated: 0,
        errors: Vec::new(),
        duration_ms: 0,
        cancelled: false,
    };
    on_progress(&progress);

    for chunk in jobs.chunks(BATCH) {
        // A exportação tem prioridade: as prévias esperam ela terminar.
        crate::export::yield_to_export(&cancel);
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let results: Vec<std::result::Result<PreviewResult, (String, String)>> =
            pool.install(|| {
                chunk
                    .par_iter()
                    .map(|job| {
                        if cancel.load(Ordering::Relaxed) {
                            return Err((job.abs_path.clone(), "cancelado".into()));
                        }
                        generate(job, &dir).map_err(|e| (job.abs_path.clone(), e.to_string()))
                    })
                    .collect()
            });
        let mut ok = Vec::with_capacity(results.len());
        for r in results {
            match r {
                Ok(v) => ok.push(v),
                Err((p, m)) if m != "cancelado" => {
                    progress.errors += 1;
                    if report.errors.len() < 200 {
                        report.errors.push((p, m));
                    }
                }
                Err(_) => {}
            }
        }
        report.generated += ok.len();
        catalog.save_previews(&ok)?;
        progress.done += chunk.len();
        on_progress(&progress);
    }
    report.duration_ms = started.elapsed().as_millis();
    Ok(report)
}

/// Gera as duas prévias de uma foto.
pub fn generate(job: &PreviewJob, dir: &Path) -> Result<PreviewResult> {
    let src = Path::new(&job.abs_path);
    let format = Format::from_db(&job.format)
        .ok_or_else(|| Error::Other(format!("formato desconhecido: {}", job.format)))?;
    let fast = if format == Format::Cr3 {
        crate::metadata::cr3_preview_jpeg(src)
    } else {
        None
    };
    // JPEG da câmera que já serve como prévia padrão (tamanho ok, sem rotação): gravado
    // byte a byte, sem recompressão.
    let mut reuse: Option<Vec<u8>> = None;
    let (img, raw_dims) = match fast {
        Some(jpeg) => {
            let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                .map_err(|e| Error::Other(format!("prévia do CR3: {e}")))?;
            if matches!(job.orientation, None | Some(1))
                && img.width().max(img.height()) <= STANDARD_SIDE
            {
                reuse = Some(jpeg);
            }
            (orient_exif(img, job.orientation), None)
        }
        None if format.is_raw() => load_raw(src)?,
        // JPEG: decodificado já reduzido (DCT em M/8) para perto de 2048 px.
        None if format == Format::Jpeg => match crate::jpeg::decode_file(src, Some(STANDARD_SIDE))?
        {
            Some(d) => (DynamicImage::ImageRgb8(d.image), None),
            None => (load_raster(src)?, None),
        },
        None => (load_raster(src)?, None),
    };

    let standard = fit(&img, STANDARD_SIDE, FilterType::CatmullRom);
    let thumb = fit(&standard, THUMB_SIDE, FilterType::Triangle);
    let (std_rel, thumb_rel) = relative_paths(&job.id);
    match &reuse {
        Some(bytes) => write_atomic(&dir.join(&std_rel), |mut f| {
            std::io::Write::write_all(&mut f, bytes).map_err(|e| Error::Other(e.to_string()))
        })?,
        None => write_jpeg(&standard, &dir.join(&std_rel))?,
    }
    write_jpeg(&thumb, &dir.join(&thumb_rel))?;
    Ok(PreviewResult {
        photo_id: job.id.clone(),
        content_hash: job.content_hash.clone(),
        standard: (std_rel, standard.width(), standard.height()),
        thumb: (thumb_rel, thumb.width(), thumb.height()),
        raw_dims,
    })
}

fn load_raw(src: &Path) -> Result<(DynamicImage, Option<(u32, u32)>)> {
    let mut raw = RawFile::open(src)?;
    let info = raw.info();
    // A maior prévia embutida que não passe muito do tamanho padrão evita decodificar o
    // JPEG de 24 MP quando a câmera já gravou um de ~1600 px.
    let jpeg = raw
        .embedded_jpeg(Some(STANDARD_SIDE * 2))?
        .ok_or_else(|| Error::Other("o RAW não tem JPEG embutido".into()))?;
    let img = image::load_from_memory_with_format(&jpeg.data, image::ImageFormat::Jpeg)
        .map_err(|e| Error::Other(format!("JPEG embutido: {e}")))?;
    let img = match info.flip {
        3 => img.rotate180(),
        5 => img.rotate270(),
        6 => img.rotate90(),
        _ => img,
    };
    Ok((img, Some((info.width, info.height))))
}

/// Orientação EXIF (1–8) aplicada à imagem.
fn orient_exif(mut img: DynamicImage, orientation: Option<i64>) -> DynamicImage {
    if let Some(o) = orientation
        .and_then(|o| u8::try_from(o).ok())
        .and_then(image::metadata::Orientation::from_exif)
    {
        img.apply_orientation(o);
    }
    img
}

/// Abre JPEG/PNG/TIFF com a orientação EXIF aplicada, na profundidade original.
pub(crate) fn open_raster(src: &Path) -> Result<DynamicImage> {
    let reader = ImageReader::open(src)
        .map_err(|e| Error::io(src, e))?
        .with_guessed_format()
        .map_err(|e| Error::io(src, e))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| Error::Other(e.to_string()))?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| Error::Other(e.to_string()))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

fn load_raster(src: &Path) -> Result<DynamicImage> {
    // 16 bits / alfa: a prévia é sempre RGB 8 bits.
    Ok(DynamicImage::ImageRgb8(open_raster(src)?.to_rgb8()))
}

/// Caminho relativo, largura e altura de uma prévia gravada.
pub type PreviewFile = (String, u32, u32);

/// Grava as prévias (padrão + miniatura) a partir de uma revelação do PhotoFlow.
/// Cada versão de edição tem nome próprio, para a interface não exibir a imagem antiga
/// guardada em cache; a anterior é apagada por quem chama, depois de registrar a nova.
pub fn write_edited(
    dir: &Path,
    photo_id: &str,
    version: i64,
    img: &image::RgbImage,
) -> Result<(PreviewFile, PreviewFile)> {
    let (std_rel, thumb_rel) = relative_paths(photo_id);
    let std_rel = std_rel.replace("-s.jpg", &format!("-s-v{version}.jpg"));
    let thumb_rel = thumb_rel.replace("-t.jpg", &format!("-t-v{version}.jpg"));
    let fit8 = |src: &image::RgbImage, side: u32| -> Result<image::RgbImage> {
        let (w, h) = src.dimensions();
        if w.max(h) <= side {
            return Ok(src.clone());
        }
        let s = side as f32 / w.max(h) as f32;
        crate::jpeg::resize_rgb8(
            src,
            ((w as f32 * s).round() as u32).max(1),
            ((h as f32 * s).round() as u32).max(1),
            false,
        )
    };
    let standard = DynamicImage::ImageRgb8(fit8(img, STANDARD_SIDE)?);
    let thumb = DynamicImage::ImageRgb8(fit8(standard.as_rgb8().expect("rgb8"), THUMB_SIDE)?);
    write_jpeg(&standard, &dir.join(&std_rel))?;
    write_jpeg(&thumb, &dir.join(&thumb_rel))?;
    Ok((
        (std_rel, standard.width(), standard.height()),
        (thumb_rel, thumb.width(), thumb.height()),
    ))
}

fn fit(img: &DynamicImage, side: u32, filter: FilterType) -> DynamicImage {
    if img.width().max(img.height()) <= side {
        return img.clone();
    }
    img.resize(side, side, filter)
}

fn write_jpeg(img: &DynamicImage, dest: &Path) -> Result<()> {
    let bytes = match img {
        DynamicImage::ImageRgb8(rgb) => crate::jpeg::encode(rgb, JPEG_QUALITY, 72)?,
        other => crate::jpeg::encode(&other.to_rgb8(), JPEG_QUALITY, 72)?,
    };
    write_atomic(dest, |mut f| {
        std::io::Write::write_all(&mut f, &bytes).map_err(|e| Error::Other(e.to_string()))
    })
}

fn write_atomic(dest: &Path, write: impl FnOnce(&std::fs::File) -> Result<()>) -> Result<()> {
    let parent = dest.parent().expect("caminho com pasta");
    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    let tmp = tempfile::Builder::new()
        .prefix(".pf-preview-")
        .suffix(".part")
        .tempfile_in(parent)
        .map_err(|e| Error::io(parent, e))?;
    write(tmp.as_file())?;
    // Prévia é dado derivado: substituir a antiga é o comportamento correto.
    tmp.persist(dest).map_err(|e| Error::io(dest, e.error))?;
    Ok(())
}
