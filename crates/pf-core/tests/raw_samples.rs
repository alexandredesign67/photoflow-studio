//! Validação com arquivos RAW reais. Os arquivos não ficam no repositório:
//! aponte `PF_RAW_SAMPLES` para uma pasta com CR3 da Canon EOS 250D (SL3).
//! Sem a variável, o teste é pulado (o CI baixa amostras CC0 de raw.pixls.us).

use pf_core::formats::{self, Format};
use pf_core::metadata::{cr3_preview_jpeg, read_basic};
use pf_core::raw::{Demosaic, RawFile};
use std::path::PathBuf;

fn samples() -> Option<Vec<PathBuf>> {
    let dir = std::env::var_os("PF_RAW_SAMPLES")?;
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("PF_RAW_SAMPLES ilegível")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cr3")))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "PF_RAW_SAMPLES não contém .CR3");
    Some(v)
}

#[test]
fn sl3_cr3_metadata_preview_and_decode() {
    let Some(files) = samples() else {
        eprintln!("PF_RAW_SAMPLES não definido: teste pulado");
        return;
    };
    for (i, path) in files.iter().enumerate() {
        let name = path.file_name().unwrap().to_string_lossy();
        assert_eq!(formats::sniff(path).unwrap(), Some(Format::Cr3), "{name}");

        // metadados lidos direto das caixas CMT1/CMT2
        let m = read_basic(path, Format::Cr3);
        assert_eq!(m.camera_model.as_deref(), Some("Canon EOS 250D"), "{name}");
        assert!(m.capture_time.is_some(), "{name}: sem data");
        assert!(m.iso.is_some_and(|v| v >= 100), "{name}: ISO {:?}", m.iso);
        assert_eq!((m.width, m.height), (Some(6000), Some(4000)), "{name}");

        // prévia da câmera (caixa PRVW): JPEG válido de 1620 px
        let prvw = cr3_preview_jpeg(path).unwrap_or_else(|| panic!("{name}: sem PRVW"));
        let img = image::load_from_memory_with_format(&prvw, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(img.width().max(img.height()), 1620, "{name}");

        // LibRaw abre e concorda com os metadados
        let mut raw = RawFile::open(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let info = raw.info();
        assert_eq!(info.model, "EOS 250D", "{name}");
        assert_eq!(info.iso.map(i64::from), m.iso, "{name}");
        assert!(
            info.width >= 6000 && info.height >= 4000,
            "{name}: {}×{}",
            info.width,
            info.height
        );
        let emb = raw.embedded_jpeg(None).unwrap().expect("JPEG embutido");
        assert!(emb.data.starts_with(&[0xFF, 0xD8]), "{name}");

        // decodificação real do sensor (meia resolução no primeiro arquivo para manter o teste curto)
        if i == 0 {
            let rgb = raw.develop(Demosaic::HalfSize).unwrap();
            assert!(
                rgb.width >= 3000 && rgb.height >= 2000,
                "{}×{}",
                rgb.width,
                rgb.height
            );
            assert_eq!(rgb.data.len(), (rgb.width * rgb.height * 3) as usize);
            let mean = rgb.data.iter().map(|&v| v as u64).sum::<u64>() / rgb.data.len() as u64;
            assert!(
                mean > 1000 && mean < 60000,
                "imagem preta ou estourada: média {mean}"
            );
        }
    }
}

#[test]
fn sl3_cr3_develop_engine() {
    use pf_core::develop::{DevelopParams, WORKING_SIDE, load_working, render};
    use pf_core::formats::Format;
    let Some(files) = samples() else {
        eprintln!("PF_RAW_SAMPLES não definido: teste pulado");
        return;
    };
    for f in files {
        let w = load_working(&f, Format::Cr3, Some(WORKING_SIDE)).unwrap();
        assert_eq!(w.width.max(w.height), WORKING_SIDE, "{}", f.display());
        let mean = |p: &DevelopParams| {
            let r = render(&w, p);
            let px = r.image.as_raw();
            px.iter().map(|&v| v as f64).sum::<f64>() / px.len() as f64
        };
        let base = mean(&DevelopParams::default());
        // Calibrado para ficar perto do JPEG da câmera (média ~110–125 nas amostras).
        assert!(
            (70.0..170.0).contains(&base),
            "{}: média {base}",
            f.display()
        );
        let up = mean(&DevelopParams {
            exposure: 1.0,
            ..Default::default()
        });
        let down = mean(&DevelopParams {
            exposure: -1.0,
            ..Default::default()
        });
        assert!(
            up > base + 10.0 && down < base - 10.0,
            "{}: {down} {base} {up}",
            f.display()
        );
    }
}
