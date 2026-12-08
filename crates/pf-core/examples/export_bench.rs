//! Tempo de exportação de CR3 (revelação + redimensionamento + JPEG), por foto, sem gravar.
//! Uso: `cargo run --release -p pf-core --example export_bench <pasta com CR3>`
use pf_core::develop::DevelopParams;
use pf_core::export::{
    ExportItem, ExportSettings, Identity, OutputSharpen, Resize, render_for_export,
};
use pf_core::formats::Format;
use pf_core::raw::RawFile;
use std::time::Instant;

fn main() {
    let dir = std::env::args().nth(1).expect("pasta com CR3");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cr3")))
        .collect();
    files.sort();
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
        let mut times = Vec::new();
        let mut size = 0;
        for f in &files {
            let info = RawFile::open(f).unwrap().info();
            let it = ExportItem {
                photo_id: "b".into(),
                position: 1,
                path: f.clone(),
                format: Format::Cr3,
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
                params: DevelopParams {
                    exposure: 0.3,
                    contrast: 10.0,
                    ..Default::default()
                },
                width: Some(info.width as i64),
                height: Some(info.height as i64),
            };
            let t = Instant::now();
            let out = render_for_export(&it, &settings, None, &Identity::default()).unwrap();
            times.push(t.elapsed().as_millis());
            size += out.len();
        }
        times.sort();
        println!(
            "{name}: mediana {} ms/foto (min {}, máx {}), arquivo médio {:.1} MB, 1 thread",
            times[times.len() / 2],
            times[0],
            times[times.len() - 1],
            size as f64 / files.len() as f64 / 1e6
        );
    }
}
