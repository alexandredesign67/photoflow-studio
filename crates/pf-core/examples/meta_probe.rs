//! Mostra os metadados básicos que o importador lê de cada arquivo.
//!   cargo run -p pf-core --example meta_probe -- <arquivo>...
fn main() {
    for a in std::env::args().skip(1) {
        let p = std::path::Path::new(&a);
        let f = pf_core::formats::sniff(p).ok().flatten();
        println!("{a}: {f:?}");
        if let Some(f) = f {
            println!("  {:?}", pf_core::metadata::read_basic(p, f));
        }
    }
}
