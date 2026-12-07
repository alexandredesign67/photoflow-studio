use pf_core::catalog::PhotoQuery;
use pf_core::import::{ImportMode, ImportOptions, run_import};
use pf_core::{Catalog, paths};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// JPEG real (codificado pelo crate `image`) com bloco EXIF inserido após o SOI.
fn jpeg_with_exif(path: &Path, seed: u8, model: &str, datetime: &str) {
    let img = image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([seed, (x * 4) as u8, (y * 5) as u8])
    });
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90)
        .encode_image(&img)
        .unwrap();

    use exif::experimental::Writer;
    use exif::{Field, In, Rational, Tag, Value};
    let make = Field {
        tag: Tag::Make,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![b"Canon".to_vec()]),
    };
    let mdl = Field {
        tag: Tag::Model,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![model.as_bytes().to_vec()]),
    };
    let dto = Field {
        tag: Tag::DateTimeOriginal,
        ifd_num: In::PRIMARY,
        value: Value::Ascii(vec![datetime.as_bytes().to_vec()]),
    };
    let iso = Field {
        tag: Tag::PhotographicSensitivity,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![1600]),
    };
    let exp = Field {
        tag: Tag::ExposureTime,
        ifd_num: In::PRIMARY,
        value: Value::Rational(vec![Rational {
            num: 1,
            denom: 2000,
        }]),
    };
    let fnum = Field {
        tag: Tag::FNumber,
        ifd_num: In::PRIMARY,
        value: Value::Rational(vec![Rational { num: 28, denom: 10 }]),
    };
    let mut w = Writer::new();
    for f in [&make, &mdl, &dto, &iso, &exp, &fnum] {
        w.push_field(f);
    }
    let mut tiff = std::io::Cursor::new(Vec::new());
    w.write(&mut tiff, false).unwrap();
    let tiff = tiff.into_inner();

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let len = (app1.len() + 2) as u16;
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpg[2..]);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    card: PathBuf,
}

/// Simula um cartão de memória: DCIM/100CANON com fotos, uma duplicata,
/// um arquivo falso, uma pasta oculta e um PNG.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let card = root.join("cartao");
    let dcim = card.join("DCIM/100CANON");
    jpeg_with_exif(
        &dcim.join("IMG_0001.JPG"),
        10,
        "Canon EOS 250D",
        "2026:11:15 08:31:02",
    );
    jpeg_with_exif(
        &dcim.join("IMG_0002.JPG"),
        20,
        "Canon EOS 250D",
        "2026:11:15 08:31:03",
    );
    jpeg_with_exif(
        &card.join("DCIM/101CANON/IMG_0103.JPG"),
        30,
        "Canon EOS 250D",
        "2026:11:16 09:00:00",
    );
    std::fs::copy(dcim.join("IMG_0001.JPG"), dcim.join("IMG_0001_copia.JPG")).unwrap(); // duplicata
    std::fs::write(dcim.join("FALSO.JPG"), b"<html>nao sou imagem</html>").unwrap();
    jpeg_with_exif(
        &card.join(".Trashes/IMG_9999.JPG"),
        40,
        "x",
        "2026:01:01 00:00:00",
    );
    image::RgbImage::new(10, 7)
        .save(card.join("print.png"))
        .unwrap();
    std::fs::write(card.join("leia-me.txt"), b"texto").unwrap();
    Fixture {
        _dir: dir,
        root,
        card,
    }
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn reference_import_reads_metadata_skips_duplicates_and_is_idempotent() {
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("catalogo/catalog.pfcat")).unwrap();
    let before = paths::hash_file(&fx.card.join("DCIM/100CANON/IMG_0001.JPG")).unwrap();

    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let mut last = None;
    let rep = run_import(&cat, &opts, 4, no_cancel(), |p| last = Some(p.clone())).unwrap();

    // 5 candidatos (4 JPG + 1 PNG; .txt e pasta oculta ignorados)
    assert_eq!(rep.files_found, 6, "{rep:?}"); // inclui FALSO.JPG como candidato por extensão
    assert_eq!(rep.unsupported, 1, "arquivo falso detectado pelo conteúdo");
    assert_eq!(rep.duplicates, 1);
    assert_eq!(rep.imported, 4);
    assert!(rep.errors.is_empty(), "{:?}", rep.errors);
    assert_eq!(last.unwrap().phase, "done");

    let page = cat
        .list_photos(&PhotoQuery {
            search: Some("img_0002".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.total, 1);
    let p = &page.items[0];
    assert_eq!(p.camera_model.as_deref(), Some("Canon EOS 250D"));
    assert_eq!(p.capture_time.as_deref(), Some("2026-11-15T08:31:03"));
    assert_eq!(p.iso, Some(1600));
    assert_eq!(p.exposure_time.as_deref(), Some("1/2000"));
    assert_eq!(p.f_number, Some(2.8));
    assert_eq!(p.width, Some(64));
    let png = cat
        .list_photos(&PhotoQuery {
            search: Some("print".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(png.items[0].width, Some(10));

    // original intacto
    assert_eq!(
        paths::hash_file(&fx.card.join("DCIM/100CANON/IMG_0001.JPG")).unwrap(),
        before
    );

    // reimportar não duplica
    let rep2 = run_import(&cat, &opts, 2, no_cancel(), |_| {}).unwrap();
    assert_eq!(rep2.imported, 0);
    assert_eq!(rep2.already_in_catalog, 4);

    let stats = cat.stats().unwrap();
    assert_eq!(stats.photos, 4);
    assert_eq!(stats.folders, 1);
    assert_eq!(cat.list_import_sessions(10).unwrap().len(), 2);

    // arquivo removido do disco é marcado como ausente (nada é apagado do catálogo)
    std::fs::remove_file(fx.card.join("DCIM/101CANON/IMG_0103.JPG")).unwrap();
    assert_eq!(cat.verify_files().unwrap(), (4, 1));
    assert_eq!(cat.stats().unwrap().missing, 1);
}

#[test]
fn copy_import_organizes_by_date_verifies_and_never_touches_source() {
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("cat.pfcat")).unwrap();
    let lib = fx.root.join("Biblioteca");
    let src_file = fx.card.join("DCIM/100CANON/IMG_0002.JPG");
    let src_hash = paths::hash_file(&src_file).unwrap();
    let src_mtime = std::fs::metadata(&src_file).unwrap().modified().unwrap();

    let ev = cat
        .create_event("Meia Maratona", Some("2026-11-15"), "São Paulo")
        .unwrap();
    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Copy {
            dest_root: lib.clone(),
        },
        event_id: Some(ev.clone()),
        recursive: true,
        skip_duplicates: true,
    };
    let rep = run_import(&cat, &opts, 3, no_cancel(), |_| {}).unwrap();
    assert_eq!(rep.imported, 4, "{rep:?}");

    let copied = lib.join("2026/2026-11-15/IMG_0002.JPG");
    assert!(copied.is_file(), "organizado por data de captura");
    assert_eq!(paths::hash_file(&copied).unwrap(), src_hash);
    assert!(lib.join("2026/2026-11-16/IMG_0103.JPG").is_file());
    assert_eq!(
        std::fs::metadata(&src_file).unwrap().modified().unwrap(),
        src_mtime
    );
    assert!(src_file.is_file(), "origem preservada");

    let events = cat.list_events().unwrap();
    assert_eq!(events[0].photo_count, 4);
    let folders = cat.list_folders().unwrap();
    assert!(folders[0].managed);

    // destino dentro da origem é recusado
    let bad = ImportOptions {
        mode: ImportMode::Copy {
            dest_root: fx.card.join("dentro"),
        },
        ..opts.clone()
    };
    assert!(run_import(&cat, &bad, 2, no_cancel(), |_| {}).is_err());

    // segunda importação do mesmo cartão: tudo duplicado, nada copiado de novo
    let rep2 = run_import(&cat, &opts, 2, no_cancel(), |_| {}).unwrap();
    assert_eq!(rep2.imported, 0);
    assert_eq!(rep2.duplicates, 5);
    assert!(!lib.join("2026/2026-11-15/IMG_0002 (2).JPG").exists());
}

#[test]
fn catalog_survives_reopen_backup_and_integrity_check() {
    let fx = fixture();
    let path = fx.root.join("cat.pfcat");
    {
        let cat = Catalog::open(&path).unwrap();
        let opts = ImportOptions {
            source: fx.card.clone(),
            mode: ImportMode::Reference,
            event_id: None,
            recursive: false,
            skip_duplicates: true,
        };
        let rep = run_import(&cat, &opts, 1, no_cancel(), |_| {}).unwrap();
        assert_eq!(rep.imported, 1, "não recursivo: só o PNG da raiz");
        cat.set_setting("ui.theme", &serde_json::json!("dark"))
            .unwrap();
        assert_eq!(cat.export_profile_names().unwrap().len(), 4);
    }
    let cat = Catalog::open(&path).unwrap();
    assert_eq!(cat.stats().unwrap().photos, 1);
    assert_eq!(
        cat.get_setting("ui.theme").unwrap(),
        Some(serde_json::json!("dark"))
    );
    assert!(cat.integrity_check().unwrap().is_empty());

    let backups = fx.root.join("backups");
    let b = cat.backup_to(&backups, 2).unwrap();
    assert!(b.is_file());
    let restored = Catalog::open(&b).unwrap();
    assert_eq!(restored.stats().unwrap().photos, 1);
}

#[test]
fn cancelled_import_is_recorded_as_interrupted() {
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("cat.pfcat")).unwrap();
    let cancel = Arc::new(AtomicBool::new(true));
    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let rep = run_import(&cat, &opts, 2, cancel, |_| {}).unwrap();
    assert_eq!(rep.status, "interrupted");
    assert_eq!(rep.imported, 0);
}

#[test]
fn culling_marks_persist_and_filter() {
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("cull.pfcat")).unwrap();
    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    run_import(&cat, &opts, 2, no_cancel(), |_| {}).unwrap();
    let all = cat.list_photos(&PhotoQuery::default()).unwrap();
    assert_eq!(all.total, 4);
    let ids: Vec<String> = all.items.iter().map(|p| p.id.clone()).collect();

    assert_eq!(cat.set_flag(&ids[0..2], 1).unwrap(), 2);
    assert_eq!(
        cat.set_flag(&ids[0..1], 1).unwrap(),
        0,
        "sem mudança não conta"
    );
    assert_eq!(cat.set_flag(&ids[2..3], -1).unwrap(), 1);
    assert_eq!(cat.set_rating(&ids[0..1], 5).unwrap(), 1);
    assert!(cat.set_rating(&ids[0..1], 6).is_err());
    assert!(cat.set_flag(&ids[0..1], 2).is_err());

    let c = cat.cull_counts(&PhotoQuery::default()).unwrap();
    assert_eq!(
        (c.total, c.picked, c.rejected, c.unflagged, c.rated),
        (4, 2, 1, 1, 1)
    );

    let picked = cat
        .list_photos(&PhotoQuery {
            flag: Some(1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(picked.total, 2);
    let unrated = cat
        .list_photos(&PhotoQuery {
            unrated: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(unrated.total, 3);

    // sobrevive a reabrir o catálogo
    drop(cat);
    let cat = Catalog::open(&fx.root.join("cull.pfcat")).unwrap();
    let five = cat
        .list_photos(&PhotoQuery {
            min_rating: Some(5),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(five.items[0].id, ids[0]);
    assert_eq!(five.items[0].flag, 1);
}

#[test]
fn edits_are_versioned_and_presets_apply() {
    use pf_core::develop::{DevelopParams, rerender_previews};
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("dev.pfcat")).unwrap();
    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    run_import(&cat, &opts, 2, no_cancel(), |_| {}).unwrap();
    let all = cat.list_photos(&PhotoQuery::default()).unwrap();
    let ids: Vec<String> = all.items.iter().map(|p| p.id.clone()).collect();
    let originals: Vec<Vec<u8>> = all
        .items
        .iter()
        .map(|p| std::fs::read(&p.abs_path).unwrap())
        .collect();

    // Ajuste zerado em foto sem edição: nada a gravar.
    assert!(
        cat.save_edit(&ids[0..1], &DevelopParams::default(), "x")
            .unwrap()
            .is_empty()
    );

    let p1 = DevelopParams {
        exposure: 0.7,
        contrast: 20.0,
        ..Default::default()
    };
    assert_eq!(
        cat.save_edit(&ids[0..1], &p1, "Exposição").unwrap(),
        vec![(ids[0].clone(), 1)]
    );
    assert!(
        cat.save_edit(&ids[0..1], &p1, "igual").unwrap().is_empty(),
        "sem mudança"
    );
    let p2 = DevelopParams {
        exposure: -0.3,
        ..Default::default()
    };
    assert_eq!(cat.save_edit(&ids[0..1], &p2, "Exposição").unwrap()[0].1, 2);
    let hist = cat.edit_history(&ids[0]).unwrap();
    assert_eq!(
        hist.iter().map(|h| h.version).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!(cat.current_edit(&ids[0]).unwrap().unwrap().params, p2);
    // Restaurar a versão 1 cria a versão 3 (o histórico não é reescrito).
    assert_eq!(
        cat.save_edit(&ids[0..1], &hist[1].params, "Restaurado")
            .unwrap()[0]
            .1,
        3
    );
    assert!(cat.current_edit(&ids[1]).unwrap().is_none());

    // Preset aplicado a várias fotos.
    let preset = cat.create_preset("Noturno", "Esporte", &p1).unwrap();
    assert!(cat.create_preset("  ", "", &p1).is_err());
    assert_eq!(cat.list_presets().unwrap().len(), 1);
    let changed = cat
        .save_edit(
            &ids[1..4],
            &cat.preset(&preset.id).unwrap().params,
            "Preset Noturno",
        )
        .unwrap();
    assert_eq!(changed.len(), 3);

    // Prévias refeitas a partir da revelação, com caminho novo por versão.
    let errs = rerender_previews(&cat, &ids, 2, |_, _| {}).unwrap();
    assert!(errs.is_empty(), "{errs:?}");
    let after = cat.list_photos(&PhotoQuery::default()).unwrap();
    for p in &after.items {
        assert!(p.edit_version.is_some());
        let t = p.thumb_path.as_deref().unwrap();
        assert!(t.contains("-t-v"), "{t}");
        assert!(Path::new(t).is_file());
    }
    cat.delete_preset(&preset.id).unwrap();
    assert!(cat.list_presets().unwrap().is_empty());

    // Originais intactos.
    for (p, bytes) in all.items.iter().zip(&originals) {
        assert_eq!(&std::fs::read(&p.abs_path).unwrap(), bytes);
    }
}

#[test]
fn export_job_writes_files_resumes_and_skips_unchanged() {
    use pf_core::export::{ExportSettings, JobControl, Resize, RunOptions, run_export_job};
    let fx = fixture();
    let cat = Catalog::open(&fx.root.join("exp.pfcat")).unwrap();
    let opts = ImportOptions {
        source: fx.card.clone(),
        mode: ImportMode::Reference,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    run_import(&cat, &opts, 2, no_cancel(), |_| {}).unwrap();
    let ids: Vec<String> = cat
        .list_photos(&PhotoQuery::default())
        .unwrap()
        .items
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let settings = ExportSettings {
        quality: 85,
        resize: Some(Resize {
            mode: "long_edge".into(),
            pixels: 32,
        }),
        rename: "evento_{seq}".into(),
        ..Default::default()
    };
    let pid = cat.save_export_profile(None, "Teste", &settings).unwrap();
    assert!(
        cat.save_export_profile(None, "Teste", &settings).is_err(),
        "nome repetido"
    );
    let dest = fx.root.join("saida");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("evento_0001.jpg"), b"existente").unwrap();

    let run = |job: &str, skip: bool| {
        let ro = RunOptions {
            threads: 2,
            available_memory: 0,
            skip_unchanged: skip,
        };
        run_export_job(&cat, job, &ro, &JobControl::default(), |_| {}).unwrap()
    };
    let job = cat.create_export_job(&pid, &ids, &dest).unwrap();
    assert_eq!(run(&job, false), "completed");
    // Arquivo pré-existente intacto; a nova ganhou " (2)".
    assert_eq!(
        std::fs::read(dest.join("evento_0001.jpg")).unwrap(),
        b"existente"
    );
    let img = image::open(dest.join("evento_0001 (2).jpg")).unwrap();
    assert_eq!(img.width().max(img.height()), 32);
    for n in 2..=4 {
        assert!(dest.join(format!("evento_{n:04}.jpg")).is_file());
    }
    let jobs = cat.export_jobs(10).unwrap();
    assert_eq!(
        (jobs[0].done, jobs[0].failed, jobs[0].status.as_str()),
        (4, 0, "completed")
    );
    assert!(
        !std::fs::read_dir(&dest).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );

    // Mesmo pedido com "pular iguais": nada é refeito.
    let job2 = cat.create_export_job(&pid, &ids, &dest).unwrap();
    assert_eq!(run(&job2, true), "completed");
    let j2 = cat
        .export_jobs(10)
        .unwrap()
        .into_iter()
        .find(|j| j.id == job2)
        .unwrap();
    assert_eq!((j2.skipped, j2.done), (4, 0));

    // Pausa antes de começar e retomada.
    let job3 = cat
        .create_export_job(&pid, &ids[0..2], &fx.root.join("saida2"))
        .unwrap();
    let ctl = JobControl::default();
    ctl.pause.store(true, std::sync::atomic::Ordering::Relaxed);
    let ro = RunOptions {
        threads: 1,
        available_memory: 0,
        skip_unchanged: false,
    };
    assert_eq!(
        run_export_job(&cat, &job3, &ro, &ctl, |_| {}).unwrap(),
        "paused"
    );
    cat.resume_export_job(&job3).unwrap();
    assert_eq!(
        cat.next_queued_export().unwrap().as_deref(),
        Some(job3.as_str())
    );
    assert_eq!(run(&job3, false), "completed");
    assert_eq!(
        std::fs::read_dir(fx.root.join("saida2")).unwrap().count(),
        2
    );

    // Resolução, nitidez de saída e limite de tamanho.
    let small = cat
        .save_export_profile(
            None,
            "Pequeno",
            &ExportSettings {
                resize: Some(Resize {
                    mode: "long_edge".into(),
                    pixels: 600,
                }),
                allow_upscale: true,
                dpi: 300,
                sharpen: Some(pf_core::export::OutputSharpen::default()),
                max_kb: Some(12),
                rename: "pequeno_{seq}".into(),
                ..settings.clone()
            },
        )
        .unwrap();
    let job5 = cat
        .create_export_job(&small, &ids[0..1], &fx.root.join("saida3"))
        .unwrap();
    assert_eq!(run(&job5, false), "completed");
    let bytes = std::fs::read(fx.root.join("saida3").join("pequeno_0001.jpg")).unwrap();
    assert!(bytes.len() <= 12 * 1024, "{} bytes", bytes.len());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(fx.root.join("saida3").join("pequeno_0001.jpg"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }
    let j = bytes.windows(5).position(|w| w == b"JFIF\0").unwrap();
    assert_eq!(bytes[j + 7], 1, "unidade: polegadas");
    assert_eq!(u16::from_be_bytes([bytes[j + 8], bytes[j + 9]]), 300);
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!(img.width().max(img.height()), 600);

    // Perfil de marca d'água sem imagem configurada: o trabalho falha com mensagem clara.
    let wm = cat
        .save_export_profile(
            None,
            "Com marca",
            &ExportSettings {
                watermark: true,
                ..settings
            },
        )
        .unwrap();
    let job4 = cat.create_export_job(&wm, &ids[0..1], &dest).unwrap();
    let ro = RunOptions {
        threads: 1,
        available_memory: 0,
        skip_unchanged: false,
    };
    let err = run_export_job(&cat, &job4, &ro, &JobControl::default(), |_| {}).unwrap_err();
    assert!(err.to_string().contains("marca d'água"), "{err}");
    assert!(
        cat.delete_export_profile(
            &cat.export_profiles()
                .unwrap()
                .iter()
                .find(|p| p.builtin)
                .unwrap()
                .id
        )
        .is_err()
    );
}
