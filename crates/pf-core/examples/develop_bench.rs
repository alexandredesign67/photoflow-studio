//! Mede o Develop com JPEG de câmera (o fluxo principal):
//! `cargo run --release -p pf-core --example develop_bench -- <pasta com CR3 ou JPEG> [saída]`
//! Para cada CR3, usa o JPEG de resolução total embutido pela câmera.
use std::path::PathBuf;
use std::time::Instant;

use pf_core::color::{ColorGrade, HslMix, ToneCurve, Wheel};
use pf_core::detail::{NoiseReduction, Sharpening};
use pf_core::develop::{DevelopParams, FullSource, WORKING_SIDE, load_working, render};
use pf_core::formats::Format;
use pf_core::raw::{Demosaic, RawFile};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("pasta"));
    let out = std::env::temp_dir().join("pf-develop-bench");
    std::fs::create_dir_all(&out).unwrap();
    let mut jpegs = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase());
        match ext.as_deref() {
            Some("cr3") => {
                // JPEG de 24 MP como o da câmera: revelação do LibRaw em sRGB, qualidade 92.
                let dst = out.join(p.with_extension("jpg").file_name().unwrap());
                if !dst.is_file() {
                    let rgb = RawFile::open(&p).unwrap().develop(Demosaic::Ahd).unwrap();
                    let px: Vec<u8> = rgb.data.iter().map(|v| (v >> 8) as u8).collect();
                    let img = image::RgbImage::from_raw(rgb.width, rgb.height, px).unwrap();
                    let mut f = std::fs::File::create(&dst).unwrap();
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 92)
                        .encode_image(&img)
                        .unwrap();
                }
                jpegs.push(dst);
            }
            Some("jpg" | "jpeg") => jpegs.push(p),
            _ => {}
        }
    }
    jpegs.sort();
    let all = DevelopParams {
        exposure: 0.3,
        contrast: 15.0,
        curve: ToneCurve {
            rgb: vec![[0.0, 0.0], [0.25, 0.2], [0.75, 0.8], [1.0, 1.0]],
            ..Default::default()
        },
        hsl: HslMix {
            sat: [10.0, 0.0, 0.0, -20.0, 0.0, 15.0, 0.0, 0.0],
            ..Default::default()
        },
        grading: ColorGrade {
            shadows: Wheel {
                hue: 210.0,
                sat: 20.0,
                lum: 0.0,
            },
            highlights: Wheel {
                hue: 40.0,
                sat: 15.0,
                lum: 0.0,
            },
            ..Default::default()
        },
        sharpening: Sharpening {
            amount: 50.0,
            ..Default::default()
        },
        noise: NoiseReduction {
            luminance: 30.0,
            color: 25.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (mut open, mut base, mut full_fx, mut fload, mut region, mut whole) =
        (vec![], vec![], vec![], vec![], vec![], vec![]);
    for f in &jpegs {
        let t = Instant::now();
        let w = load_working(f, Format::Jpeg, Some(WORKING_SIDE)).unwrap();
        open.push(ms(t));
        let t = Instant::now();
        render(
            &w,
            &DevelopParams {
                exposure: 0.3,
                ..Default::default()
            },
        );
        base.push(ms(t));
        let t = Instant::now();
        render(&w, &all);
        full_fx.push(ms(t));
        let t = Instant::now();
        let src = FullSource::load(f, Format::Jpeg).unwrap();
        fload.push(ms(t));
        let t = Instant::now();
        src.render_region(&all, src.width / 2 - 800, src.height / 2 - 450, 1600, 900);
        region.push(ms(t));
        let t = Instant::now();
        let w = load_working(f, Format::Jpeg, None).unwrap();
        render(&w, &all);
        whole.push(ms(t));
        println!(
            "{} {}×{}",
            f.file_name().unwrap().to_string_lossy(),
            src.width,
            src.height
        );
    }
    println!("abrir para edição (2048 px): {:.0} ms", median(open));
    println!("revelar 2048 px, ajustes básicos: {:.0} ms", median(base));
    println!(
        "revelar 2048 px, todos os ajustes (curva, HSL, cores, nitidez, ruído): {:.0} ms",
        median(full_fx)
    );
    println!(
        "carregar resolução total para o 1:1: {:.0} ms",
        median(fload)
    );
    println!(
        "revelar região 1:1 1600×900 com todos: {:.0} ms",
        median(region)
    );
    println!(
        "revelar a foto inteira em 100% com todos (exportação): {:.0} ms",
        median(whole)
    );
    // Custo de cada grupo, na imagem de 2048 px da primeira foto.
    let w = load_working(&jpegs[0], Format::Jpeg, Some(WORKING_SIDE)).unwrap();
    let parts: [(&str, DevelopParams); 5] = [
        (
            "curva",
            DevelopParams {
                curve: all.curve.clone(),
                ..Default::default()
            },
        ),
        (
            "HSL",
            DevelopParams {
                hsl: all.hsl.clone(),
                ..Default::default()
            },
        ),
        (
            "correção de cores",
            DevelopParams {
                grading: all.grading.clone(),
                ..Default::default()
            },
        ),
        (
            "nitidez",
            DevelopParams {
                sharpening: all.sharpening.clone(),
                ..Default::default()
            },
        ),
        (
            "ruído",
            DevelopParams {
                noise: all.noise.clone(),
                ..Default::default()
            },
        ),
    ];
    for (name, p) in parts {
        let v: Vec<f64> = (0..5)
            .map(|_| {
                let t = Instant::now();
                render(&w, &p);
                ms(t)
            })
            .collect();
        println!("  só {name}: {:.0} ms", median(v));
    }
    println!("threads: {}", rayon::current_num_threads());
}
