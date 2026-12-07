//! Validação do LibRaw com arquivos RAW reais (Fase 2).
//!
//!   cargo run --release -p pf-core --example raw_validate -- <pasta com CR3> [pasta de saída]
//!
//! Para cada arquivo: abre, lê metadados, extrai o JPEG embutido e revela o RAW completo
//! (AHD, 16 bits, sRGB), medindo cada etapa. Com pasta de saída, grava para inspeção visual
//! lado a lado: à esquerda o JPEG da câmera, à direita a revelação do LibRaw (sem ajustes).
use std::path::{Path, PathBuf};
use std::time::Instant;

use pf_core::raw::{Demosaic, RawFile, libraw_version};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("uso: raw_validate <pasta> [saída]"));
    let out = args.next().map(PathBuf::from);
    if let Some(o) = &out {
        std::fs::create_dir_all(o).unwrap();
    }
    println!("LibRaw {}", libraw_version());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cr3") || e.eq_ignore_ascii_case("cr2"))
        })
        .collect();
    files.sort();
    let (mut ok, mut fail) = (0, 0);
    for f in &files {
        match validate(f, out.as_deref()) {
            Ok(()) => ok += 1,
            Err(e) => {
                fail += 1;
                println!("FALHOU {}: {e}", f.display());
            }
        }
    }
    println!("\n{ok} ok, {fail} falhas de {} arquivos", files.len());
    if fail > 0 {
        std::process::exit(1);
    }
}

fn validate(path: &Path, out: Option<&Path>) -> pf_core::Result<()> {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    let t0 = Instant::now();
    let mut raw = RawFile::open(path)?;
    let t_open = t0.elapsed();
    let info = raw.info();
    let t1 = Instant::now();
    let jpeg = raw.embedded_jpeg(None)?;
    let t_thumb = t1.elapsed();
    let t2 = Instant::now();
    let img = raw.develop(Demosaic::Ahd)?;
    let t_dev = t2.elapsed();

    println!("\n{name}");
    println!(
        "  {} {} | lente: {} | ISO {} | {} | f/{} | {} mm",
        info.make,
        info.model,
        info.lens.as_deref().unwrap_or("—"),
        info.iso.map(|v| v.to_string()).unwrap_or("—".into()),
        info.shutter
            .map(|s| if s < 1.0 {
                format!("1/{:.0}", 1.0 / s)
            } else {
                format!("{s} s")
            })
            .unwrap_or("—".into()),
        info.aperture
            .map(|v| format!("{v:.1}"))
            .unwrap_or("—".into()),
        info.focal_length
            .map(|v| format!("{v:.0}"))
            .unwrap_or("—".into()),
    );
    println!(
        "  imagem {}×{} (flip {}) | revelada {}×{}",
        info.width, info.height, info.flip, img.width, img.height
    );
    for e in &info.embedded {
        println!(
            "  embutido #{}: {} {}×{} ({} KB)",
            e.index,
            if e.jpeg { "JPEG" } else { "outro" },
            e.width,
            e.height,
            e.bytes / 1024
        );
    }
    println!(
        "  tempos: abrir {:.0} ms · JPEG embutido {:.0} ms · revelação AHD {:.0} ms",
        t_open.as_secs_f64() * 1e3,
        t_thumb.as_secs_f64() * 1e3,
        t_dev.as_secs_f64() * 1e3
    );
    if img.width.max(img.height) < 3000 {
        return Err(pf_core::Error::Other(format!(
            "resolução inesperada {}×{}",
            img.width, img.height
        )));
    }

    if let (Some(out), Some(j)) = (out, jpeg) {
        let cam = image::load_from_memory(&j.data)
            .map_err(|e| pf_core::Error::Other(e.to_string()))?
            .to_rgb8();
        let h = 900u32;
        let cam = image::imageops::resize(
            &cam,
            cam.width() * h / cam.height(),
            h,
            image::imageops::FilterType::Triangle,
        );
        let dev8: Vec<u8> = img.data.iter().map(|v| (*v >> 8) as u8).collect();
        let dev = image::RgbImage::from_raw(img.width, img.height, dev8).unwrap();
        let dev = image::imageops::resize(
            &dev,
            dev.width() * h / dev.height(),
            h,
            image::imageops::FilterType::Triangle,
        );
        let mut canvas = image::RgbImage::new(cam.width() + dev.width() + 8, h);
        image::imageops::overlay(&mut canvas, &cam, 0, 0);
        image::imageops::overlay(&mut canvas, &dev, (cam.width() + 8) as i64, 0);
        canvas
            .save(out.join(name.replace(".CR3", ".png")))
            .map_err(|e| pf_core::Error::Other(e.to_string()))?;
    }
    Ok(())
}
