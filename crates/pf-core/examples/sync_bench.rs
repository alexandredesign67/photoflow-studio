//! Velocidade de "aplicar preset a várias fotos": revelação no tamanho da prévia (2048 px)
//! e gravação das prévias em JPEG, sem catálogo.
//!
//! Uso: `cargo run --release -p pf-core --example sync_bench <pasta com JPEG>`
use pf_core::develop::{DevelopParams, load_working, render, render_preview};
use pf_core::formats::Format;
use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let dir = std::env::args().nth(1).expect("pasta com JPEG");
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        .collect();
    let mut p = DevelopParams {
        exposure: 0.3,
        contrast: 15.0,
        vibrance: 10.0,
        ..Default::default()
    };
    p.hsl.sat[1] = -10.0;
    let batch: Vec<_> = files.iter().cycle().take(files.len() * 6).collect();
    let tmp = tempfile::tempdir().unwrap();
    for (name, fast) in [
        ("antes (revelação exata)", false),
        ("agora (caminho rápido)", true),
    ] {
        let t = Instant::now();
        batch.par_iter().enumerate().for_each(|(i, f)| {
            let img = if fast {
                render_preview(f, Format::Jpeg, &p).unwrap()
            } else {
                render(&load_working(f, Format::Jpeg, Some(2048)).unwrap(), &p).image
            };
            pf_core::previews::write_edited(tmp.path(), &format!("x{i}"), 1, &img).unwrap();
        });
        let rate = batch.len() as f64 / t.elapsed().as_secs_f64();
        println!(
            "{name}: {rate:.1} fotos/s com {} threads → 2000 fotos em {:.0} s",
            rayon::current_num_threads(),
            2000.0 / rate
        );
    }
}
