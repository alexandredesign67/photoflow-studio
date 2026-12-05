//! Benchmark de importação real (sem interface).
//!
//! Uso:
//!   cargo run --release -p pf-core --example import_bench -- <origem> <catalogo.pfcat> [--copy <destino>] [--threads N]
//!
//! Mede o tempo de ponta a ponta (varredura, leitura de cabeçalho/EXIF, hash BLAKE3,
//! cópia verificada no modo --copy e gravação no catálogo). Os números dependem do
//! disco de origem, do cache do sistema operacional e do hardware: rode no seu computador
//! com um cartão real antes de tirar conclusões.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pf_core::catalog::Catalog;
use pf_core::hardware;
use pf_core::import::{ImportMode, ImportOptions, run_import};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(source), Some(catalog)) = (args.next(), args.next()) else {
        eprintln!("uso: import_bench <origem> <catalogo.pfcat> [--copy <destino>] [--threads N]");
        std::process::exit(2);
    };
    let mut mode = ImportMode::Reference;
    let hw = hardware::detect();
    let mut threads = hw.suggested_import_threads;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--copy" => {
                mode = ImportMode::Copy {
                    dest_root: PathBuf::from(args.next().expect("destino")),
                }
            }
            "--threads" => {
                threads = args
                    .next()
                    .and_then(|t| t.parse().ok())
                    .expect("número de threads")
            }
            other => panic!("argumento desconhecido: {other}"),
        }
    }

    let cat = Catalog::open(&PathBuf::from(catalog)).expect("abrir catálogo");
    let opts = ImportOptions {
        source: source.into(),
        mode,
        event_id: None,
        recursive: true,
        skip_duplicates: true,
    };
    let report = run_import(
        &cat,
        &opts,
        threads,
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .expect("importação");

    let secs = report.duration_ms as f64 / 1000.0;
    println!(
        "CPU: {} ({} físicos / {} lógicos), threads: {}",
        hw.cpu_brand, hw.physical_cores, hw.logical_cores, report.threads
    );
    println!(
        "encontrados {} · importados {} · duplicatas {} · já no catálogo {} · não suportados {} · erros {}",
        report.files_found,
        report.imported,
        report.duplicates,
        report.already_in_catalog,
        report.unsupported,
        report.errors.len()
    );
    println!(
        "tempo: {:.2} s ({:.1} arquivos/s)",
        secs,
        report.files_found as f64 / secs.max(1e-3)
    );
    for e in report.errors.iter().take(10) {
        println!("  erro: {} — {}", e.path, e.message);
    }
}
