//! JPEG rápido com libjpeg-turbo (SIMD).
//!
//! - **Decodificação reduzida**: o JPEG permite decodificar direto em M/8 do tamanho
//!   (1/8 … 1), sem montar a foto inteira. Para uma saída de 2048 px a partir de 6000 px,
//!   decodificamos em 3/8 (2250 px) e só então redimensionamos. Para 3450 px, em 5/8.
//! - **Codificação** com libjpeg-turbo (várias vezes mais rápida que a do crate `image`).
//!
//! Se o libjpeg-turbo recusar o arquivo (JPEG CMYK, por exemplo), quem chama volta para o
//! decodificador do crate `image`.
use std::path::Path;

use fast_image_resize as fr;
use image::RgbImage;

use crate::error::{Error, Result};

/// JPEG decodificado (já na orientação EXIF correta).
pub struct Decoded {
    pub image: RgbImage,
    /// Lado maior do original em resolução total (depois da orientação, é o mesmo valor).
    pub full_long: u32,
}

/// Lê a orientação EXIF (1 a 8) de um JPEG em memória. Barato: só os cabeçalhos.
pub fn exif_orientation(bytes: &[u8]) -> u32 {
    let mut cur = std::io::Cursor::new(bytes);
    exif::Reader::new()
        .read_from_container(&mut cur)
        .ok()
        .and_then(|e| {
            e.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
        })
        .filter(|o| (1..=8).contains(o))
        .unwrap_or(1)
}

fn orient(img: RgbImage, o: u32) -> RgbImage {
    use image::imageops::*;
    match o {
        2 => flip_horizontal(&img),
        3 => rotate180(&img),
        4 => flip_vertical(&img),
        5 => flip_horizontal(&rotate90(&img)),
        6 => rotate90(&img),
        7 => flip_horizontal(&rotate270(&img)),
        8 => rotate270(&img),
        _ => img,
    }
}

/// Menor fator M/8 cujo lado maior ainda tem pelo menos `need_long` pixels.
fn pick_scale(full_long: u32, need_long: Option<u32>) -> turbojpeg::ScalingFactor {
    let Some(need) = need_long else {
        return turbojpeg::ScalingFactor::ONE;
    };
    // 7/8 fica de fora: só 1/8, 1/4, 1/2 e 1 têm transformada com SIMD, e a 7/8 reduz tão
    // pouco que decodificar inteira é mais rápido (foto M de 10 MP: ~78 ms contra ~100 ms).
    // 3/8, 5/8 e 6/8 ainda compensam pela redução de pixels (24 MP em 5/8: ~97 contra ~125 ms).
    for m in [1usize, 2, 3, 4, 5, 6, 8] {
        // libjpeg arredonda para cima: ceil(lado * m / 8).
        if (full_long as usize * m).div_ceil(8) >= need as usize {
            return turbojpeg::ScalingFactor::new(m, 8);
        }
    }
    turbojpeg::ScalingFactor::ONE
}

/// Decodifica um JPEG já em memória, reduzido o quanto der sem ficar menor que
/// `need_long` no lado maior (`None` = resolução total). `None` no resultado: o
/// libjpeg-turbo não aceitou o arquivo.
pub fn decode_bytes(bytes: &[u8], need_long: Option<u32>) -> Option<Decoded> {
    let mut d = turbojpeg::Decompressor::new().ok()?;
    let hdr = d.read_header(bytes).ok()?;
    if hdr.is_lossless {
        return None;
    }
    let full_long = hdr.width.max(hdr.height) as u32;
    let mut factor = pick_scale(full_long, need_long);
    if d.set_scaling_factor(factor).is_err() {
        factor = turbojpeg::ScalingFactor::ONE;
        d.set_scaling_factor(factor).ok()?;
    }
    let s = hdr.scaled(factor);
    let mut pixels = vec![0u8; s.width * s.height * 3];
    d.decompress(
        bytes,
        turbojpeg::Image {
            pixels: pixels.as_mut_slice(),
            width: s.width,
            pitch: s.width * 3,
            height: s.height,
            format: turbojpeg::PixelFormat::RGB,
        },
    )
    .ok()?;
    let img = RgbImage::from_raw(s.width as u32, s.height as u32, pixels)?;
    Some(Decoded {
        image: orient(img, exif_orientation(bytes)),
        full_long,
    })
}

/// Como [`decode_bytes`], lendo o arquivo.
pub fn decode_file(path: &Path, need_long: Option<u32>) -> Result<Option<Decoded>> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    Ok(decode_bytes(&bytes, need_long))
}

/// Codifica em JPEG. Qualidade ≥ 90 usa cor sem subamostragem (4:4:4), como o Lightroom
/// faz nas qualidades altas; abaixo disso, 4:2:0. `dpi` vai no cabeçalho JFIF.
pub fn encode(img: &RgbImage, quality: u8, dpi: u16) -> Result<Vec<u8>> {
    let mut c = turbojpeg::Compressor::new().map_err(|e| Error::Other(e.to_string()))?;
    c.set_quality(quality.clamp(1, 100) as i32)
        .map_err(|e| Error::Other(e.to_string()))?;
    c.set_subsamp(if quality >= 90 {
        turbojpeg::Subsamp::None
    } else {
        turbojpeg::Subsamp::Sub2x2
    })
    .map_err(|e| Error::Other(e.to_string()))?;
    let mut out = c
        .compress_to_vec(turbojpeg::Image {
            pixels: img.as_raw().as_slice(),
            width: img.width() as usize,
            pitch: img.width() as usize * 3,
            height: img.height() as usize,
            format: turbojpeg::PixelFormat::RGB,
        })
        .map_err(|e| Error::Other(e.to_string()))?;
    set_jfif_dpi(&mut out, dpi);
    Ok(out)
}

/// Grava a resolução (ppi) no segmento JFIF (APP0) que o libjpeg-turbo escreve logo depois
/// do SOI. Se não houver JFIF, insere um.
fn set_jfif_dpi(jpeg: &mut Vec<u8>, dpi: u16) {
    let dpi = dpi.max(1).to_be_bytes();
    if jpeg.len() > 20 && jpeg[2..4] == [0xFF, 0xE0] && &jpeg[6..11] == b"JFIF\0" {
        jpeg[13] = 1; // unidade: pontos por polegada
        jpeg[14..16].copy_from_slice(&dpi);
        jpeg[16..18].copy_from_slice(&dpi);
    } else if jpeg.len() > 2 {
        let mut app0 = vec![0xFF, 0xE0, 0x00, 0x10];
        app0.extend_from_slice(b"JFIF\0");
        app0.extend_from_slice(&[1, 1, 1]);
        app0.extend_from_slice(&dpi);
        app0.extend_from_slice(&dpi);
        app0.extend_from_slice(&[0, 0]);
        jpeg.splice(2..2, app0);
    }
}

/// Redimensiona RGB 8 bits com SIMD. `lanczos`: Lanczos3 (saída final); senão Catmull-Rom.
pub fn resize_rgb8(img: &RgbImage, w: u32, h: u32, lanczos: bool) -> Result<RgbImage> {
    if img.dimensions() == (w, h) {
        return Ok(img.clone());
    }
    let src =
        fr::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fr::PixelType::U8x3)
            .map_err(|e| Error::Other(e.to_string()))?;
    let mut dst = fr::images::Image::new(w, h, fr::PixelType::U8x3);
    let filter = if lanczos {
        fr::FilterType::Lanczos3
    } else {
        fr::FilterType::CatmullRom
    };
    fr::Resizer::new()
        .resize(
            &src,
            &mut dst,
            &fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(filter)),
        )
        .map_err(|e| Error::Other(e.to_string()))?;
    RgbImage::from_raw(w, h, dst.into_vec())
        .ok_or_else(|| Error::Other("redimensionamento: tamanho inconsistente".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
        })
    }

    #[test]
    fn scale_choice() {
        assert_eq!(
            pick_scale(6000, Some(3450)),
            turbojpeg::ScalingFactor::new(5, 8)
        );
        assert_eq!(
            pick_scale(6000, Some(2048)),
            turbojpeg::ScalingFactor::new(3, 8)
        );
        assert_eq!(
            pick_scale(6000, Some(750)),
            turbojpeg::ScalingFactor::new(1, 8)
        );
        assert_eq!(
            pick_scale(6000, Some(6000)),
            turbojpeg::ScalingFactor::new(8, 8)
        );
        assert_eq!(pick_scale(6000, None), turbojpeg::ScalingFactor::ONE);
    }

    #[test]
    fn roundtrip_scaled_and_dpi() {
        let jpg = encode(&sample(1600, 1000), 85, 300).unwrap();
        assert_eq!(&jpg[6..11], b"JFIF\0");
        assert_eq!((jpg[13], u16::from_be_bytes([jpg[14], jpg[15]])), (1, 300));
        let full = decode_bytes(&jpg, None).unwrap();
        assert_eq!(full.image.dimensions(), (1600, 1000));
        let small = decode_bytes(&jpg, Some(700)).unwrap();
        assert_eq!(
            small.image.dimensions(),
            (800, 500),
            "1/2 é o menor que cobre 700"
        );
        assert_eq!(small.full_long, 1600);
        // Cor preservada (dentro da perda do JPEG).
        let p = full.image.get_pixel(100, 50);
        assert!(
            (p[0] as i32 - 100).abs() < 8 && (p[2] as i32 - 90).abs() < 8,
            "{p:?}"
        );
        assert!(decode_bytes(b"nada", None).is_none());
    }

    #[test]
    fn orientation_is_applied() {
        let jpg = encode(&sample(64, 32), 90, 72).unwrap();
        // Insere um EXIF com orientação 6 (girar 90°).
        let mut w = exif::experimental::Writer::new();
        let f = exif::Field {
            tag: exif::Tag::Orientation,
            ifd_num: exif::In::PRIMARY,
            value: exif::Value::Short(vec![6]),
        };
        w.push_field(&f);
        let mut tiff = std::io::Cursor::new(Vec::new());
        w.write(&mut tiff, false).unwrap();
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff.into_inner());
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpg[2..]);
        assert_eq!(exif_orientation(&out), 6);
        assert_eq!(
            decode_bytes(&out, None).unwrap().image.dimensions(),
            (32, 64)
        );
    }

    #[test]
    fn resize_works() {
        let r = resize_rgb8(&sample(400, 300), 200, 150, true).unwrap();
        assert_eq!(r.dimensions(), (200, 150));
    }
}
