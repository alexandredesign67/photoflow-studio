//! Tempo de cada etapa da exportação rápida de um JPEG (aresta 3450, nitidez de tela).
//! Uso: `cargo run --release -p pf-core --example export_stages <arquivo.jpg>`
use std::time::Instant;

use pf_core::develop::{DevelopParams, render_rgb8_image};
use pf_core::export::{OutputSharpen, unsharp_luma};

fn main() {
    let f = std::env::args().nth(1).expect("arquivo JPEG");
    for _ in 0..3 {
        let t = Instant::now();
        let bytes = std::fs::read(&f).unwrap();
        let read = t.elapsed();
        let t = Instant::now();
        let full = pf_core::jpeg::decode_bytes(&bytes, None).unwrap();
        println!(
            "  decodificar inteira: {:?} ({}×{})",
            t.elapsed(),
            full.image.width(),
            full.image.height()
        );
        drop(full);
        let t = Instant::now();
        let dec = pf_core::jpeg::decode_bytes(&bytes, Some(3450)).unwrap();
        let decode = t.elapsed();
        let (w, h) = dec.image.dimensions();
        let s = 3450.0 / w.max(h) as f32;
        let (tw, th) = ((w as f32 * s).round() as u32, (h as f32 * s).round() as u32);
        let t = Instant::now();
        let img = pf_core::jpeg::resize_rgb8(&dec.image, tw, th, true).unwrap();
        let resize = t.elapsed();
        let p = DevelopParams {
            exposure: 0.3,
            contrast: 10.0,
            ..Default::default()
        };
        let t = Instant::now();
        let mut out = render_rgb8_image(&img, s, &p);
        let dev = t.elapsed();
        let t = Instant::now();
        let (r, a) = OutputSharpen::default().strength(tw.max(th));
        unsharp_luma(&mut out, r, a);
        let sharp = t.elapsed();
        let t = Instant::now();
        let jpg = pf_core::jpeg::encode(&out, 81, 72).unwrap();
        let enc = t.elapsed();
        println!(
            "ler {read:?} | decodificar {decode:?} | redimensionar {resize:?} | revelar {dev:?} | nitidez {sharp:?} | codificar {enc:?} ({} KB)",
            jpg.len() / 1024
        );
    }
}
