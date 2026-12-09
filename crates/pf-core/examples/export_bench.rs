//! Velocidade de exportação de CR3 ou JPEG (revelação + redimensionamento + JPEG), sem
//! gravar no disco: tempo por foto em 1 thread e vazão (fotos/s) com todos os núcleos.
//! Uso: `cargo run --release -p pf-core --example export_bench <pasta com CR3 ou JPEG>`
use pf_core::develop::DevelopParams;
use pf_core::export::{
    ExportItem, ExportSettings, Identity, OutputSharpen, Resize, render_for_export,
};
use pf_core::formats::Format;
use pf_core::raw::RawFile;
use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let dir = std::env::args().nth(1).expect("pasta com CR3 ou JPEG");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|e| {
                ["cr3", "jpg", "jpeg"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            })
        })
        .collect();
    files.sort();
    // PF_DETALHE=1: ajustes de um preset típico do Lightroom (nitidez 40, ruído 20/25).
    let mut params = DevelopParams {
        exposure: 0.3,
        contrast: 10.0,
        ..Default::default()
    };
    if std::env::var("PF_DETALHE").is_ok_and(|v| v == "1") {
        params.sharpening.amount = 40.0;
        params.noise.luminance = 20.0;
        params.noise.color = 25.0;
    }
    let items: Vec<ExportItem> = files
        .iter()
        .map(|f| {
            let is_cr3 = f.extension().is_some_and(|e| e.eq_ignore_ascii_case("cr3"));
            let (w, h) = if is_cr3 {
                let info = RawFile::open(f).unwrap().info();
                (info.width, info.height)
            } else {
                image::image_dimensions(f).unwrap()
            };
            ExportItem {
                photo_id: "b".into(),
                position: 1,
                path: f.clone(),
                format: if is_cr3 { Format::Cr3 } else { Format::Jpeg },
                file_name: f.file_name().unwrap().to_string_lossy().into(),
                missing: false,
                capture_time: None,
                camera_make: None,
                camera_model: None,
                lens: None,
                iso: None,
                exposure_time: None,
                f_number: None,
                focal_length: None,
                rating: 0,
                event: None,
                edit_version: None,
                params: params.clone(),
                width: Some(w as i64),
                height: Some(h as i64),
            }
        })
        .collect();
    let profiles = [
        ("Resolução total, q92", None, 92, false, None),
        ("Entrega HD 2048, q90", Some(2048), 90, false, None),
        ("Instagram 1350, q88", Some(1350), 88, false, None),
        ("Aresta 3450, q81, nitidez tela", Some(3450), 81, true, None),
        (
            "Aresta 3450, q90, nitidez, até 1000 K",
            Some(3450),
            90,
            true,
            Some(1000),
        ),
    ];
    let threads = rayon::current_num_threads();
    for (name, px, q, sharp, max_kb) in profiles {
        let settings = ExportSettings {
            quality: q,
            resize: px.map(|p| Resize {
                mode: "long_edge".into(),
                pixels: p,
            }),
            sharpen: sharp.then(OutputSharpen::default),
            max_kb,
            ..Default::default()
        };
        let one = |it: &ExportItem| {
            render_for_export(it, &settings, None, &Identity::default())
                .unwrap()
                .len()
        };
        // Uma foto por vez, sem paralelismo interno: custo de CPU por foto.
        let single = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let mut times = Vec::new();
        let mut size = 0;
        for it in &items {
            let t = Instant::now();
            size += single.install(|| one(it));
            times.push(t.elapsed().as_millis());
        }
        times.sort();
        // Vazão: muitas fotos ao mesmo tempo, como na fila de exportação.
        let batch: Vec<&ExportItem> = items.iter().cycle().take(items.len().max(1) * 6).collect();
        let t = Instant::now();
        batch.par_iter().for_each(|it| {
            one(it);
        });
        let rate = batch.len() as f64 / t.elapsed().as_secs_f64();
        println!(
            "{name}: {} ms/foto em 1 thread (min {}, máx {}), arquivo médio {:.1} MB | {:.1} fotos/s com {threads} threads → 2000 fotos em {:.0} s",
            times[times.len() / 2],
            times[0],
            times[times.len() - 1],
            size as f64 / items.len() as f64 / 1e6,
            rate,
            2000.0 / rate
        );
    }
}
