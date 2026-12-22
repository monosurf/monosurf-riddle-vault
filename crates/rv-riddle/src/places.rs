//! Ortsrätsel mit mehreren Orten: Von `n` Orten (je eigener Radius) müssen `need` getroffen
//! werden. Das Stationsgeheimnis wird per Shamir (GF(256)) in `n` Anteile geteilt; jeder Anteil
//! ist mit einem Schlüssel aus dem Rasterfeld seines Orts verschlüsselt. Gespeichert werden nur
//! verschlüsselte Anteile, nie Koordinaten.
//!
//! Beim Lösen setzt man Markierungen ohne Zuordnung. Für jede Markierung werden die Rasterfelder
//! in der Nähe einmal pro Feldgröße abgeleitet (Argon2), jeder Ort prüft seinen Anteil über einen
//! kurzen Prüfwert (3 Bit), danach werden Anteile kombiniert und über einen 8-Bit-Prüfwert des
//! Stationsgeheimnisses vorsortiert. Die endgültige Prüfung macht der Rätsel-Slot.

use rv_core::crypto::{argon2id, random_array, sha256, SecretKey};
use rv_core::{Error, KdfParams};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Höchstzahl Orte je Ortsrätsel
pub const MAX_PLACES: usize = 8;
/// Prüfwert je Ort (Bits)
pub const PLACE_TAG_BITS: u8 = 3;
/// Prüfwert des Stationsgeheimnisses (Bits)
pub const STATION_TAG_BITS: u8 = 8;
/// Argon2 je Rasterfeld: leichter als bei anderen Stationen, weil pro Markierung und Feldgröße
/// bis zu 9 Felder abgeleitet werden.
pub const PLACE_KDF: KdfParams = KdfParams {
    m_kib: 8 * 1024,
    t: 1,
    p: 1,
};
/// Höchstzahl geprüfter Anteil-Kombinationen (billig, nur GF(256)-Rechnung)
const MAX_COMBOS: usize = 200_000;

/// Öffentliche Daten eines Orts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacePub {
    /// Feldgröße: Mercator-Meter (Online-Karte) bzw. Anteil der Bildbreite (Kartenbild)
    pub cell: f64,
    /// Verschlüsselter Anteil (hex, 32 Byte); beim Erstellen leer
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub share: String,
    #[serde(default)]
    pub tag: u32,
}

/// Koordinaten in einer ebenen Fläche: Mercator-Meter bzw. Bildbreiten.
pub fn plane(image: bool, aspect: f32, a: f64, b: f64) -> (f64, f64) {
    if image {
        (a.clamp(0.0, 1.0), b.clamp(0.0, 1.0) * aspect as f64)
    } else {
        crate::riddle::geo_mercator(a, b)
    }
}

fn cell_name(cell: f64) -> String {
    format!("{cell:.6}")
}

fn material(cell: f64, ix: i64, iy: i64) -> String {
    format!("pl:{}:{ix},{iy}", cell_name(cell))
}

/// Material des Felds, in dem ein Punkt liegt.
pub fn home_material(p: (f64, f64), cell: f64) -> String {
    material(
        cell,
        (p.0 / cell).floor() as i64,
        (p.1 / cell).floor() as i64,
    )
}

/// Felder höchstens ein Feld (= Radius) vom Punkt entfernt.
pub fn near_materials(p: (f64, f64), cell: f64) -> Vec<String> {
    let (hx, hy) = ((p.0 / cell).floor() as i64, (p.1 / cell).floor() as i64);
    let gap = |v: f64, i: i64| -> f64 {
        let (lo, hi) = (i as f64 * cell, (i + 1) as f64 * cell);
        (lo - v).max(v - hi).max(0.0)
    };
    let mut out = Vec::new();
    for ix in hx - 1..=hx + 1 {
        for iy in hy - 1..=hy + 1 {
            if gap(p.0, ix).hypot(gap(p.1, iy)) <= cell {
                out.push(material(cell, ix, iy));
            }
        }
    }
    out
}

fn place_key(i: usize, cell_key: &SecretKey) -> [u8; 32] {
    sha256(&[b"rv/place-key", &[i as u8], cell_key.as_bytes()])
}

fn slot_tag(i: usize, share: &[u8; 32], bits: u8) -> u32 {
    if bits == 0 {
        return 0;
    }
    let h = sha256(&[b"rv/place-tag", &[i as u8], share]);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]]) & ((1u32 << bits) - 1)
}

/// Prüfwert des Stationsgeheimnisses mit `bits` Bit (0–16)
pub fn station_tag_bits(secret: &SecretKey, bits: u8) -> u32 {
    if bits == 0 {
        return 0;
    }
    let h = sha256(&[b"rv/places-tag", secret.as_bytes()]);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]]) & ((1u32 << bits) - 1)
}

/// 8-Bit-Prüfwert des Stationsgeheimnisses (Ortsrätsel)
pub fn station_tag(secret: &SecretKey) -> u32 {
    station_tag_bits(secret, STATION_TAG_BITS)
}

// ---------- GF(256), Polynom 0x11b ----------
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn gf_inv(a: u8) -> u8 {
    // a^254 = a^-1
    let mut r = 1u8;
    let mut base = a;
    let mut e = 254u32;
    while e > 0 {
        if e & 1 == 1 {
            r = gf_mul(r, base);
        }
        base = gf_mul(base, base);
        e >>= 1;
    }
    r
}

/// Teilt `secret` in `n` Anteile (x = 1..=n), `k` davon reichen.
pub(crate) fn split(secret: &[u8; 32], n: usize, k: usize) -> Vec<[u8; 32]> {
    let coeffs: Vec<[u8; 32]> = (1..k).map(|_| random_array::<32>()).collect();
    (1..=n as u8)
        .map(|x| {
            let mut s = [0u8; 32];
            for b in 0..32 {
                // Horner
                let mut v = 0u8;
                for c in coeffs.iter().rev() {
                    v = gf_mul(v, x) ^ c[b];
                }
                s[b] = gf_mul(v, x) ^ secret[b];
            }
            s
        })
        .collect()
}

/// Lagrange-Interpolation bei 0 aus Anteilen (x, Wert).
pub(crate) fn combine(shares: &[(u8, [u8; 32])]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (j, (xj, sj)) in shares.iter().enumerate() {
        let mut num = 1u8;
        let mut den = 1u8;
        for (m, (xm, _)) in shares.iter().enumerate() {
            if m != j {
                num = gf_mul(num, *xm);
                den = gf_mul(den, xm ^ xj);
            }
        }
        let l = gf_mul(num, gf_inv(den));
        for b in 0..32 {
            out[b] ^= gf_mul(l, sj[b]);
        }
    }
    out
}

fn xor(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut o = [0u8; 32];
    for i in 0..32 {
        o[i] = a[i] ^ b[i];
    }
    o
}

/// Ein verschlüsselter Anteil: (hex, Prüfwert)
pub type SealedShare = (String, u32);

/// Teilt `secret` auf `home.len()` Plätze auf (`need` reichen). Platz i wird mit
/// Argon2(home[i]) verschlüsselt; `slot_bits`: Prüfwert je Platz.
pub fn seal_slots(
    secret: &SecretKey,
    home: &[String],
    need: usize,
    salt: &[u8],
    kdf: KdfParams,
    slot_bits: u8,
) -> Result<Vec<SealedShare>, Error> {
    let shares = split(secret.as_bytes(), home.len(), need);
    let mut out = Vec::new();
    for (i, mat) in home.iter().enumerate() {
        let ck = argon2id(mat.as_bytes(), salt, kdf.m_kib, kdf.t, kdf.p)?;
        out.push((
            hex::encode(xor(&shares[i], &place_key(i, &ck))),
            slot_tag(i, &shares[i], slot_bits),
        ));
    }
    Ok(out)
}

/// Kandidaten des Stationsgeheimnisses. `cand[i]`: mögliche Materialien für Platz i
/// (gleiche Materialien werden nur einmal abgeleitet).
#[allow(clippy::too_many_arguments)]
pub fn open_slots(
    sealed: &[SealedShare],
    need: usize,
    slot_bits: u8,
    tag_bits: u8,
    tag: u32,
    cand: &[Vec<String>],
    salt: &[u8],
    kdf: KdfParams,
) -> Result<Vec<SecretKey>, Error> {
    let mut keys: HashMap<String, SecretKey> = HashMap::new();
    for mats in cand {
        for mat in mats {
            if !keys.contains_key(mat) {
                let k = argon2id(mat.as_bytes(), salt, kdf.m_kib, kdf.t, kdf.p)?;
                keys.insert(mat.clone(), k);
            }
        }
    }
    let mut shares: Vec<Vec<[u8; 32]>> = Vec::new();
    for (i, (share, t)) in sealed.iter().enumerate() {
        let enc: [u8; 32] = hex::decode(share)
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| Error::Format("Anteil".into()))?;
        let mut list: Vec<[u8; 32]> = Vec::new();
        for mat in cand.get(i).into_iter().flatten() {
            let s = xor(&enc, &place_key(i, &keys[mat]));
            if slot_tag(i, &s, slot_bits) == *t && !list.contains(&s) {
                list.push(s);
            }
        }
        shares.push(list);
    }
    let usable: Vec<usize> = (0..sealed.len())
        .filter(|&i| !shares[i].is_empty())
        .collect();
    let mut found: Vec<SecretKey> = Vec::new();
    if need == 0 || usable.len() < need {
        return Ok(found);
    }
    let mut combos = 0usize;
    let mut subset: Vec<usize> = (0..need).collect();
    loop {
        let idx: Vec<usize> = subset.iter().map(|&s| usable[s]).collect();
        let mut choice = vec![0usize; need];
        loop {
            let picked: Vec<(u8, [u8; 32])> = idx
                .iter()
                .zip(&choice)
                .map(|(&i, &c)| ((i + 1) as u8, shares[i][c]))
                .collect();
            let s = SecretKey(combine(&picked));
            if station_tag_bits(&s, tag_bits) == tag
                && !found.iter().any(|f| f.as_bytes() == s.as_bytes())
            {
                found.push(s);
            }
            combos += 1;
            if combos >= MAX_COMBOS {
                return Ok(found);
            }
            let mut j = 0;
            while j < need {
                choice[j] += 1;
                if choice[j] < shares[idx[j]].len() {
                    break;
                }
                choice[j] = 0;
                j += 1;
            }
            if j == need {
                break;
            }
        }
        let mut i = need;
        while i > 0 && subset[i - 1] == usable.len() - need + i - 1 {
            i -= 1;
        }
        if i == 0 {
            break;
        }
        subset[i - 1] += 1;
        for j in i..need {
            subset[j] = subset[j - 1] + 1;
        }
    }
    Ok(found)
}

/// Erstellt die öffentlichen Ortsdaten. `points` in Ebenen-Koordinaten (siehe [`plane`]).
pub fn seal(
    secret: &SecretKey,
    cells: &[f64],
    points: &[(f64, f64)],
    need: usize,
    salt: &[u8],
    kdf: KdfParams,
) -> Result<Vec<PlacePub>, Error> {
    let home: Vec<String> = cells
        .iter()
        .zip(points)
        .map(|(&c, &p)| home_material(p, c))
        .collect();
    Ok(seal_slots(secret, &home, need, salt, kdf, PLACE_TAG_BITS)?
        .into_iter()
        .zip(cells)
        .map(|((share, tag), &cell)| PlacePub { cell, share, tag })
        .collect())
}

/// Kandidaten für das Stationsgeheimnis aus Markierungen (Ebenen-Koordinaten), ohne Zuordnung.
pub fn open(
    places: &[PlacePub],
    need: usize,
    station_tag_value: u32,
    marks: &[(f64, f64)],
    salt: &[u8],
    kdf: KdfParams,
) -> Result<Vec<SecretKey>, Error> {
    let marks: Vec<(f64, f64)> = marks
        .iter()
        .copied()
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .take(MAX_PLACES)
        .collect();
    let cand: Vec<Vec<String>> = places
        .iter()
        .map(|p| {
            let mut v: Vec<String> = Vec::new();
            for &m in &marks {
                for mat in near_materials(m, p.cell) {
                    if !v.contains(&mat) {
                        v.push(mat);
                    }
                }
            }
            v
        })
        .collect();
    let sealed: Vec<SealedShare> = places.iter().map(|p| (p.share.clone(), p.tag)).collect();
    open_slots(
        &sealed,
        need,
        PLACE_TAG_BITS,
        STATION_TAG_BITS,
        station_tag_value,
        &cand,
        salt,
        kdf,
    )
}

/// Geschätzte Stärke in Bit aus den Einzelstärken der Orte.
pub fn strength(place_bits: &[f64], need: usize) -> f64 {
    let mut b: Vec<f64> = place_bits.to_vec();
    b.sort_by(f64::total_cmp);
    let k = need.clamp(1, b.len().max(1));
    let weakest: f64 = b
        .iter()
        .take(k)
        .map(|x| (x - PLACE_TAG_BITS as f64).max(0.0))
        .sum();
    let kdf_part = b.iter().take(k).cloned().fold(0.0, f64::max);
    (weakest - STATION_TAG_BITS as f64).max(kdf_part).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shamir_roundtrip() {
        let s: [u8; 32] = random_array();
        let shares = split(&s, 5, 3);
        let pick = |ix: &[usize]| -> Vec<(u8, [u8; 32])> {
            ix.iter().map(|&i| ((i + 1) as u8, shares[i])).collect()
        };
        assert_eq!(combine(&pick(&[0, 2, 4])), s);
        assert_eq!(combine(&pick(&[1, 3, 4])), s);
        assert_ne!(combine(&pick(&[0, 1])), s);
        let one = split(&s, 3, 1);
        assert!(one.iter().all(|x| *x == s));
    }

    #[test]
    fn gf_inverse() {
        for a in 1..=255u8 {
            assert_eq!(gf_mul(a, gf_inv(a)), 1);
        }
    }
}
