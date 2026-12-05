use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("erro de banco de dados: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("erro de E/S em {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("caminho inválido: {0}")]
    InvalidPath(String),
    #[error(
        "o catálogo foi criado por uma versão mais nova do PhotoFlow (esquema {found}, suportado {supported})"
    )]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("verificação de integridade falhou: {0}")]
    Integrity(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
