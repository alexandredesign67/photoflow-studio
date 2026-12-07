//! Compara a revelação do PhotoFlow (ajustes zerados) com o JPEG embutido pela câmera e
//! mede os tempos. Uso: `cargo run --release -p pf-core --example develop_probe <pasta>`
use pf_core::develop::{
    DevelopParams, WORKING_SIDE, load_working, render, render_with_base, to_jpeg,
};
use pf_core::formats::Format;
use pf_core::raw::RawFile;
use std::time::Instant;

fn luma_stats(rgb: &[u8]) -> (f32, u8, u8, u8) {
    let mut v: Vec<u8> = rgb
        .chunks_exact(3)
        .map(|p| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) as u8)
        .collect();
    let mean = v.iter().map(|&x| x as f32).sum::<f32>() / v.len() as f32;
    v.sort_unstable();
    let q = |f: f32| v[((v.len() - 1) as f32 * f) as usize];
    (mean, q(0.05), q(0.5), q(0.95))
}

fn main() {
    let dir = std::env::args().nth(1).expect("pasta com CR3");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cr3")))
        .collect();
    files.sort();
    println!(
        "arquivo | carregar ms | revelar ms | jpeg ms | PhotoFlow média/p5/p50/p95 | câmera média/p5/p50/p95"
    );
    let mut cal = Vec::new();
    for f in files {
        let t = Instant::now();
        let w = load_working(&f, Format::Cr3, Some(WORKING_SIDE)).unwrap();
        let t_load = t.elapsed().as_millis();
        let t = Instant::now();
        let r = render(&w, &DevelopParams::default());
        let t_render = t.elapsed().as_millis();
        let t = Instant::now();
        let _ = to_jpeg(&r.image, 90).unwrap();
        let t_jpeg = t.elapsed().as_millis();
        let ours = luma_stats(r.image.as_raw());
        let mut raw = RawFile::open(&f).unwrap();
        let emb = raw.embedded_jpeg(Some(4096)).unwrap().unwrap();
        let cam = image::load_from_memory(&emb.data).unwrap().to_rgb8();
        let theirs = luma_stats(cam.as_raw());
        if let Ok(out) = std::env::var("PF_PROBE_OUT") {
            let name = f.file_stem().unwrap().to_string_lossy().into_owned();
            r.image.save(format!("{out}/{name}-photoflow.jpg")).unwrap();
            cam.save(format!("{out}/{name}-camera.jpg")).unwrap();
        }
        println!(
            "{} | {t_load} | {t_render} | {t_jpeg} | {:.0}/{}/{}/{} | {:.0}/{}/{}/{}  ({}x{})",
            f.file_name().unwrap().to_string_lossy(),
            ours.0,
            ours.1,
            ours.2,
            ours.3,
            theirs.0,
            theirs.1,
            theirs.2,
            theirs.3,
            w.width,
            w.height
        );
        cal.push((w, theirs));
    }

    // Calibração: exposição e contraste base que aproximam p5/p50/p95 do JPEG da câmera.
    let mut best = (f32::MAX, 0.0, 0.0);
    for ev10 in 0..=30 {
        for c100 in (100..=160).step_by(5) {
            let (ev, c) = (ev10 as f32 / 10.0, c100 as f32 / 100.0);
            let mut err = 0.0;
            for (w, t) in &cal {
                let s = luma_stats(
                    render_with_base(w, &DevelopParams::default(), ev, c)
                        .image
                        .as_raw(),
                );
                err += (s.1 as f32 - t.1 as f32).powi(2)
                    + (s.2 as f32 - t.2 as f32).powi(2)
                    + (s.3 as f32 - t.3 as f32).powi(2);
            }
            if err < best.0 {
                best = (err, ev, c);
            }
        }
    }
    let rms = (best.0 / (cal.len() * 3) as f32).sqrt();
    println!(
        "melhor: exposição base {:+.1} EV, contraste base {:.2} (erro RMS {rms:.1} níveis de 255)",
        best.1, best.2
    );
}
