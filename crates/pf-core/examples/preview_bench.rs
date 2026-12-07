//! Gera as prévias que faltam num catálogo e mede o tempo.
//!   cargo run --release -p pf-core --example preview_bench -- <catalogo.pfcat> [--threads N]
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn main() {
    let mut args = std::env::args().skip(1);
    let cat = pf_core::Catalog::open(std::path::Path::new(&args.next().expect("catálogo")))
        .expect("abrir");
    let hw = pf_core::hardware::detect();
    let mut threads = hw.suggested_render_threads;
    if args.next().as_deref() == Some("--threads") {
        threads = args.next().and_then(|t| t.parse().ok()).expect("número");
    }
    let r =
        pf_core::previews::build_previews(&cat, threads, Arc::new(AtomicBool::new(false)), |_| {})
            .expect("prévias");
    println!(
        "threads {threads}: {} prévias em {:.2} s, {} erros",
        r.generated,
        r.duration_ms as f64 / 1000.0,
        r.errors.len()
    );
    for (p, m) in r.errors.iter().take(5) {
        println!("  {p}: {m}");
    }
}
