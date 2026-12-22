use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("E/A-Fehler: {0}")]
    Io(#[from] std::io::Error),
    #[error("ungültiges Format: {0}")]
    Format(String),
    #[error("Entschlüsselung fehlgeschlagen (falscher Schlüssel oder manipulierte Daten)")]
    Decrypt,
    #[error("Schlüssel passt zu keinem Slot")]
    WrongKey,
    #[error("Pfad nicht gefunden: {0}")]
    NotFound(String),
    #[error("Pfad existiert bereits: {0}")]
    AlreadyExists(String),
    #[error("ungültiger Pfad: {0}")]
    InvalidPath(String),
    #[error("Kein Platz mehr in diesem Bereich")]
    NoSpace,
    #[error("ungültiger Notfall-Code")]
    InvalidRecoveryCode,
    #[error("Krypto-Parameter ungültig: {0}")]
    Params(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Format(e.to_string())
    }
}
