//! riddle-vault Kern: Kryptografie, Schlüssel-Slots und verschlüsselter Datei-Container.
//!
//! Aufbau eines Tresors (Verzeichnis `vault/` auf dem Stick):
//! - `header.json`  öffentliche Parameter (Salts, Argon2-Parameter, Rätsel-Metadaten)
//!   und die verschlüsselten Schlüssel-Slots mit dem Master-Key.
//! - `index.bin`    verschlüsselter Verzeichnisbaum (Pfade, Größen, Blob-IDs).
//! - `data/<id>`    pro Datei ein verschlüsselter Blob (4-MiB-Blöcke, XChaCha20-Poly1305).

pub mod crypto;
pub mod error;
pub mod header;
pub mod pool;
pub mod recovery;
pub mod vault;

pub use error::{Error, Result};
pub use header::{Header, KdfParams, SlotKind};
pub use recovery::RecoveryCode;
pub use vault::{Entry, EntryKind, Vault};
