//! Leitura de metadados básicos sem decodificar a imagem.
//!
//! - JPEG, TIFF e RAW baseados em TIFF (CR2, NEF, ARW, DNG…): EXIF via `kamadak-exif`.
//! - Dimensões de JPEG/PNG/TIFF: cabeçalho via `imagesize`.
//! - CR3: o EXIF fica em caixas ISO-BMFF próprias da Canon (CMT1/CMT2). Será lido
//!   pelo LibRaw na Fase 2; por enquanto o importador registra o arquivo, o hash
//!   e a data de modificação, sem inventar valores.

use crate::formats::Format;
use exif::{In, Tag, Value};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize)]
pub struct BasicMetadata {
    pub capture_time: Option<String>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<i64>,
    pub exposure_time: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub orientation: Option<i64>,
    /// Outros campos EXIF úteis (direitos autorais, artista, serial…).
    pub extra: Vec<(String, String)>,
}

pub fn read_basic(path: &Path, format: Format) -> BasicMetadata {
    let mut m = BasicMetadata::default();
    if matches!(
        format,
        Format::Jpeg | Format::Tiff | Format::Cr2 | Format::RawTiff
    )
        && let Ok(file) = std::fs::File::open(path) {
            let mut reader = std::io::BufReader::new(file);
            if let Ok(ex) = exif::Reader::new().read_from_container(&mut reader) {
                fill_from_exif(&ex, &mut m);
            }
        }
    if matches!(format, Format::Jpeg | Format::Png | Format::Tiff)
        && (m.width.is_none() || m.height.is_none())
        && let Ok(size) = imagesize::size(path) {
            m.width = Some(size.width as i64);
            m.height = Some(size.height as i64);
        }
    m
}

fn ascii(ex: &exif::Exif, tag: Tag) -> Option<String> {
    let f = ex.get_field(tag, In::PRIMARY)?;
    match &f.value {
        Value::Ascii(parts) => {
            let s = parts
                .iter()
                .map(|p| {
                    String::from_utf8_lossy(p)
                        .trim_matches(char::from(0))
                        .trim()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join(" ");
            let s = s.trim().to_string();
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    }
}

fn uint(ex: &exif::Exif, tag: Tag) -> Option<i64> {
    ex.get_field(tag, In::PRIMARY)?
        .value
        .get_uint(0)
        .map(i64::from)
}

fn rational(ex: &exif::Exif, tag: Tag) -> Option<exif::Rational> {
    match &ex.get_field(tag, In::PRIMARY)?.value {
        Value::Rational(v) => v.first().copied(),
        _ => None,
    }
}

fn fill_from_exif(ex: &exif::Exif, m: &mut BasicMetadata) {
    // "2026:11:15 08:31:02" -> "2026-11-15T08:31:02" (hora local da câmera; EXIF não traz fuso sem OffsetTime)
    m.capture_time = ascii(ex, Tag::DateTimeOriginal)
        .or_else(|| ascii(ex, Tag::DateTime))
        .and_then(|s| {
            let s = s.trim();
            if s.len() >= 19 && s.as_bytes()[4] == b':' {
                Some(format!(
                    "{}-{}-{}T{}",
                    &s[0..4],
                    &s[5..7],
                    &s[8..10],
                    &s[11..19]
                ))
            } else {
                None
            }
        });
    if let (Some(t), Some(off)) = (&m.capture_time, ascii(ex, Tag::OffsetTimeOriginal)) {
        m.capture_time = Some(format!("{t}{off}"));
    }
    m.camera_make = ascii(ex, Tag::Make);
    m.camera_model = ascii(ex, Tag::Model);
    m.lens = ascii(ex, Tag::LensModel);
    m.iso = uint(ex, Tag::PhotographicSensitivity);
    m.exposure_time = rational(ex, Tag::ExposureTime).map(|r| {
        if r.num == 0 || r.denom == 0 {
            "0".into()
        } else if r.num < r.denom {
            format!("1/{}", (r.denom as f64 / r.num as f64).round() as i64)
        } else {
            format!("{}", r.num as f64 / r.denom as f64)
        }
    });
    m.f_number = rational(ex, Tag::FNumber)
        .filter(|r| r.denom != 0)
        .map(|r| r.to_f64());
    m.focal_length = rational(ex, Tag::FocalLength)
        .filter(|r| r.denom != 0)
        .map(|r| r.to_f64());
    m.width = uint(ex, Tag::PixelXDimension);
    m.height = uint(ex, Tag::PixelYDimension);
    m.orientation = uint(ex, Tag::Orientation);
    for (tag, key) in [
        (Tag::Artist, "Artist"),
        (Tag::Copyright, "Copyright"),
        (Tag::BodySerialNumber, "BodySerialNumber"),
        (Tag::Software, "Software"),
    ] {
        if let Some(v) = ascii(ex, tag) {
            m.extra.push((key.to_string(), v));
        }
    }
}
