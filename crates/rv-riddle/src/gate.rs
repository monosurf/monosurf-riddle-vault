//! Start-Passwort („Tor“) und verschlüsselte Rätsel-Inhalte.
//!
//! Vor dem Rätsel fragt der Stick immer ein Passwort ab. Es darf leer sein.
//! Aus dem Passwort entsteht per Argon2id der Tor-Schlüssel. Damit sind verschlüsselt:
//! - die Rätselbilder (`assets/*.bin`),
//! - das Intro-Video,
//! - Intro-Text, Fragen und Hinweise (Manifest `intro/intro.bin`).
//!
//! Zusätzlich fließt der Tor-Schlüssel in den Rätsel-Slot ein: Wer alle Antworten kennt,
//! braucht trotzdem das Passwort. Der Notfall-Code öffnet den Tresor ohne Passwort.
//!
//! Grenze: Bei leerem Passwort kann jeder mit dem Startprogramm Bilder und Fragen sehen
//! (sonst könnte man das Rätsel nicht lösen). Auf dem Stick selbst sind sie trotzdem
//! nicht als Bild oder Video lesbar.

use crate::normalize::canonical_phrase;
use rv_core::crypto::{argon2id, random_array, sha256, SecretKey};
use rv_core::vault::{BlobOpener, BlobSealer, CHUNK_SIZE};
use rv_core::{Error, KdfParams};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// Dateiname des verschlüsselten Manifests im Ordner `intro/`.
pub const MANIFEST_FILE: &str = "intro.bin";
const MANIFEST_ID: &str = "manifest";

/// Öffentliche Parameter des Tors (stehen in den Rätseldaten und sind an den Rätsel-Slot gebunden).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatePublic {
    pub salt: String,
    pub kdf: KdfParams,
}

/// Argon2 für ein leeres Passwort: Härte bringt hier nichts, also kurz halten.
pub const KDF_EMPTY: KdfParams = KdfParams {
    m_kib: 19 * 1024,
    t: 2,
    p: 1,
};

/// Passwort vereinheitlichen: Leerraum außen weg, Unicode NFC (Umlaute aus Mac/Windows gleich).
fn normalize_password(pw: &str) -> String {
    pw.trim().nfc().collect()
}

/// Neues Tor für ein Passwort. Ein leeres Passwort bekommt leichte Parameter.
pub fn new_gate(password: &str) -> Result<(GatePublic, SecretKey), Error> {
    let kdf = if normalize_password(password).is_empty() {
        KDF_EMPTY
    } else {
        KdfParams::RIDDLE_DEFAULT
    };
    new_gate_with(password, kdf)
}

pub fn new_gate_with(password: &str, kdf: KdfParams) -> Result<(GatePublic, SecretKey), Error> {
    let salt: [u8; 16] = random_array();
    let public = GatePublic {
        salt: hex::encode(salt),
        kdf,
    };
    let key = gate_key(&public, password)?;
    Ok((public, key))
}

/// Tor-Schlüssel aus dem Passwort (ob er stimmt, zeigt erst [`open_manifest`]).
pub fn gate_key(public: &GatePublic, password: &str) -> Result<SecretKey, Error> {
    let salt = hex::decode(&public.salt).map_err(|e| Error::Format(e.to_string()))?;
    let k = public.kdf;
    argon2id(
        normalize_password(password).as_bytes(),
        &salt,
        k.m_kib,
        k.t,
        k.p,
    )
}

/// Anteil des Tors am Rätsel-Slot.
pub fn riddle_secret(gate: &SecretKey) -> SecretKey {
    gate.derive(b"rv/gate/riddle/v1")
}

fn asset_key(gate: &SecretKey, name: &str) -> SecretKey {
    gate.derive(format!("rv/gate/asset/v1/{name}").as_bytes())
}

/// Nur der Dateiname (keine Pfade), damit ein manipulierter Header nichts außerhalb liest.
pub fn asset_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or("")
}

/// Zufälliger Dateiname für eine verschlüsselte Datei.
pub fn random_asset_name() -> String {
    format!("{}.bin", hex::encode(random_array::<8>()))
}

/// Verschlüsselt eine Datei blockweise (für große Dateien wie das Video).
pub fn asset_sealer(gate: &SecretKey, name: &str) -> BlobSealer {
    let n = asset_name(name);
    BlobSealer::with_key(asset_key(gate, n), n)
}

pub fn asset_opener(gate: &SecretKey, name: &str) -> BlobOpener {
    let n = asset_name(name);
    BlobOpener::with_key(asset_key(gate, n), n)
}

/// Verschlüsselt eine Datei komplett im Speicher.
pub fn seal_bytes(gate: &SecretKey, name: &str, data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut s = asset_sealer(gate, name);
    let mut out = s.header_bytes();
    let mut chunks = data.chunks(CHUNK_SIZE).peekable();
    if chunks.peek().is_none() {
        out.extend(s.seal_chunk(&[], true)?);
    }
    while let Some(c) = chunks.next() {
        let last = chunks.peek().is_none();
        // Volle letzte Blöcke: danach kommt kein leerer Abschlussblock, `last` markiert ihn.
        out.extend(s.seal_chunk(c, last)?);
    }
    Ok(out)
}

/// Entschlüsselt eine komplette Datei. Falscher Schlüssel oder Manipulation → Fehler.
pub fn open_bytes(gate: &SecretKey, name: &str, data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut o = asset_opener(gate, name);
    if data.len() < BlobOpener::HEADER_LEN {
        return Err(Error::Decrypt);
    }
    let ctl = o.read_header(&data[..BlobOpener::HEADER_LEN])?;
    let body = &data[BlobOpener::HEADER_LEN..];
    let mut out = Vec::with_capacity(body.len());
    let mut off = 0usize;
    let mut n = 0u32;
    loop {
        let end = (off + ctl).min(body.len());
        let last = end >= body.len();
        out.extend(o.open_chunk(&body[off..end], n, last)?);
        if last {
            break;
        }
        off = end;
        n += 1;
    }
    Ok(out)
}

/// Name der Schlüsseldatei auf dem zweiten Stick.
pub const SECOND_FILE: &str = "riddle-vault-zweitschluessel.rvkey";

/// Zu zweit öffnen: wem welche Station gehört und ob ein zweiter Stick nötig ist.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TwoPerson {
    /// Je Station 1 oder 2
    pub owner: Vec<u8>,
    #[serde(default)]
    pub sticks: bool,
    /// Prüfwert der Schlüsseldatei (leer ohne zweiten Stick)
    #[serde(default)]
    pub check: String,
}

impl TwoPerson {
    /// Jede Person braucht in der ersten Ebene eine eigene Pflicht-Station, sonst käme eine
    /// allein hinein.
    pub fn validate(&self, level_ends: &[usize], optional: &[usize]) -> Result<(), String> {
        let n = level_ends.last().copied().unwrap_or(0);
        if self.owner.len() != n || self.owner.iter().any(|&p| p != 1 && p != 2) {
            return Err("Zu zweit: Jede Station braucht Person 1 oder Person 2.".into());
        }
        let first = level_ends.first().copied().unwrap_or(0);
        for person in [1, 2] {
            if !(0..first).any(|i| self.owner[i] == person && !optional.contains(&i)) {
                return Err(format!(
                    "Zu zweit: Person {person} braucht in der ersten Ebene eine Pflicht-Station."
                ));
            }
        }
        Ok(())
    }

    /// Tor-Schlüssel des Rätsels, wenn die Schlüsseldatei des zweiten Sticks dazugehört.
    pub fn riddle_gate(
        &self,
        gate: &SecretKey,
        second: Option<&[u8]>,
    ) -> Result<SecretKey, String> {
        if !self.sticks {
            return Ok(SecretKey(*gate.as_bytes()));
        }
        let secret = second.ok_or("Bitte die Schlüsseldatei vom zweiten Stick auswählen.")?;
        if second_check(secret) != self.check {
            return Err("Diese Schlüsseldatei gehört nicht zu diesem Stick.".into());
        }
        Ok(SecretKey(sha256(&[
            b"rv/second/v1",
            gate.as_bytes(),
            secret,
        ])))
    }
}

/// Prüfwert einer Schlüsseldatei.
pub fn second_check(secret: &[u8]) -> String {
    hex::encode(sha256(&[b"rv/second/check", secret]))
}

/// Verschlüsselte Inhalte: alles, was Fremde ohne Passwort nicht sehen sollen.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub text: String,
    /// Älteres Feld (ein Video). Neue Sticks nutzen `videos`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoRef>,
    /// Intro-Videos in Abspielreihenfolge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub videos: Vec<VideoRef>,
    /// Fragetext je Station (bei Bild-Stationen leer).
    #[serde(default)]
    pub questions: Vec<String>,
    /// Hinweis je Station.
    #[serde(default)]
    pub hints: Vec<String>,
    /// Bilder bei jedem Start in neuer Reihenfolge anzeigen (gegen Mitgucken).
    #[serde(default)]
    pub shuffle_images: bool,
    /// Start-Ausschnitt der Karte je Station (nur bei Orts-Stationen gesetzt).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<Option<MapView>>,
    /// Antworttexte je Station (nur bei Auswahlfragen gefüllt).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Vec<String>>,
    /// Namen der Orte je Station (nur bei Ortsrätseln; leer = ohne Namen)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place_labels: Vec<Vec<String>>,
    /// Wörter beim Zuordnen je Station (leer = Bild an dieser Stelle)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub match_words: Vec<MatchWords>,
    /// Aufgefüllter Stick: Anzahl der Blöcke im Datenordner (0 = nicht aufgefüllt)
    #[serde(default)]
    pub pool: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub two: Option<TwoPerson>,
}

/// Wörter einer Zuordnen-Station (links/rechts, "" = Bild)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MatchWords {
    pub left: Vec<String>,
    pub right: Vec<String>,
}

/// Kartenausschnitt beim Start einer Orts-Station.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MapView {
    pub lat: f64,
    pub lon: f64,
    pub zoom: u8,
}

impl Default for MapView {
    /// Mitteleuropa
    fn default() -> Self {
        MapView {
            lat: 51.0,
            lon: 10.0,
            zoom: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoRef {
    /// Dateiname der verschlüsselten Datei in `intro/`
    pub file: String,
    /// Ursprüngliche Endung (mp4, webm …) für den Medientyp
    pub ext: String,
}

impl Manifest {
    /// Alle Intro-Videos in Abspielreihenfolge.
    pub fn all_videos(&self) -> Vec<VideoRef> {
        let mut v: Vec<VideoRef> = self.video.iter().cloned().collect();
        v.extend(self.videos.iter().cloned());
        v
    }
}

pub fn seal_manifest(gate: &SecretKey, m: &Manifest) -> Result<Vec<u8>, Error> {
    let json = serde_json::to_vec(m).map_err(|e| Error::Format(e.to_string()))?;
    seal_bytes(gate, MANIFEST_ID, &json)
}

/// `Err(WrongKey)` bei falschem Passwort.
pub fn open_manifest(gate: &SecretKey, data: &[u8]) -> Result<Manifest, Error> {
    let json = open_bytes(gate, MANIFEST_ID, data).map_err(|e| match e {
        Error::Decrypt => Error::WrongKey,
        e => e,
    })?;
    serde_json::from_slice(&json).map_err(|e| Error::Format(e.to_string()))
}

/// Ob ein Passwort „leer“ ist (für Hinweise in der Oberfläche).
pub fn password_is_empty(pw: &str) -> bool {
    normalize_password(pw).is_empty()
}

/// Grobe Stärke eines Passworts in Bit (nur für die Anzeige).
pub fn password_bits(pw: &str) -> f64 {
    let p = normalize_password(pw);
    if p.is_empty() {
        return 0.0;
    }
    let (mut lower, mut upper, mut digit, mut other) = (false, false, false, false);
    for c in p.chars() {
        if c.is_lowercase() {
            lower = true
        } else if c.is_uppercase() {
            upper = true
        } else if c.is_ascii_digit() {
            digit = true
        } else {
            other = true
        }
    }
    let pool = [(lower, 26.0), (upper, 26.0), (digit, 10.0), (other, 20.0)]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| n)
        .sum::<f64>()
        .max(10.0);
    // Wörter aus Sätzen sind leichter zu raten als Zufallszeichen: pauschal halbieren.
    let words = canonical_phrase(&p)
        .split(' ')
        .filter(|w| w.len() > 2)
        .count();
    let raw = p.chars().count() as f64 * pool.log2();
    if words >= 1 && !digit && !other {
        raw * 0.5
    } else {
        raw * 0.75
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip_and_wrong_password() {
        let (g, k) = new_gate_with("Geheim", KdfParams::TEST).unwrap();
        let m = Manifest {
            text: "Hallo".into(),
            video: None,
            questions: vec!["Wo?".into()],
            hints: vec![String::new()],
            ..Manifest::default()
        };
        let ct = seal_manifest(&k, &m).unwrap();
        assert!(!String::from_utf8_lossy(&ct).contains("Hallo"));
        let k2 = gate_key(&g, "  Geheim ").unwrap();
        assert_eq!(open_manifest(&k2, &ct).unwrap().questions, vec!["Wo?"]);
        let bad = gate_key(&g, "geheim").unwrap();
        assert!(matches!(open_manifest(&bad, &ct), Err(Error::WrongKey)));
    }

    #[test]
    fn empty_password_works() {
        let (g, k) = new_gate_with("", KdfParams::TEST).unwrap();
        let ct = seal_manifest(&k, &Manifest::default()).unwrap();
        assert!(open_manifest(&gate_key(&g, "   ").unwrap(), &ct).is_ok());
        assert!(open_manifest(&gate_key(&g, "x").unwrap(), &ct).is_err());
    }

    #[test]
    fn assets_bound_to_name_and_multi_chunk() {
        let (_, k) = new_gate_with("pw", KdfParams::TEST).unwrap();
        for len in [0, 10, CHUNK_SIZE, CHUNK_SIZE + 5, 2 * CHUNK_SIZE] {
            let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let ct = seal_bytes(&k, "a.bin", &data).unwrap();
            assert_eq!(open_bytes(&k, "a.bin", &ct).unwrap(), data, "len {len}");
            assert!(open_bytes(&k, "b.bin", &ct).is_err());
        }
        // Pfadanteile werden ignoriert
        let ct = seal_bytes(&k, "x/../a.bin", b"hi").unwrap();
        assert_eq!(open_bytes(&k, "a.bin", &ct).unwrap(), b"hi");
    }

    #[test]
    fn two_person_rules_and_key_file() {
        let secret = [7u8; 32];
        let t = TwoPerson {
            owner: vec![1, 2, 2],
            sticks: true,
            check: second_check(&secret),
        };
        assert!(t.validate(&[3], &[]).is_ok());
        // Person 1 hätte nur eine Kann-Station
        assert!(t.validate(&[3], &[0]).is_err());
        // Person 2 fehlt in der ersten Ebene
        assert!(t.validate(&[1, 3], &[]).is_err());
        let gate = SecretKey::random();
        assert!(t.riddle_gate(&gate, None).is_err());
        assert!(t.riddle_gate(&gate, Some(&[8u8; 32])).is_err());
        let mixed = t.riddle_gate(&gate, Some(&secret)).unwrap();
        assert_ne!(mixed.as_bytes(), gate.as_bytes());
    }

    #[test]
    fn password_bits_grow() {
        assert_eq!(password_bits(""), 0.0);
        assert!(password_bits("hund") < password_bits("Hund-2019!x"));
    }
}
