use pf_core::catalog::PhotoQuery;
use pf_core::import::{ImportMode, ImportOptions, run_import};
use pf_core::previews::{STANDARD_SIDE, THUMB_SIDE, build_previews, previews_dir};
use pf_core::{Catalog, paths};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// JPEG grande com tag Orientation (1 = normal, 6 = girar 90° no sentido horário).
fn big_jpeg(path: &Path, w: u32, h: u32, orientation: u16) {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85)
        .encode_image(&img)
        .unwrap();
    use exif::experimental::Writer;
    use exif::{Field, In, Tag, Value};
    let o = Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![orientation]),
    };
    let mut wr = Writer::new();
    wr.push_field(&o);
    let mut tiff = std::io::Cursor::new(Vec::new());
    wr.write(&mut tiff, false).unwrap();
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff.into_inner());
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpg[2..]);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

fn dims(path: &str) -> (u32, u32) {
    image::image_dimensions(path).unwrap()
}

#[test]
fn previews_are_generated_oriented_bounded_and_incremental() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("cartao");
    big_jpeg(&card.join("A_paisagem.JPG"), 3000, 2000, 1);
    big_jpeg(&card.join("B_retrato.JPG"), 2400, 1600, 6);
    image::RgbImage::from_pixel(300, 200, image::Rgb([10, 20, 30]))
        .save(card.join("C_pequena.png"))
        .unwrap();
    let originals: Vec<_> = ["A_paisagem.JPG", "B_retrato.JPG", "C_pequena.png"]
        .iter()
        .map(|n| paths::hash_file(&card.join(n)).unwrap())
        .collect();

    let cat_path = dir.path().join("cat.pfcat");
    let cat = Catalog::open(&cat_path).unwrap();
    let opts = ImportOptions {
        source: card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    run_import(&cat, &opts, 2, cancel.clone(), |_| {}).unwrap();

    let mut last = None;
    let rep = build_previews(&cat, 2, cancel.clone(), |p| last = Some(p.clone())).unwrap();
    assert_eq!(rep.generated, 3, "{:?}", rep.errors);
    assert!(rep.errors.is_empty());
    let last = last.unwrap();
    assert_eq!((last.done, last.total), (3, 3));

    let page = cat
        .list_photos(&PhotoQuery {
            sort: Some("name".into()),
            ..Default::default()
        })
        .unwrap();
    let by_name = |n: &str| page.items.iter().find(|p| p.file_name == n).unwrap();

    let a = by_name("A_paisagem.JPG");
    let (sw, sh) = dims(a.preview_path.as_deref().unwrap());
    assert_eq!(sw.max(sh), STANDARD_SIDE);
    assert!(sw > sh, "paisagem continua paisagem");
    let (tw, th) = dims(a.thumb_path.as_deref().unwrap());
    assert_eq!(tw.max(th), THUMB_SIDE);

    let b = by_name("B_retrato.JPG");
    let (sw, sh) = dims(b.preview_path.as_deref().unwrap());
    assert!(sh > sw, "Orientation=6 aplicada: retrato ({sw}×{sh})");

    // imagem menor que o limite não é ampliada
    let c = by_name("C_pequena.png");
    assert_eq!(dims(c.preview_path.as_deref().unwrap()), (300, 200));

    // prévias ficam ao lado do catálogo, nunca junto dos originais
    let pdir = previews_dir(&cat_path);
    assert!(Path::new(a.thumb_path.as_deref().unwrap()).starts_with(&pdir));
    for (n, h) in ["A_paisagem.JPG", "B_retrato.JPG", "C_pequena.png"]
        .iter()
        .zip(&originals)
    {
        assert_eq!(
            &paths::hash_file(&card.join(n)).unwrap(),
            h,
            "original {n} alterado"
        );
    }
    let leftovers: Vec<_> = walk(&pdir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "part"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporários esquecidos: {leftovers:?}"
    );

    // segunda passada não refaz nada
    let rep2 = build_previews(&cat, 2, cancel, |_| {}).unwrap();
    assert_eq!(rep2.generated, 0);
}

#[test]
fn corrupt_image_is_reported_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let card = dir.path().join("cartao");
    big_jpeg(&card.join("ok.JPG"), 800, 600, 1);
    // cabeçalho JPEG válido (passa na detecção por conteúdo), corpo truncado
    let mut bad = std::fs::read(card.join("ok.JPG")).unwrap();
    bad.truncate(400);
    std::fs::write(card.join("truncado.JPG"), bad).unwrap();

    let cat = Catalog::open(&dir.path().join("c.pfcat")).unwrap();
    let opts = ImportOptions {
        source: card,
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    run_import(&cat, &opts, 1, cancel.clone(), |_| {}).unwrap();
    let rep = build_previews(&cat, 2, cancel, |_| {}).unwrap();
    assert_eq!(rep.generated, 1);
    assert_eq!(rep.errors.len(), 1);
    assert!(rep.errors[0].0.ends_with("truncado.JPG"));
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn removing_a_folder_forgets_it_but_never_touches_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("jogo_a");
    let b = dir.path().join("jogo_b");
    big_jpeg(&a.join("A1.JPG"), 800, 600, 1);
    big_jpeg(&a.join("A2.JPG"), 810, 600, 1);
    big_jpeg(&b.join("B1.JPG"), 820, 600, 1);
    let hashes: Vec<_> = [a.join("A1.JPG"), a.join("A2.JPG")]
        .iter()
        .map(|p| paths::hash_file(p).unwrap())
        .collect();

    let cat = Catalog::open(&dir.path().join("cat.pfcat")).unwrap();
    for src in [&a, &b] {
        let opts = ImportOptions {
            source: src.clone(),
            mode: ImportMode::Reference,
            event_id: None,
            recursive: true,
            skip_duplicates: true,
        };
        run_import(&cat, &opts, 2, Arc::new(AtomicBool::new(false)), |_| {}).unwrap();
    }
    build_previews(&cat, 2, Arc::new(AtomicBool::new(false)), |_| {}).unwrap();
    let all = cat
        .list_photos(&PhotoQuery {
            sort: Some("name".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(all.total, 3);
    let a1 = all
        .items
        .iter()
        .find(|p| p.file_name == "A1.JPG")
        .unwrap()
        .id
        .clone();
    cat.set_rating(std::slice::from_ref(&a1), 4).unwrap();
    let params = pf_core::develop::DevelopParams {
        exposure: 0.5,
        ..Default::default()
    };
    cat.save_edit(std::slice::from_ref(&a1), &params, "teste")
        .unwrap();
    let (thumb, std_prev) = cat.preview_paths(&a1).unwrap();
    let (thumb, std_prev) = (thumb.unwrap(), std_prev.unwrap());
    assert!(Path::new(&thumb).is_file());

    let folders = cat.list_folders().unwrap();
    let fa = folders.iter().find(|f| f.path.ends_with("jogo_a")).unwrap();
    let info = cat.folder_removal_info(&fa.id).unwrap();
    assert_eq!((info.photos, info.edited, info.marked), (2, 1, 1));

    let done = cat.remove_folder(&fa.id).unwrap();
    assert_eq!(done.photos, 2);
    let left = cat.list_photos(&PhotoQuery::default()).unwrap();
    assert_eq!(left.total, 1);
    assert_eq!(left.items[0].file_name, "B1.JPG");
    assert_eq!(cat.list_folders().unwrap().len(), 1);
    assert!(cat.edit_history(&a1).unwrap().is_empty());
    // Cache de prévias apagado; a outra pasta mantém o dela.
    assert!(!Path::new(&thumb).exists() && !Path::new(&std_prev).exists());
    assert!(Path::new(&cat.preview_paths(&left.items[0].id).unwrap().0.unwrap()).is_file());
    // Originais intactos, e importar de novo traz as fotos de volta.
    for (p, h) in [a.join("A1.JPG"), a.join("A2.JPG")].iter().zip(&hashes) {
        assert_eq!(&paths::hash_file(p).unwrap(), h);
    }
    assert!(cat.remove_folder(&fa.id).is_err(), "pasta já removida");
    let opts = ImportOptions {
        source: a.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let rep = run_import(&cat, &opts, 2, Arc::new(AtomicBool::new(false)), |_| {}).unwrap();
    assert_eq!(rep.imported, 2, "{rep:?}");
}
