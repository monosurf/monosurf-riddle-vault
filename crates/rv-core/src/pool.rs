//! Aufgefüllter Stick: Der Datenordner besteht nur aus gleich großen Blöcken.
//!
//! - Jeder Block ist eine Datei fester Größe. Belegte Blöcke und Füllmaterial sehen gleich aus.
//! - Außen: Verschlüsselung mit dem Pool-Schlüssel (aus dem Start-Passwort). Sie lässt sich
//!   erneuern, ohne den Inhalt zu kennen (Rauschen, Auffrischen).
//! - Innen: Verschlüsselung mit dem Dateischlüssel des Bereichs.
//! - Jeder Bereich (Ebene, Scheintresor) hat ein festes Kontingent an Blöcken, damit keiner
//!   die Daten eines anderen überschreibt.

use crate::crypto::{NONCE_LEN, SecretKey, TAG_LEN, fill_random, open, random_array, seal, sha256};
use crate::vault::CHUNK_SIZE;
use crate::{Error, Result};

/// Nutzdaten je Block.
pub const BLOCK: usize = CHUNK_SIZE;
const INNER_LEN: usize = NONCE_LEN + BLOCK + TAG_LEN;
/// Dateigröße eines Blocks auf dem Stick.
pub const SLOT_FILE_LEN: usize = NONCE_LEN + INNER_LEN + TAG_LEN;
/// Höchstens so viele Blöcke schreibt das Rauschen beim Sperren neu.
pub const NOISE_MAX: usize = 32;

pub fn key_from_gate(gate: &SecretKey) -> SecretKey {
    gate.derive(b"rv/pool/v1")
}

/// Datei in `intro/`, über die der Notfall-Code ohne Start-Passwort an den Pool-Schlüssel kommt.
pub const RESCUE_FILE: &str = "notfall.bin";

fn rescue_key(recovery: &[u8]) -> SecretKey {
    SecretKey(sha256(&[b"rv/pool/rescue/v1", recovery]))
}

pub fn seal_rescue(recovery: &[u8], pool: &SecretKey, total: u32) -> Vec<u8> {
    let mut pt = pool.as_bytes().to_vec();
    pt.extend_from_slice(&total.to_le_bytes());
    seal(&rescue_key(recovery), &pt, b"rv-pool-rescue")
}

/// Gegenstück zu [`seal_rescue`]: (Pool-Schlüssel, Blockzahl), `None` bei falschem Code.
pub fn open_rescue(recovery: &[u8], data: &[u8]) -> Option<(SecretKey, u32)> {
    let pt = open(&rescue_key(recovery), data, b"rv-pool-rescue").ok()?;
    let key: [u8; 32] = pt.get(..32)?.try_into().ok()?;
    let total = u32::from_le_bytes(pt.get(32..36)?.try_into().ok()?);
    Some((SecretKey(key), total))
}

/// Dateiname des Blocks `n`.
pub fn slot_name(pool: &SecretKey, n: u32) -> String {
    let k = pool.derive(format!("rv/pool/name/{n}").as_bytes());
    hex::encode(&k.as_bytes()[..16])
}

fn outer_aad(n: u32) -> Vec<u8> {
    format!("rv-slot:{n}").into_bytes()
}

/// Verpackt den inneren Teil eines Blocks neu.
fn wrap(pool: &SecretKey, n: u32, inner: &[u8]) -> Vec<u8> {
    seal(pool, inner, &outer_aad(n))
}

/// Block `n` als Füllmaterial.
pub fn filler(pool: &SecretKey, n: u32) -> Vec<u8> {
    let mut inner = vec![0u8; INNER_LEN];
    fill_random(&mut inner);
    wrap(pool, n, &inner)
}

/// Neue äußere Verschlüsselung, Inhalt unverändert. Ein beschädigter oder halb
/// geschriebener Block wird als Fehler gemeldet und nicht angefasst.
pub fn rewrap(pool: &SecretKey, n: u32, data: &[u8]) -> Result<Vec<u8>> {
    Ok(wrap(pool, n, &open(pool, data, &outer_aad(n))?))
}

/// `index.bin` bekommt ebenfalls eine äußere Schicht, damit alle Bereiche gleich behandelt
/// werden können.
pub fn wrap_index(pool: &SecretKey, index: &[u8]) -> Vec<u8> {
    seal(pool, index, b"rv-pool-index")
}

pub fn unwrap_index(pool: &SecretKey, data: &[u8]) -> Result<Vec<u8>> {
    open(pool, data, b"rv-pool-index")
}

/// Verschlüsselt `pt` (höchstens [`BLOCK`] Byte) für Block `n` einer Datei.
pub fn seal_block(
    pool: &SecretKey,
    n: u32,
    file_key: &SecretKey,
    index: usize,
    pt: &[u8],
) -> Result<Vec<u8>> {
    if pt.len() > BLOCK {
        return Err(Error::Format("Blockgröße".into()));
    }
    let mut padded = vec![0u8; BLOCK];
    padded[..pt.len()].copy_from_slice(pt);
    let inner = seal(file_key, &padded, &(index as u64).to_le_bytes());
    Ok(wrap(pool, n, &inner))
}

/// Gegenstück zu [`seal_block`]; `len` = Anzahl echter Bytes in diesem Block.
pub fn open_block(
    pool: &SecretKey,
    n: u32,
    file_key: &SecretKey,
    index: usize,
    data: &[u8],
    len: usize,
) -> Result<Vec<u8>> {
    let inner = open(pool, data, &outer_aad(n))?;
    let mut pt = open(file_key, &inner, &(index as u64).to_le_bytes())?;
    pt.truncate(len);
    Ok(pt)
}

fn random_below(n: usize) -> usize {
    (u64::from_le_bytes(random_array()) % n.max(1) as u64) as usize
}

fn shuffled(n: usize) -> Vec<u32> {
    let mut v: Vec<u32> = (0..n as u32).collect();
    for i in (1..v.len()).rev() {
        v.swap(i, random_below(i + 1));
    }
    v
}

/// Blöcke, die beim Sperren neu geschrieben werden.
pub fn noise_picks(total: u32) -> Vec<u32> {
    let k = (total as usize / 20)
        .clamp(8, NOISE_MAX)
        .min(total as usize);
    let mut v = shuffled(total as usize);
    v.truncate(k);
    v
}

/// Verteilt `total` Blöcke zufällig auf Bereiche. `need[i]` = bereits benötigte Blöcke;
/// der Rest wird gleichmäßig verteilt.
pub fn distribute(total: u32, need: &[u32]) -> Result<Vec<Vec<u32>>> {
    let used: u64 = need.iter().map(|&n| n as u64).sum();
    let areas = need.len() as u64;
    if areas == 0 || (total as u64) < used + areas {
        return Err(Error::NoSpace);
    }
    let rest = total as u64 - used;
    let mut all = shuffled(total as usize).into_iter();
    Ok(need
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let share = rest / areas + u64::from((i as u64) < rest % areas);
            all.by_ref().take((n as u64 + share) as usize).collect()
        })
        .collect())
}

/// Blöcke, die eine Datei dieser Größe belegt.
pub fn blocks_for(size: u64) -> u32 {
    size.div_ceil(BLOCK as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_look_alike_and_survive_rewrap() {
        let pool = SecretKey::random();
        let file = SecretKey::random();
        let used = seal_block(&pool, 3, &file, 0, b"geheim").unwrap();
        let free = filler(&pool, 4);
        assert_eq!(used.len(), SLOT_FILE_LEN);
        assert_eq!(free.len(), SLOT_FILE_LEN);
        let again = rewrap(&pool, 3, &used).unwrap();
        assert_ne!(again, used);
        assert_eq!(
            open_block(&pool, 3, &file, 0, &again, 6).unwrap(),
            b"geheim"
        );
        assert!(rewrap(&pool, 3, &used[..100]).is_err());
    }

    #[test]
    fn distribute_covers_every_block_once() {
        let areas = distribute(20, &[5, 0, 0]).unwrap();
        assert_eq!(areas[0].len(), 10);
        assert_eq!(areas[1].len() + areas[2].len(), 10);
        let mut all: Vec<u32> = areas.concat();
        all.sort();
        assert_eq!(all, (0..20).collect::<Vec<_>>());
        assert!(distribute(3, &[2, 0, 0]).is_err());
    }
}
