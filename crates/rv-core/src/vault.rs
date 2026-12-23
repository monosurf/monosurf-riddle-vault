//! Verschlüsselter Datei-Container.
//!
//! - Index (Verzeichnisbaum) liegt verschlüsselt in `index.bin`.
//! - Jede Datei ist ein Blob in `data/<id>`, eigener Schlüssel per HKDF(Master, id).
//! - Blob-Format: `RVB1` | nonce_prefix(19) | chunk_size(u32 LE) | Blöcke.
//!   Jeder Block: XChaCha20-Poly1305, Nonce = prefix || Zähler(u32 BE) || Letzter-Block-Flag.
//!   Damit sind Vertauschen, Abschneiden und Anhängen von Blöcken erkennbar.

use crate::crypto::{
    NONCE_LEN, SecretKey, TAG_LEN, open, open_with_nonce, random_array, seal, seal_with_nonce,
};
use crate::header::{Header, KdfParams, SlotKind};
use crate::recovery::RecoveryCode;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const INDEX_FILE: &str = "index.bin";
pub const DATA_DIR: &str = "data";
pub const CHUNK_SIZE: usize = 4 * 1024 * 1024;
/// `index.bin` wird auf Vielfache davon aufgefüllt, damit die Größe nicht verrät,
/// wie viel in einem Tresor liegt.
const INDEX_BUCKET: usize = 32 * 1024;
const BLOB_MAGIC: &[u8; 4] = b"RVB1";
const PREFIX_LEN: usize = 19;
const BLOB_HEADER_LEN: usize = 4 + PREFIX_LEN + 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub kind: EntryKind,
    /// Klartextgröße in Byte (0 bei Ordnern)
    pub size: u64,
    /// Änderungszeit, Unix-Sekunden
    pub modified: u64,
    /// Blob-ID (nur Dateien)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    /// Belegte Blöcke (nur aufgefüllte Sticks)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Vec<u32>>,
}

/// Kontingent eines Bereichs auf einem aufgefüllten Stick.
#[derive(Debug, Serialize, Deserialize)]
struct Quota {
    /// Blöcke auf dem ganzen Stick
    total: u32,
    /// Bitfeld der eigenen Blöcke als Hex: immer gleich lang, egal wie groß das Kontingent ist.
    own: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    /// Normalisierte Pfade (`/a/b.txt`) → Eintrag. Die Wurzel `/` ist implizit.
    entries: BTreeMap<String, Entry>,
    /// Verborgene Ebenen: 0 = Scheintresor, 1.. = Ebene (verschlüsselt mit dem Index).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rank: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pool: Option<Quota>,
    /// Zusatzdaten fester Länge (Schein-Rätsel). Neue Sticks haben sie in jedem Tresor, auch leer,
    /// damit die Größe von `index.bin` nichts verrät.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra: Option<String>,
}

/// Eine Datei auf einem aufgefüllten Stick: beim Schreiben die freien Blöcke, beim Lesen
/// die belegten.
pub struct PoolFile {
    id: String,
    key: SecretKey,
    pub slots: Vec<u32>,
}

impl PoolFile {
    /// Verschlüsselt Block `i` der Datei. Ergebnis: (Blocknummer, Dateiinhalt).
    pub fn seal(&self, pool: &SecretKey, i: usize, pt: &[u8]) -> Result<(u32, Vec<u8>)> {
        let n = *self.slots.get(i).ok_or(Error::NoSpace)?;
        Ok((n, crate::pool::seal_block(pool, n, &self.key, i, pt)?))
    }

    /// Entschlüsselt Block `i`; `size` = Größe der ganzen Datei.
    pub fn open(&self, pool: &SecretKey, i: usize, data: &[u8], size: u64) -> Result<Vec<u8>> {
        let n = *self.slots.get(i).ok_or(Error::Decrypt)?;
        let len = size
            .saturating_sub((i * crate::pool::BLOCK) as u64)
            .min(crate::pool::BLOCK as u64) as usize;
        crate::pool::open_block(pool, n, &self.key, i, data, len)
    }
}

pub struct Vault {
    dir: PathBuf,
    /// Ordner der Blobs; bei verborgenen Ebenen teilen sich alle Tresore einen.
    data: PathBuf,
    core: VaultCore,
    /// Gesetzt bei aufgefüllten Sticks.
    pool: Option<SecretKey>,
}

#[cfg(target_arch = "wasm32")]
fn now() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Schreibt eine Datei atomar (temporäre Datei + Umbenennen).
pub(crate) fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Normalisiert einen Pfad im Tresor: `/` als Trenner, keine leeren, `.` oder `..` Teile.
pub fn normalize(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" => continue,
            "." | ".." => return Err(Error::InvalidPath(path.into())),
            _ if p.chars().any(|c| c.is_control()) => return Err(Error::InvalidPath(path.into())),
            _ => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

fn parent_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// Speicherunabhängiger Kern eines Tresors: Header, Master-Key und Verzeichnisbaum.
/// Die Datei-Version [`Vault`] und die Browser-Version bauen darauf auf.
pub struct VaultCore {
    header: Header,
    master: SecretKey,
    index: Index,
}

impl VaultCore {
    /// Neuer, leerer Kern. Der Header muss einen Slot für `master` enthalten.
    pub fn new(header: Header, master: SecretKey) -> Result<VaultCore> {
        if header.slots.is_empty() {
            return Err(Error::Format("Header ohne Schlüssel-Slot".into()));
        }
        Ok(VaultCore {
            header,
            master,
            index: Index::default(),
        })
    }

    /// Kern aus einem gespeicherten (verschlüsselten) `index.bin`.
    pub fn open(header: Header, master: SecretKey, index_bin: &[u8]) -> Result<VaultCore> {
        let mut c = VaultCore {
            header,
            master,
            index: Index::default(),
        };
        let pt = open(&c.index_key(), index_bin, &c.header.vault_id)?;
        c.index = serde_json::from_slice(&pt)?;
        Ok(c)
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn set_header(&mut self, h: Header) {
        self.header = h;
    }

    pub fn rank(&self) -> Option<u8> {
        self.index.rank
    }

    pub fn set_rank(&mut self, rank: Option<u8>) {
        self.index.rank = rank;
    }

    pub fn extra(&self) -> Option<&str> {
        self.index.extra.as_deref()
    }

    pub fn set_extra(&mut self, extra: String) {
        self.index.extra = Some(extra);
    }

    /// Legt das Kontingent fest. `own` leer = kein eigener Block (unbenutzter Platz).
    pub fn set_quota(&mut self, total: u32, own: &[u32]) {
        let mut bits = vec![0u8; (total as usize).div_ceil(8)];
        for &n in own.iter().filter(|&&n| n < total) {
            bits[n as usize / 8] |= 1 << (n % 8);
        }
        self.index.pool = Some(Quota {
            total,
            own: hex::encode(bits),
        });
    }

    /// Anzahl aller Blöcke, falls der Stick aufgefüllt ist.
    pub fn pool_total(&self) -> Option<u32> {
        self.index.pool.as_ref().map(|q| q.total)
    }

    /// Eigene Blöcke, die keine Datei belegt.
    pub fn free_slots(&self) -> Vec<u32> {
        let Some(q) = &self.index.pool else {
            return Vec::new();
        };
        let bits = hex::decode(&q.own).unwrap_or_default();
        let used: std::collections::HashSet<u32> = self
            .index
            .entries
            .values()
            .filter_map(|e| e.slots.as_ref())
            .flatten()
            .copied()
            .collect();
        (0..q.total)
            .filter(|&n| {
                bits.get(n as usize / 8)
                    .is_some_and(|b| b & (1 << (n % 8)) != 0)
                    && !used.contains(&n)
            })
            .collect()
    }

    fn check_target(&self, p: &str) -> Result<()> {
        if p == "/" {
            return Err(Error::InvalidPath(p.into()));
        }
        self.ensure_parent_dir(p)?;
        if self
            .index
            .entries
            .get(p)
            .is_some_and(|e| e.kind == EntryKind::Dir)
        {
            return Err(Error::AlreadyExists(p.into()));
        }
        Ok(())
    }

    /// Beginnt eine Datei auf einem aufgefüllten Stick. Danach mit [`PoolFile::seal`] Blöcke
    /// schreiben und mit [`VaultCore::pool_commit`] eintragen.
    pub fn pool_begin(&self, path: &str) -> Result<PoolFile> {
        self.check_target(&normalize(path)?)?;
        let id = hex::encode(random_array::<16>());
        Ok(PoolFile {
            key: self.blob_key(&id),
            slots: self.free_slots(),
            id,
        })
    }

    pub fn pool_commit(&mut self, path: &str, file: PoolFile, size: u64) -> Result<()> {
        let p = normalize(path)?;
        self.check_target(&p)?;
        let mut slots = file.slots;
        let n = crate::pool::blocks_for(size) as usize;
        if n > slots.len() {
            return Err(Error::NoSpace);
        }
        slots.truncate(n);
        self.index.entries.insert(
            p,
            Entry {
                kind: EntryKind::File,
                size,
                modified: now(),
                blob: Some(file.id),
                slots: Some(slots),
            },
        );
        Ok(())
    }

    /// Zum Lesen: Blöcke und Größe einer Datei.
    pub fn pool_open(&self, path: &str) -> Result<(PoolFile, u64)> {
        let e = self.stat(path)?;
        match (e.kind, e.blob, e.slots) {
            (EntryKind::File, Some(id), Some(slots)) => Ok((
                PoolFile {
                    key: self.blob_key(&id),
                    slots,
                    id,
                },
                e.size,
            )),
            _ => Err(Error::InvalidPath(path.into())),
        }
    }

    pub fn master(&self) -> &SecretKey {
        &self.master
    }

    fn index_key(&self) -> SecretKey {
        self.master.derive(b"rv/index/v1")
    }

    /// Verschlüsselter Index, so wie er in `index.bin` steht.
    pub fn index_bin(&self) -> Result<Vec<u8>> {
        let mut pt = serde_json::to_vec(&self.index)?;
        // Leerzeichen am Ende ignoriert der JSON-Leser.
        pt.resize(pt.len().div_ceil(INDEX_BUCKET) * INDEX_BUCKET, b' ');
        Ok(seal(&self.index_key(), &pt, &self.header.vault_id))
    }

    pub fn stat(&self, path: &str) -> Result<Entry> {
        let p = normalize(path)?;
        if p == "/" {
            return Ok(Entry {
                kind: EntryKind::Dir,
                size: 0,
                modified: 0,
                blob: None,
                slots: None,
            });
        }
        self.index
            .entries
            .get(&p)
            .cloned()
            .ok_or(Error::NotFound(p))
    }

    pub fn exists(&self, path: &str) -> bool {
        self.stat(path).is_ok()
    }

    /// Direkte Kinder eines Ordners: (Name, Eintrag), Ordner zuerst, dann alphabetisch.
    pub fn list(&self, dir: &str) -> Result<Vec<(String, Entry)>> {
        let d = normalize(dir)?;
        if self.stat(&d)?.kind != EntryKind::Dir {
            return Err(Error::InvalidPath(d));
        }
        let mut out: Vec<(String, Entry)> = self
            .index
            .entries
            .iter()
            .filter(|(p, _)| parent_of(p) == d)
            .map(|(p, e)| (name_of(p).to_string(), e.clone()))
            .collect();
        out.sort_by(|a, b| {
            (a.1.kind != EntryKind::Dir, a.0.to_lowercase())
                .cmp(&(b.1.kind != EntryKind::Dir, b.0.to_lowercase()))
        });
        Ok(out)
    }

    /// Gesamtgröße aller Dateien in Byte.
    pub fn total_size(&self) -> u64 {
        self.index.entries.values().map(|e| e.size).sum()
    }

    /// Alle Blob-IDs, die der Index verwendet.
    pub fn live_blobs(&self) -> Vec<String> {
        self.index
            .entries
            .values()
            .filter_map(|e| e.blob.clone())
            .collect()
    }

    fn ensure_parent_dir(&self, p: &str) -> Result<()> {
        let parent = parent_of(p);
        match self.stat(parent) {
            Ok(e) if e.kind == EntryKind::Dir => Ok(()),
            Ok(_) => Err(Error::InvalidPath(parent.into())),
            Err(_) => Err(Error::NotFound(parent.into())),
        }
    }

    /// Legt einen Ordner an (inkl. fehlender Elternordner). `true`, wenn sich der Index geändert hat.
    pub fn mkdir(&mut self, path: &str) -> Result<bool> {
        let p = normalize(path)?;
        if p == "/" {
            return Ok(false);
        }
        let mut cur = String::new();
        let mut changed = false;
        for part in p[1..].split('/') {
            cur.push('/');
            cur.push_str(part);
            match self.index.entries.get(&cur) {
                Some(e) if e.kind == EntryKind::Dir => {}
                Some(_) => return Err(Error::AlreadyExists(cur)),
                None => {
                    self.index.entries.insert(
                        cur.clone(),
                        Entry {
                            kind: EntryKind::Dir,
                            size: 0,
                            modified: now(),
                            blob: None,
                            slots: None,
                        },
                    );
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    fn blob_key(&self, id: &str) -> SecretKey {
        self.master.derive(format!("rv/blob/v1/{id}").as_bytes())
    }

    /// Prüft, ob `path` als Datei geschrieben werden darf, und bereitet einen neuen Blob vor.
    /// Danach die Blöcke mit [`BlobSealer`] verschlüsseln und mit [`VaultCore::commit_file`] eintragen.
    pub fn begin_file(&self, path: &str) -> Result<BlobSealer> {
        let p = normalize(path)?;
        if p == "/" {
            return Err(Error::InvalidPath(p));
        }
        self.ensure_parent_dir(&p)?;
        if let Some(e) = self.index.entries.get(&p) {
            if e.kind == EntryKind::Dir {
                return Err(Error::AlreadyExists(p));
            }
        }
        let id = hex::encode(random_array::<16>());
        Ok(BlobSealer {
            key: self.blob_key(&id),
            prefix: random_array(),
            counter: 0,
            done: false,
            id,
        })
    }

    /// Trägt einen fertig geschriebenen Blob als Datei ein. Gibt die ID des ersetzten Blobs zurück.
    pub fn commit_file(
        &mut self,
        path: &str,
        blob: &BlobSealer,
        size: u64,
    ) -> Result<Option<String>> {
        if !blob.done {
            return Err(Error::Format("Blob nicht abgeschlossen".into()));
        }
        let p = normalize(path)?;
        self.ensure_parent_dir(&p)?;
        let old = match self.index.entries.get(&p) {
            Some(e) if e.kind == EntryKind::Dir => return Err(Error::AlreadyExists(p)),
            Some(e) => e.blob.clone(),
            None => None,
        };
        self.index.entries.insert(
            p,
            Entry {
                kind: EntryKind::File,
                size,
                modified: now(),
                blob: Some(blob.id.clone()),
                slots: None,
            },
        );
        Ok(old)
    }

    /// Zum Lesen einer Datei: Blob-ID, Klartextgröße und Entschlüssler.
    pub fn open_file(&self, path: &str) -> Result<(String, u64, BlobOpener)> {
        let e = self.stat(path)?;
        match (e.kind, e.blob) {
            (EntryKind::File, Some(id)) => Ok((
                id.clone(),
                e.size,
                BlobOpener {
                    key: self.blob_key(&id),
                    id,
                    prefix: None,
                    chunk: 0,
                },
            )),
            _ => Err(Error::InvalidPath(path.into())),
        }
    }

    /// Entfernt Datei oder Ordner samt Inhalt aus dem Index. Gibt die freien Blob-IDs zurück.
    pub fn remove(&mut self, path: &str) -> Result<Vec<String>> {
        let p = normalize(path)?;
        if p == "/" {
            return Err(Error::InvalidPath(p));
        }
        self.stat(&p)?;
        let prefix = format!("{p}/");
        let doomed: Vec<String> = self
            .index
            .entries
            .keys()
            .filter(|k| **k == p || k.starts_with(&prefix))
            .cloned()
            .collect();
        let mut blobs = Vec::new();
        for k in doomed {
            // Auf aufgefüllten Sticks werden nur die Blöcke frei, keine Datei gelöscht.
            if let Some(e) = self.index.entries.remove(&k) {
                if let (Some(b), None) = (e.blob, e.slots) {
                    blobs.push(b);
                }
            }
        }
        Ok(blobs)
    }

    /// Benennt um / verschiebt eine Datei oder einen Ordner.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let f = normalize(from)?;
        let t = normalize(to)?;
        if f == "/" || t == "/" {
            return Err(Error::InvalidPath(f));
        }
        self.stat(&f)?;
        if self.exists(&t) {
            return Err(Error::AlreadyExists(t));
        }
        if t.starts_with(&format!("{f}/")) {
            return Err(Error::InvalidPath(t));
        }
        self.ensure_parent_dir(&t)?;
        let prefix = format!("{f}/");
        let moving: Vec<String> = self
            .index
            .entries
            .keys()
            .filter(|k| **k == f || k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in moving {
            let e = self.index.entries.remove(&k).unwrap();
            let nk = format!("{t}{}", &k[f.len()..]);
            self.index.entries.insert(nk, e);
        }
        Ok(())
    }
}

/// Verschlüsselt einen Blob blockweise (je höchstens [`CHUNK_SIZE`] Byte Klartext).
pub struct BlobSealer {
    key: SecretKey,
    id: String,
    prefix: [u8; PREFIX_LEN],
    counter: u32,
    done: bool,
}

impl BlobSealer {
    /// Blob mit eigenem Schlüssel (außerhalb eines Tresors, z. B. für Rätselbilder).
    /// `id` geht als AAD ein: Ein Blob lässt sich nicht unter anderem Namen unterschieben.
    pub fn with_key(key: SecretKey, id: &str) -> BlobSealer {
        BlobSealer {
            key,
            id: id.to_string(),
            prefix: random_array(),
            counter: 0,
            done: false,
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Kopf des Blobs (vor dem ersten Block zu schreiben).
    pub fn header_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(BLOB_HEADER_LEN);
        v.extend_from_slice(BLOB_MAGIC);
        v.extend_from_slice(&self.prefix);
        v.extend_from_slice(&(CHUNK_SIZE as u32).to_le_bytes());
        v
    }

    /// Verschlüsselt den nächsten Block. Alle Blöcke außer dem letzten müssen genau
    /// [`CHUNK_SIZE`] Byte haben; der letzte darf kürzer (auch leer) sein.
    pub fn seal_chunk(&mut self, pt: &[u8], last: bool) -> Result<Vec<u8>> {
        if self.done {
            return Err(Error::Format("Blob bereits abgeschlossen".into()));
        }
        if pt.len() > CHUNK_SIZE || (!last && pt.len() != CHUNK_SIZE) {
            return Err(Error::Format("Blockgröße".into()));
        }
        let nonce = chunk_nonce(&self.prefix, self.counter, last);
        let ct = seal_with_nonce(&self.key, &nonce, pt, &id_aad(&self.id));
        if last {
            self.done = true;
        } else {
            self.counter = self
                .counter
                .checked_add(1)
                .ok_or(Error::Format("Datei zu groß".into()))?;
        }
        Ok(ct)
    }
}

/// Entschlüsselt einen Blob blockweise.
pub struct BlobOpener {
    key: SecretKey,
    id: String,
    prefix: Option<[u8; PREFIX_LEN]>,
    chunk: usize,
}

impl BlobOpener {
    pub const HEADER_LEN: usize = BLOB_HEADER_LEN;

    /// Gegenstück zu [`BlobSealer::with_key`].
    pub fn with_key(key: SecretKey, id: &str) -> BlobOpener {
        BlobOpener {
            key,
            id: id.to_string(),
            prefix: None,
            chunk: 0,
        }
    }

    /// Liest den Blob-Kopf. Gibt die Länge eines vollen verschlüsselten Blocks zurück.
    pub fn read_header(&mut self, hdr: &[u8]) -> Result<usize> {
        if hdr.len() != BLOB_HEADER_LEN {
            return Err(Error::Decrypt);
        }
        if &hdr[..4] != BLOB_MAGIC {
            return Err(Error::Format("Blob-Kennung".into()));
        }
        let prefix: [u8; PREFIX_LEN] = hdr[4..4 + PREFIX_LEN].try_into().unwrap();
        let chunk = u32::from_le_bytes(hdr[4 + PREFIX_LEN..].try_into().unwrap()) as usize;
        if chunk == 0 || chunk > 64 * 1024 * 1024 {
            return Err(Error::Format("Blockgröße".into()));
        }
        self.prefix = Some(prefix);
        self.chunk = chunk;
        Ok(chunk + TAG_LEN)
    }

    /// Entschlüsselt Block Nummer `counter` (0-basiert).
    pub fn open_chunk(&self, ct: &[u8], counter: u32, last: bool) -> Result<Vec<u8>> {
        let prefix = self.prefix.as_ref().ok_or(Error::Decrypt)?;
        let nonce = chunk_nonce(prefix, counter, last);
        open_with_nonce(&self.key, &nonce, ct, &id_aad(&self.id))
    }
}

impl Vault {
    // ---------- Anlegen / Öffnen ----------

    /// Legt einen neuen, leeren Tresor in `dir` an. Der Header muss bereits
    /// mindestens einen Slot für `master` enthalten.
    pub fn create(dir: &Path, header: Header, master: SecretKey) -> Result<Vault> {
        let core = VaultCore::new(header, master)?;
        if dir.join(crate::header::HEADER_FILE).exists() {
            return Err(Error::AlreadyExists(dir.display().to_string()));
        }
        let data = dir.join(DATA_DIR);
        Vault::create_at(dir, data, core)
    }

    /// Wie [`Vault::create`], Blobs in einem gemeinsamen Ordner (verborgene Ebenen).
    pub fn create_shared(
        dir: &Path,
        data: &Path,
        header: Header,
        master: SecretKey,
        rank: Option<u8>,
        extra: Option<String>,
    ) -> Result<Vault> {
        let mut core = VaultCore::new(header, master)?;
        core.set_rank(rank);
        if let Some(e) = extra {
            core.set_extra(e);
        }
        if dir.join(crate::header::HEADER_FILE).exists() {
            return Err(Error::AlreadyExists(dir.display().to_string()));
        }
        Vault::create_at(dir, data.to_path_buf(), core)
    }

    fn create_at(dir: &Path, data: PathBuf, core: VaultCore) -> Result<Vault> {
        fs::create_dir_all(dir)?;
        fs::create_dir_all(&data)?;
        core.header().save(dir)?;
        let v = Vault {
            dir: dir.to_path_buf(),
            data,
            core,
            pool: None,
        };
        v.save_index()?;
        Ok(v)
    }

    /// Bequemer Weg für Tests/CLI: neuer Tresor nur mit Notfall-Code.
    pub fn create_with_recovery(dir: &Path, kdf: KdfParams) -> Result<(Vault, RecoveryCode)> {
        let master = SecretKey::random();
        let code = RecoveryCode::generate();
        let mut h = Header::new();
        h.set_slot(&master, SlotKind::Recovery, code.secret(), kdf)?;
        Ok((Vault::create(dir, h, master)?, code))
    }

    /// Öffnet einen Tresor mit bereits entschlüsseltem Master-Key.
    pub fn open(dir: &Path, header: Header, master: SecretKey) -> Result<Vault> {
        Vault::open_shared(dir, &dir.join(DATA_DIR), header, master)
    }

    /// Wie [`Vault::open`] mit gemeinsamem Blob-Ordner.
    pub fn open_shared(
        dir: &Path,
        data: &Path,
        header: Header,
        master: SecretKey,
    ) -> Result<Vault> {
        Vault::open_pooled(dir, data, header, master, None)
    }

    /// Wie [`Vault::open_shared`]; `pool` = Pool-Schlüssel eines aufgefüllten Sticks.
    pub fn open_pooled(
        dir: &Path,
        data: &Path,
        header: Header,
        master: SecretKey,
        pool: Option<SecretKey>,
    ) -> Result<Vault> {
        let mut index = fs::read(dir.join(INDEX_FILE))?;
        if let Some(k) = &pool {
            index = crate::pool::unwrap_index(k, &index)?;
        }
        Ok(Vault {
            dir: dir.to_path_buf(),
            data: data.to_path_buf(),
            core: VaultCore::open(header, master, &index)?,
            pool,
        })
    }

    /// Macht aus einem neuen Tresor einen Bereich eines aufgefüllten Sticks.
    pub fn make_pooled(&mut self, pool: SecretKey, total: u32, own: &[u32]) -> Result<()> {
        self.core.set_quota(total, own);
        self.pool = Some(pool);
        self.save_index()
    }

    /// Eigene Blöcke ohne Inhalt (aufgefüllte Sticks).
    pub fn free_slots(&self) -> Vec<u32> {
        self.core.free_slots()
    }

    /// Freier Platz im Kontingent in Byte (`None` = Stick nicht aufgefüllt).
    pub fn free_bytes(&self) -> Option<u64> {
        self.core
            .pool_total()
            .map(|_| self.core.free_slots().len() as u64 * crate::pool::BLOCK as u64)
    }

    pub fn rank(&self) -> Option<u8> {
        self.core.rank()
    }

    pub fn extra(&self) -> Option<&str> {
        self.core.extra()
    }

    pub fn open_with_recovery(dir: &Path, code: &RecoveryCode) -> Result<Vault> {
        let h = Header::load(dir)?;
        let master = h.unlock(SlotKind::Recovery, code.secret())?;
        Vault::open(dir, h, master)
    }

    pub fn header(&self) -> &Header {
        self.core.header()
    }

    /// Ändert den Header (z. B. neues Rätsel) und speichert ihn.
    pub fn update_header(
        &mut self,
        f: impl FnOnce(&mut Header, &SecretKey) -> Result<()>,
    ) -> Result<()> {
        let mut h = self.core.header().clone();
        f(&mut h, self.core.master())?;
        h.save(&self.dir)?;
        self.core.set_header(h);
        Ok(())
    }

    fn save_index(&self) -> Result<()> {
        let path = self.dir.join(INDEX_FILE);
        match &self.pool {
            None => atomic_write(&path, &self.core.index_bin()?),
            Some(k) => {
                atomic_write(&path, &crate::pool::wrap_index(k, &self.core.index_bin()?))?;
                fix_mtime(&path);
                Ok(())
            }
        }
    }

    // ---------- Abfragen ----------

    pub fn stat(&self, path: &str) -> Result<Entry> {
        self.core.stat(path)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.core.exists(path)
    }

    /// Direkte Kinder eines Ordners: (Name, Eintrag), Ordner zuerst, dann alphabetisch.
    pub fn list(&self, dir: &str) -> Result<Vec<(String, Entry)>> {
        self.core.list(dir)
    }

    /// Gesamtgröße aller Dateien in Byte.
    pub fn total_size(&self) -> u64 {
        self.core.total_size()
    }

    // ---------- Ändern ----------

    /// Legt einen Ordner an (inkl. fehlender Elternordner).
    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        if self.core.mkdir(path)? {
            self.save_index()?;
        }
        Ok(())
    }

    fn blob_path(&self, id: &str) -> PathBuf {
        self.data.join(id)
    }

    /// Schreibt Daten aus `reader` als Datei `path`. Eine vorhandene Datei wird ersetzt.
    /// `progress` erhält die bisher geschriebenen Klartext-Bytes.
    pub fn write_from(
        &mut self,
        path: &str,
        reader: &mut dyn Read,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        if let Some(pool) = self.pool.clone() {
            return self.write_pooled(&pool, path, reader, progress);
        }
        let mut sealer = self.core.begin_file(path)?;
        let final_path = self.blob_path(sealer.id());
        let tmp_path = final_path.with_extension("tmp");
        let size = (|| -> Result<u64> {
            let mut out = std::io::BufWriter::new(File::create(&tmp_path)?);
            out.write_all(&sealer.header_bytes())?;
            let mut cur = vec![0u8; CHUNK_SIZE];
            let mut cur_len = read_full(reader, &mut cur)?;
            let mut total: u64 = 0;
            loop {
                // Vorauslesen, um den letzten Block zu erkennen.
                let mut next = vec![0u8; CHUNK_SIZE];
                let next_len = if cur_len == CHUNK_SIZE {
                    read_full(reader, &mut next)?
                } else {
                    0
                };
                let last = next_len == 0;
                out.write_all(&sealer.seal_chunk(&cur[..cur_len], last)?)?;
                total += cur_len as u64;
                progress(total);
                if last {
                    break;
                }
                cur = next;
                cur_len = next_len;
            }
            let f = out.into_inner().map_err(|e| Error::Io(e.into_error()))?;
            f.sync_all()?;
            Ok(total)
        })();
        let size = match size {
            Ok(s) => s,
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(e);
            }
        };
        fs::rename(&tmp_path, &final_path)?;
        let old_blob = self.core.commit_file(path, &sealer, size)?;
        self.save_index()?;
        if let Some(old) = old_blob {
            let _ = fs::remove_file(self.blob_path(&old));
        }
        Ok(())
    }

    fn write_pooled(
        &mut self,
        pool: &SecretKey,
        path: &str,
        reader: &mut dyn Read,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        // Eine ersetzte Datei gibt ihre Blöcke erst nach dem Eintragen frei.
        let file = self.core.pool_begin(path)?;
        let mut buf = vec![0u8; crate::pool::BLOCK];
        let mut total = 0u64;
        for i in 0.. {
            let len = read_full(reader, &mut buf)?;
            if len == 0 {
                break;
            }
            let (n, data) = file.seal(pool, i, &buf[..len])?;
            write_slot(&self.data.join(crate::pool::slot_name(pool, n)), &data)?;
            total += len as u64;
            progress(total);
            if len < buf.len() {
                break;
            }
        }
        self.core.pool_commit(path, file, total)?;
        self.save_index()
    }

    pub fn write_bytes(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.write_from(path, &mut &data[..], &mut |_| {})
    }

    /// Fügt eine Datei vom PC hinzu.
    pub fn add_file(
        &mut self,
        src: &Path,
        dest: &str,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let mut f = File::open(src)?;
        self.write_from(dest, &mut f, progress)
    }

    /// Fügt einen Ordner vom PC rekursiv hinzu. `progress` erhält die Summe aller bisher
    /// geschriebenen Bytes.
    pub fn add_dir(&mut self, src: &Path, dest: &str, progress: &mut dyn FnMut(u64)) -> Result<()> {
        let mut done = 0u64;
        self.add_dir_inner(src, dest, &mut done, progress)
    }

    fn add_dir_inner(
        &mut self,
        src: &Path,
        dest: &str,
        done: &mut u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let dest = normalize(dest)?;
        self.mkdir(&dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            let child = if dest == "/" {
                format!("/{name}")
            } else {
                format!("{dest}/{name}")
            };
            let ft = entry.file_type()?;
            if ft.is_dir() {
                self.add_dir_inner(&entry.path(), &child, done, progress)?;
            } else if ft.is_file() {
                let base = *done;
                let mut written = 0;
                self.add_file(&entry.path(), &child, &mut |n| {
                    written = n;
                    progress(base + n)
                })?;
                *done += written;
            }
        }
        Ok(())
    }

    /// Entschlüsselt die Datei `path` in `writer`.
    pub fn read_to(
        &self,
        path: &str,
        writer: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64> {
        if let Some(pool) = &self.pool {
            let (file, size) = self.core.pool_open(path)?;
            let mut total = 0u64;
            for (i, &n) in file.slots.iter().enumerate() {
                let data = fs::read(self.data.join(crate::pool::slot_name(pool, n)))?;
                let pt = file.open(pool, i, &data, size)?;
                writer.write_all(&pt)?;
                total += pt.len() as u64;
                progress(total);
            }
            if total != size {
                return Err(Error::Decrypt);
            }
            return Ok(total);
        }
        let (id, size, mut opener) = self.core.open_file(path)?;
        let mut f = std::io::BufReader::new(File::open(self.blob_path(&id))?);
        let mut hdr = [0u8; BLOB_HEADER_LEN];
        f.read_exact(&mut hdr).map_err(|_| Error::Decrypt)?;
        let ct_chunk = opener.read_header(&hdr)?;
        let mut cur = vec![0u8; ct_chunk];
        let mut cur_len = read_full(&mut f, &mut cur)?;
        let mut counter: u32 = 0;
        let mut total = 0u64;
        loop {
            let mut next = vec![0u8; ct_chunk];
            let next_len = if cur_len == ct_chunk {
                read_full(&mut f, &mut next)?
            } else {
                0
            };
            let last = next_len == 0;
            let pt = opener.open_chunk(&cur[..cur_len], counter, last)?;
            writer.write_all(&pt)?;
            total += pt.len() as u64;
            progress(total);
            if last {
                break;
            }
            counter = counter.checked_add(1).ok_or(Error::Decrypt)?;
            cur = next;
            cur_len = next_len;
        }
        if total != size {
            return Err(Error::Decrypt);
        }
        Ok(total)
    }

    pub fn read_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let mut v = Vec::new();
        self.read_to(path, &mut v, &mut |_| {})?;
        Ok(v)
    }

    /// Exportiert eine Datei auf den PC.
    pub fn export_file(
        &self,
        path: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        let tmp = dest.with_extension("rv-partial");
        let res = (|| {
            let mut out = std::io::BufWriter::new(File::create(&tmp)?);
            self.read_to(path, &mut out, progress)?;
            out.flush()?;
            Ok::<_, Error>(())
        })();
        match res {
            Ok(()) => {
                fs::rename(&tmp, dest)?;
                Ok(())
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Exportiert einen Ordner rekursiv auf den PC.
    pub fn export_dir(&self, path: &str, dest: &Path, progress: &mut dyn FnMut(u64)) -> Result<()> {
        fs::create_dir_all(dest)?;
        for (name, e) in self.list(path)? {
            let src = format!("{}/{}", normalize(path)?.trim_end_matches('/'), name);
            let target = dest.join(sanitize_os_name(&name));
            match e.kind {
                EntryKind::Dir => self.export_dir(&src, &target, progress)?,
                EntryKind::File => self.export_file(&src, &target, progress)?,
            }
        }
        Ok(())
    }

    /// Löscht eine Datei oder einen Ordner samt Inhalt.
    pub fn remove(&mut self, path: &str) -> Result<()> {
        let blobs = self.core.remove(path)?;
        self.save_index()?;
        for b in blobs {
            let _ = fs::remove_file(self.blob_path(&b));
        }
        Ok(())
    }

    /// Benennt um / verschiebt eine Datei oder einen Ordner.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.core.rename(from, to)?;
        self.save_index()
    }

    /// Entfernt Blobs, die im Index nicht (mehr) vorkommen, z. B. nach Abbruch.
    pub fn collect_garbage(&self) -> Result<usize> {
        // Gemeinsamer Ordner: unbekannte Blobs gehören anderen Tresoren, nie anfassen.
        if self.data != self.dir.join(DATA_DIR) {
            return Ok(0);
        }
        let live: std::collections::HashSet<String> = self.core.live_blobs().into_iter().collect();
        let mut removed = 0;
        for entry in fs::read_dir(&self.data)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if !live.contains(&name) {
                fs::remove_file(entry.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Setzt die Änderungszeit auf einen festen Wert, damit sie nichts über die Nutzung verrät.
/// Nicht jedes Dateisystem erlaubt das; dann bleibt die echte Zeit stehen.
pub fn fix_mtime(path: &Path) {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(t);
    }
}

/// Schreibt einen Block eines aufgefüllten Sticks.
pub fn write_slot(path: &Path, data: &[u8]) -> Result<()> {
    atomic_write(path, data)?;
    fix_mtime(path);
    Ok(())
}

fn id_aad(id: &str) -> Vec<u8> {
    format!("rv-blob:{id}").into_bytes()
}

fn chunk_nonce(prefix: &[u8; PREFIX_LEN], counter: u32, last: bool) -> [u8; NONCE_LEN] {
    let mut n = [0u8; NONCE_LEN];
    n[..PREFIX_LEN].copy_from_slice(prefix);
    n[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&counter.to_be_bytes());
    n[NONCE_LEN - 1] = last as u8;
    n
}

/// Liest so viel wie möglich in `buf` (bis voll oder EOF).
fn read_full(r: &mut dyn Read, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(n)
}

/// Ersetzt unter Windows verbotene Zeichen in Dateinamen.
fn sanitize_os_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if "<>:\"|?*".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}
