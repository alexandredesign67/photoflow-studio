//! Custo da nitidez/redução de ruído da revelação no tamanho de exportação (1 thread).
//! Uso: `cargo run --release -p pf-core --example detail_bench`
use pf_core::detail::{NoiseReduction, Sharpening, banded};
use std::time::Instant;

fn main() {
    let (w, h) = (3450usize, 2302usize);
    let mut s = 1u32;
    let img: Vec<f32> = (0..w * h * 3)
        .map(|k| {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let base = ((k / 3) % w) as f32 / w as f32;
            (base + ((s >> 16) as f32 / 65535.0 - 0.5) * 0.06).clamp(0.0, 1.0)
        })
        .collect();
    let scale = 3450.0 / 6024.0;
    let sh = Sharpening {
        amount: 40.0,
        ..Default::default()
    };
    let nr_l = NoiseReduction {
        luminance: 20.0,
        ..Default::default()
    };
    let nr_c = NoiseReduction {
        color: 25.0,
        ..Default::default()
    };
    let nr = NoiseReduction {
        luminance: 20.0,
        color: 25.0,
        ..Default::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let cases: [(&str, &Sharpening, &NoiseReduction); 4] = [
        ("nitidez 40", &sh, &NoiseReduction::default()),
        ("ruído luminância 20", &Sharpening::default(), &nr_l),
        ("ruído cor 25", &Sharpening::default(), &nr_c),
        ("tudo", &sh, &nr),
    ];
    for (name, sh, nr) in cases {
        let mut best = u128::MAX;
        for _ in 0..3 {
            let mut v = vec![0u8; w * h * 3];
            let t = Instant::now();
            pool.install(|| {
                banded(
                    w,
                    h,
                    scale,
                    sh,
                    nr,
                    128,
                    &mut v,
                    |row0, buf| buf.copy_from_slice(&img[row0 * w * 3..row0 * w * 3 + buf.len()]),
                    |dst, src| {
                        for (o, i) in dst.iter_mut().zip(src) {
                            *o = (i.clamp(0.0, 1.0) * 255.0) as u8;
                        }
                    },
                )
            });
            best = best.min(t.elapsed().as_millis());
        }
        println!("{name}: {best} ms (3450×2302, 1 thread)");
    }
}
