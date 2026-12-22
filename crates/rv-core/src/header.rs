//! Tresor-Header: öffentliche Parameter + Schlüssel-Slots.
//!
//! Jeder Slot enthält den Master-Key, verschlüsselt mit einem per Argon2id
//! abgeleiteten Schlüssel. Es gibt einen Rätsel-Slot und einen Notfall-Slot.
//! Die AAD bindet den Slot an Tresor-ID und Parameter; der Rätsel-Slot zusätzlich
//! an die öffentlichen Rätsel-Daten, damit diese nicht unbemerkt manipuliert werden.

use crate::crypto::{KEY_LEN, SecretKey, argon2id, open, random_array, seal, sha256};
use crate::{Error, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FORMAT: &str = "riddle-vault/1";
pub const HEADER_FILE: &str = "header.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotKind {
    Riddle,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    /// Speicher in KiB
    pub m_kib: u32,
    /// Iterationen
    pub t: u32,
    /// Parallelität
    pub p: u32,
}

impl KdfParams {
    /// Für den Notfall-Code (160 Bit Zufall – Härte ist hier zweitrangig).
    pub const RECOVERY: KdfParams = KdfParams {
        m_kib: 64 * 1024,
        t: 3,
        p: 1,
    };
    /// Standard für das Rätsel. Die Rätsel-Engine kann eigene Werte setzen.
    pub const RIDDLE_DEFAULT: KdfParams = KdfParams {
        m_kib: 256 * 1024,
        t: 3,
        p: 4,
    };
    /// Nur für Tests.
    pub const TEST: KdfParams = KdfParams {
        m_kib: 64,
        t: 1,
        p: 1,
    };

    fn validate(&self) -> Result<()> {
        // Untergrenze verhindert manipulierte, absichtlich schwache Header nicht
        // (Angreifer rechnet ohnehin offline), schützt aber vor Konfigurationsfehlern
        // und Speicher-Erschöpfung durch absurde Werte.
        if self.m_kib > 4 * 1024 * 1024 || self.t == 0 || self.t > 64 || self.p == 0 || self.p > 64
        {
            return Err(Error::Params(format!("{self:?}")));
        }
        Ok(())
    }

    fn to_bytes(self) -> [u8; 12] {
        let mut b = [0u8; 12];
        b[..4].copy_from_slice(&self.m_kib.to_le_bytes());
        b[4..8].copy_from_slice(&self.t.to_le_bytes());
        b[8..].copy_from_slice(&self.p.to_le_bytes());
        b
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slot {
    pub kind: SlotKind,
    pub kdf: KdfParams,
    #[serde(with = "b64")]
    pub salt: Vec<u8>,
    /// nonce || verschlüsselter Master-Key || tag
    #[serde(with = "b64")]
    pub wrapped: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Header {
    pub format: String,
    #[serde(with = "b64")]
    pub vault_id: Vec<u8>,
    pub slots: Vec<Slot>,
    /// Öffentliche Rätsel-Beschreibung (Stationen, Fragen, Bild-Dateinamen, Salts).
    /// Enthält nie Antworten. Wird von der Rätsel-Engine (rv-riddle) befüllt.
    #[serde(default)]
    pub riddle: serde_json::Value,
}

impl Default for Header {
    fn default() -> Self {
        Self::new()
    }
}

impl Header {
    pub fn new() -> Self {
        Header {
            format: FORMAT.to_string(),
            vault_id: random_array::<16>().to_vec(),
            slots: Vec::new(),
            riddle: serde_json::Value::Null,
        }
    }

    fn slot_aad(&self, kind: SlotKind, kdf: KdfParams, salt: &[u8]) -> [u8; 32] {
        let kind_b: &[u8] = match kind {
            SlotKind::Riddle => b"riddle",
            SlotKind::Recovery => b"recovery",
        };
        let riddle_hash = match kind {
            // serde_json gibt Objekte mit sortierten Schlüsseln aus (kein preserve_order),
            // daher ist die Serialisierung stabil.
            SlotKind::Riddle => sha256(&[serde_json::to_string(&self.riddle)
                .unwrap_or_default()
                .as_bytes()]),
            SlotKind::Recovery => [0u8; 32],
        };
        sha256(&[
            self.format.as_bytes(),
            &self.vault_id,
            kind_b,
            &kdf.to_bytes(),
            salt,
            &riddle_hash,
        ])
    }

    /// Fügt einen Slot hinzu bzw. ersetzt einen vorhandenen Slot gleicher Art.
    /// Achtung: Beim Rätsel-Slot muss `self.riddle` vorher final gesetzt sein.
    pub fn set_slot(
        &mut self,
        master: &SecretKey,
        kind: SlotKind,
        secret: &[u8],
        kdf: KdfParams,
    ) -> Result<()> {
        kdf.validate()?;
        let salt = random_array::<16>().to_vec();
        let wrap_key = argon2id(secret, &salt, kdf.m_kib, kdf.t, kdf.p)?;
        let aad = self.slot_aad(kind, kdf, &salt);
        let wrapped = seal(&wrap_key, master.as_bytes(), &aad);
        self.slots.retain(|s| s.kind != kind);
        self.slots.push(Slot {
            kind,
            kdf,
            salt,
            wrapped,
        });
        Ok(())
    }

    /// Slot mit bereits abgeleitetem Schlüssel setzen (mehrere Header mit gleichem Salt
    /// brauchen so nur eine Argon2-Berechnung).
    pub fn set_slot_with_key(
        &mut self,
        master: &SecretKey,
        kind: SlotKind,
        kdf: KdfParams,
        salt: &[u8],
        wrap_key: &SecretKey,
    ) -> Result<()> {
        kdf.validate()?;
        let aad = self.slot_aad(kind, kdf, salt);
        let wrapped = seal(wrap_key, master.as_bytes(), &aad);
        self.slots.retain(|s| s.kind != kind);
        self.slots.push(Slot {
            kind,
            kdf,
            salt: salt.to_vec(),
            wrapped,
        });
        Ok(())
    }

    /// Gegenstück zu [`Header::set_slot_with_key`].
    pub fn unlock_with_key(&self, kind: SlotKind, wrap_key: &SecretKey) -> Result<SecretKey> {
        let slot = self
            .slots
            .iter()
            .find(|s| s.kind == kind)
            .ok_or(Error::WrongKey)?;
        let aad = self.slot_aad(kind, slot.kdf, &slot.salt);
        let mut pt = open(wrap_key, &slot.wrapped, &aad).map_err(|_| Error::WrongKey)?;
        if pt.len() != KEY_LEN {
            return Err(Error::Format("Master-Key-Länge".into()));
        }
        let mut k = [0u8; KEY_LEN];
        k.copy_from_slice(&pt);
        zeroize::Zeroize::zeroize(&mut pt);
        Ok(SecretKey(k))
    }

    pub fn has_slot(&self, kind: SlotKind) -> bool {
        self.slots.iter().any(|s| s.kind == kind)
    }

    /// Versucht, mit einem Geheimnis den Master-Key aus dem Slot der Art `kind` zu holen.
    /// Kostet genau eine Argon2id-Berechnung.
    pub fn unlock(&self, kind: SlotKind, secret: &[u8]) -> Result<SecretKey> {
        let slot = self
            .slots
            .iter()
            .find(|s| s.kind == kind)
            .ok_or(Error::WrongKey)?;
        slot.kdf.validate()?;
        let wrap_key = argon2id(secret, &slot.salt, slot.kdf.m_kib, slot.kdf.t, slot.kdf.p)?;
        let aad = self.slot_aad(kind, slot.kdf, &slot.salt);
        let mut pt = open(&wrap_key, &slot.wrapped, &aad).map_err(|_| Error::WrongKey)?;
        if pt.len() != KEY_LEN {
            return Err(Error::Format("Master-Key-Länge".into()));
        }
        let mut k = [0u8; KEY_LEN];
        k.copy_from_slice(&pt);
        zeroize::Zeroize::zeroize(&mut pt);
        Ok(SecretKey(k))
    }

    pub fn load(vault_dir: &Path) -> Result<Header> {
        Header::from_json(&std::fs::read(vault_dir.join(HEADER_FILE))?)
    }

    /// Header aus dem Inhalt von `header.json`.
    pub fn from_json(data: &[u8]) -> Result<Header> {
        let h: Header = serde_json::from_slice(data)?;
        if h.format != FORMAT {
            return Err(Error::Format(format!("unbekanntes Format {}", h.format)));
        }
        if h.vault_id.len() != 16 {
            return Err(Error::Format("vault_id".into()));
        }
        Ok(h)
    }

    pub fn save(&self, vault_dir: &Path) -> Result<()> {
        crate::vault::atomic_write(&vault_dir.join(HEADER_FILE), &self.to_json()?)
    }

    /// Inhalt von `header.json`.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }
}

mod b64 {
    use super::*;
    use serde::{Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&B64.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        B64.decode(s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_unlock_independently() {
        let master = SecretKey::random();
        let mut h = Header::new();
        h.riddle = serde_json::json!({"stations": 3});
        h.set_slot(&master, SlotKind::Riddle, b"raetsel", KdfParams::TEST)
            .unwrap();
        h.set_slot(&master, SlotKind::Recovery, b"notfall", KdfParams::TEST)
            .unwrap();
        assert_eq!(
            h.unlock(SlotKind::Riddle, b"raetsel").unwrap().as_bytes(),
            master.as_bytes()
        );
        assert_eq!(
            h.unlock(SlotKind::Recovery, b"notfall").unwrap().as_bytes(),
            master.as_bytes()
        );
        assert!(matches!(
            h.unlock(SlotKind::Riddle, b"notfall"),
            Err(Error::WrongKey)
        ));
        assert!(matches!(
            h.unlock(SlotKind::Recovery, b"raetsel"),
            Err(Error::WrongKey)
        ));
    }

    #[test]
    fn riddle_tampering_breaks_riddle_slot_only() {
        let master = SecretKey::random();
        let mut h = Header::new();
        h.riddle = serde_json::json!({"q": "Wo waren wir?"});
        h.set_slot(&master, SlotKind::Riddle, b"r", KdfParams::TEST)
            .unwrap();
        h.set_slot(&master, SlotKind::Recovery, b"n", KdfParams::TEST)
            .unwrap();
        h.riddle = serde_json::json!({"q": "Manipuliert"});
        assert!(h.unlock(SlotKind::Riddle, b"r").is_err());
        assert!(h.unlock(SlotKind::Recovery, b"n").is_ok());
    }

    #[test]
    fn save_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let master = SecretKey::random();
        let mut h = Header::new();
        h.set_slot(&master, SlotKind::Recovery, b"n", KdfParams::TEST)
            .unwrap();
        h.save(dir.path()).unwrap();
        let h2 = Header::load(dir.path()).unwrap();
        assert_eq!(
            h2.unlock(SlotKind::Recovery, b"n").unwrap().as_bytes(),
            master.as_bytes()
        );
    }

    #[test]
    fn replacing_slot_keeps_one() {
        let master = SecretKey::random();
        let mut h = Header::new();
        h.set_slot(&master, SlotKind::Recovery, b"a", KdfParams::TEST)
            .unwrap();
        h.set_slot(&master, SlotKind::Recovery, b"b", KdfParams::TEST)
            .unwrap();
        assert_eq!(h.slots.len(), 1);
        assert!(h.unlock(SlotKind::Recovery, b"a").is_err());
        assert!(h.unlock(SlotKind::Recovery, b"b").is_ok());
    }
}
