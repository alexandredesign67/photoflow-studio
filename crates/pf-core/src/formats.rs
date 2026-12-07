//! Identificação de formatos pelo conteúdo (assinatura) e pela extensão.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Png,
    Tiff,
    /// Canon CR3 (ISO BMFF, brand "crx ").
    Cr3,
    /// Canon CR2 (TIFF com marcador "CR").
    Cr2,
    /// Outros RAW baseados em TIFF (NEF, ARW, DNG, ORF, RW2, PEF…), identificados pela extensão.
    RawTiff,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Jpeg => "jpeg",
            Format::Png => "png",
            Format::Tiff => "tiff",
            Format::Cr3 => "cr3",
            Format::Cr2 => "cr2",
            Format::RawTiff => "raw",
        }
    }

    pub fn from_db(s: &str) -> Option<Format> {
        Some(match s {
            "jpeg" => Format::Jpeg,
            "png" => Format::Png,
            "tiff" => Format::Tiff,
            "cr3" => Format::Cr3,
            "cr2" => Format::Cr2,
            "raw" => Format::RawTiff,
            _ => return None,
        })
    }

    pub fn is_raw(self) -> bool {
        matches!(self, Format::Cr3 | Format::Cr2 | Format::RawTiff)
    }
}

const RAW_TIFF_EXT: &[&str] = &[
    "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "rw2", "pef", "raf", "srw", "3fr", "iiq",
    "erf",
];

/// Extensões que o importador considera. O conteúdo é confirmado por `sniff`.
pub fn is_candidate_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "jpe" | "png" | "tif" | "tiff" | "cr3" | "cr2"
    ) || RAW_TIFF_EXT.contains(&ext.as_str())
}

/// Lê o cabeçalho do arquivo e devolve o formato real, ou `None` se não for suportado.
pub fn sniff(path: &Path) -> std::io::Result<Option<Format>> {
    let mut f = std::fs::File::open(path)?;
    let mut head = [0u8; 16];
    let n = read_up_to(&mut f, &mut head)?;
    let head = &head[..n];
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    Ok(classify(head, &ext))
}

fn read_up_to(f: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = f.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

pub fn classify(head: &[u8], ext: &str) -> Option<Format> {
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(Format::Jpeg);
    }
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(Format::Png);
    }
    // ISO BMFF: [size:4]["ftyp"][brand:4]
    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return Some(Format::Cr3);
    }
    let tiff_le = head.starts_with(b"II*\0");
    let tiff_be = head.starts_with(b"MM\0*");
    if tiff_le || tiff_be {
        if head.len() >= 10 && &head[8..10] == b"CR" {
            return Some(Format::Cr2);
        }
        if RAW_TIFF_EXT.contains(&ext) {
            return Some(Format::RawTiff);
        }
        if ext == "tif" || ext == "tiff" {
            return Some(Format::Tiff);
        }
        // TIFF com extensão desconhecida: tratar como TIFF somente se a extensão não for RAW.
        return Some(Format::Tiff);
    }
    // Panasonic RW2 usa "IIU\0"; Olympus ORF usa "IIRO"/"IIRS".
    if (head.starts_with(b"IIU\0") || head.starts_with(b"IIRO") || head.starts_with(b"IIRS"))
        && RAW_TIFF_EXT.contains(&ext)
    {
        return Some(Format::RawTiff);
    }
    // Fujifilm RAF
    if head.starts_with(b"FUJIFILMCCD-RAW") {
        return Some(Format::RawTiff);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content_not_extension() {
        assert_eq!(
            classify(&[0xFF, 0xD8, 0xFF, 0xE0], "png"),
            Some(Format::Jpeg)
        );
        assert_eq!(classify(b"<html>", "jpg"), None);
        let mut cr3 = vec![0, 0, 0, 0x18];
        cr3.extend_from_slice(b"ftypcrx ");
        assert_eq!(classify(&cr3, "cr3"), Some(Format::Cr3));
        assert_eq!(
            classify(b"II*\0\x10\0\0\0CR\x02\0", "cr2"),
            Some(Format::Cr2)
        );
        assert_eq!(classify(b"II*\0\x08\0\0\0", "nef"), Some(Format::RawTiff));
        assert_eq!(classify(b"MM\0*\0\0\0\x08", "tif"), Some(Format::Tiff));
    }
}
