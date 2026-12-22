use std::io;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cancelado")]
    Cancelled,
    #[error("Falta el motor «{0}». Instálalo desde la pantalla Motores.")]
    EngineMissing(String),
    #[error("No se puede convertir de {from} a {to}")]
    NoRoute { from: String, to: String },
    #[error("Formato no reconocido: {0}")]
    UnknownFormat(String),
    #[error("{engine}: {detail}")]
    Engine { engine: String, detail: String },
    #[error("{0}")]
    Invalid(String),
    #[error("Error de archivo: {0}")]
    Io(#[from] io::Error),
}

impl Error {
    pub fn engine(engine: &str, detail: impl std::fmt::Display) -> Self {
        Error::Engine { engine: engine.into(), detail: detail.to_string() }
    }
}
