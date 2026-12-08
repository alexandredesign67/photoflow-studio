//! PhotoFlow Studio: núcleo sem interface.
//!
//! Tudo que é regra de negócio, arquivo, catálogo e (futuramente) processamento
//! de imagem vive aqui, para ser testado sem a UI e reutilizado por Windows e macOS.

pub mod catalog;
pub mod color;
pub mod detail;
pub mod develop;
pub mod error;
pub mod export;
pub mod formats;
pub mod hardware;
pub mod import;
pub mod jpeg;
pub mod metadata;
pub mod paths;
pub mod presets_io;
pub mod previews;
pub mod raw;

pub use catalog::Catalog;
pub use error::{Error, Result};

/// Instante atual em RFC 3339 (UTC).
pub(crate) fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}
