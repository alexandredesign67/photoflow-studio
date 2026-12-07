//! Leitura de metadados básicos sem decodificar a imagem.
//!
//! - JPEG, TIFF e RAW baseados em TIFF (CR2, NEF, ARW, DNG…): EXIF via `kamadak-exif`.
//! - Dimensões de JPEG/PNG/TIFF: cabeçalho via `imagesize`.
//! - CR3: o EXIF fica em caixas ISO-BMFF próprias da Canon dentro do `moov`:
//!   CMT1 (IFD0: fabricante, modelo, orientação) e CMT2 (IFD Exif: data, ISO, exposição,
//!   abertura, lente). Cada caixa é uma estrutura TIFF completa, lida aqui sem decodificar
//!   a imagem. As dimensões reais do sensor vêm do LibRaw ao gerar as prévias.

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
    ) && let Ok(file) = std::fs::File::open(path)
    {
        let mut reader = std::io::BufReader::new(file);
        if let Ok(ex) = exif::Reader::new().read_from_container(&mut reader) {
            fill_from_exif(&ex, &mut m);
        }
    }
    if format == Format::Cr3 {
        read_cr3(path, &mut m);
    }
    if matches!(format, Format::Jpeg | Format::Png | Format::Tiff)
        && (m.width.is_none() || m.height.is_none())
        && let Ok(size) = imagesize::size(path)
    {
        m.width = Some(size.width as i64);
        m.height = Some(size.height as i64);
    }
    m
}

/// Busca pelo contexto certo; se não achar, pelo número da tag no IFD principal
/// (nas caixas CMT2 do CR3 as tags Exif ficam direto no IFD0).
fn find(ex: &exif::Exif, tag: Tag) -> Option<&exif::Field> {
    ex.get_field(tag, In::PRIMARY).or_else(|| {
        ex.fields()
            .find(|f| f.ifd_num == In::PRIMARY && f.tag.number() == tag.number())
    })
}

fn ascii(ex: &exif::Exif, tag: Tag) -> Option<String> {
    let f = find(ex, tag)?;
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
    find(ex, tag)?.value.get_uint(0).map(i64::from)
}

fn rational(ex: &exif::Exif, tag: Tag) -> Option<exif::Rational> {
    match &find(ex, tag)?.value {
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
    m.width = uint(ex, Tag::PixelXDimension).or_else(|| uint(ex, Tag::ImageWidth));
    m.height = uint(ex, Tag::PixelYDimension).or_else(|| uint(ex, Tag::ImageLength));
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

/// Caixas CMT1/CMT2 do CR3: ficam no início do arquivo (dentro de `moov`), então basta ler
/// o primeiro 1 MiB. Formato de caixa ISO-BMFF: tamanho (u32 big-endian) + tipo (4 bytes).
fn read_cr3(path: &Path, m: &mut BasicMetadata) {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut head = Vec::with_capacity(1 << 20);
    if file.take(1 << 20).read_to_end(&mut head).is_err() {
        return;
    }
    let mut parsed: Vec<BasicMetadata> = Vec::new();
    for kind in [b"CMT2", b"CMT1"] {
        if let Some(tiff) = find_box(&head, kind)
            && let Ok(ex) = exif::Reader::new().read_raw(tiff.to_vec())
        {
            let mut part = BasicMetadata::default();
            fill_from_exif(&ex, &mut part);
            parsed.push(part);
        }
    }
    // CMT2 (Exif) tem prioridade; CMT1 completa fabricante, modelo e orientação.
    for p in parsed {
        m.capture_time = m.capture_time.take().or(p.capture_time);
        m.camera_make = m.camera_make.take().or(p.camera_make);
        m.camera_model = m.camera_model.take().or(p.camera_model);
        m.lens = m.lens.take().or(p.lens);
        m.iso = m.iso.or(p.iso);
        m.exposure_time = m.exposure_time.take().or(p.exposure_time);
        m.f_number = m.f_number.or(p.f_number);
        m.focal_length = m.focal_length.or(p.focal_length);
        m.orientation = m.orientation.or(p.orientation);
        m.width = m.width.or(p.width);
        m.height = m.height.or(p.height);
        for e in p.extra {
            if !m.extra.iter().any(|(k, _)| *k == e.0) {
                m.extra.push(e);
            }
        }
    }
}

/// JPEG de prévia (PRVW, ~1620 px) gravado pela câmera no início do CR3. Lê só o começo
/// do arquivo: muito mais rápido que carregar os ~27 MB do RAW para tirar a prévia.
pub fn cr3_preview_jpeg(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut head = Vec::with_capacity(2 << 20);
    file.take(2 << 20).read_to_end(&mut head).ok()?;
    let mut i = 4;
    while i + 20 <= head.len() {
        if &head[i..i + 4] == b"PRVW" {
            let p = i + 4;
            let len = u32::from_be_bytes(head[p + 12..p + 16].try_into().ok()?) as usize;
            let start = p + 16;
            let jpeg = head.get(start..start.checked_add(len)?)?;
            if jpeg.starts_with(&[0xFF, 0xD8]) {
                return Some(jpeg.to_vec());
            }
        }
        i += 1;
    }
    None
}

fn find_box<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    let mut i = 4;
    while i + 4 <= data.len() {
        if &data[i..i + 4] == kind {
            let size = u32::from_be_bytes(data[i - 4..i].try_into().ok()?) as usize;
            let start = i + 4;
            let end = (i - 4).checked_add(size)?;
            if size >= 8
                && end <= data.len()
                && data
                    .get(start..start + 2)
                    .is_some_and(|b| b == b"II" || b == b"MM")
            {
                return Some(&data[start..end]);
            }
        }
        i += 1;
    }
    None
}
