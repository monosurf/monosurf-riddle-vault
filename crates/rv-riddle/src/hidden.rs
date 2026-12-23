//! Verborgene Ebenen und Scheintresor.
//!
//! Der Stick hat immer [`SLOTS`] gleich aussehende Tresore in zufälliger Reihenfolge. Jede Ebene
//! belegt einen davon, der Scheintresor einen weiteren, der Rest ist Zufall. Alle Rätsel-Slots
//! nutzen dasselbe Salt: Ein Versuch kostet je Stationsanfang (1..n) eine Argon2-Berechnung,
//! deren Schlüssel an allen Tresoren probiert wird. Ebene k öffnet, wenn die Stationen bis
//! `ends[k]` stimmen; der Scheintresor ist der Stationsanfang der Länge 0, er öffnet also immer
//! und zählt nur, wenn sonst nichts aufgeht. Aus den Dateien ist nicht zu sehen, wie viele Ebenen
//! es gibt oder welcher Tresor was ist.

use crate::riddle::{
    build_stations, combine_gated, filtered_candidates_from, BuildOptions, Input, RiddleError,
    RiddlePublic, StationSpec,
};
use crate::thesaurus::Thesaurus;
use rv_core::crypto::{argon2id, random_array, sha256, SecretKey};
use rv_core::{Error, Header, KdfParams, SlotKind};
use serde::{Deserialize, Serialize};

/// Anzahl der Tresor-Ordner auf jedem Stick.
pub const SLOTS: usize = 6;
/// Höchstzahl der Ebenen (ein Platz bleibt für den Scheintresor).
pub const MAX_LEVELS: usize = SLOTS - 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HiddenPublic {
    pub salt: String,
    pub kdf: KdfParams,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional: Option<Optional>,
}

/// Höchstzahl der Kann-Stationen.
pub const MAX_OPTIONAL: usize = 6;
/// Höchstzahl der Kann-Stationen, die falsch sein dürfen (hält das Öffnen kurz).
pub const MAX_MISS: usize = 2;
/// Feste Anzahl der Einträge, damit ihre Zahl nichts über Ebenen oder Stationen verrät.
const WRAPS: usize = 128;
/// Obergrenze aller Versuche eines Öffnens mit Kann-Stationen.
const MAX_TRIES: usize = 512;

/// Kann-Stationen. Welche es sind, steht nirgends: Je erlaubter Stationsauswahl gibt es einen
/// Eintrag (Ebenen-Schlüssel XOR Ableitung aus den Antworten), dazwischen Zufall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Optional {
    /// So viele Stationen dürfen höchstens falsch sein.
    pub miss: usize,
    /// 33 Bytes je Eintrag: Schlüssel und (verdeckt) „höchste Ebene“.
    pub wraps: Vec<String>,
}

fn xor(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

/// Ableitung für eine Stationsauswahl `set` (Bit i = Station i) mit ihren Antwort-Geheimnissen.
fn set_key(
    gate: Option<&SecretKey>,
    set: u64,
    secrets: &[&SecretKey],
    salt: &[u8],
    kdf: KdfParams,
) -> Result<SecretKey, Error> {
    let tag = SecretKey(sha256(&[b"rv/set/v1", &set.to_le_bytes()]));
    let mut refs = vec![&tag];
    refs.extend_from_slice(secrets);
    level_key(gate, &refs, salt, kdf)
}

fn top_mask(key: &SecretKey) -> u8 {
    sha256(&[b"rv/set/top", key.as_bytes()])[0]
}

/// Schlüssel der nächst niedrigeren Ebene.
fn level_down(key: &SecretKey) -> SecretKey {
    key.derive(b"rv/level/down")
}

fn members(set: u64) -> Vec<usize> {
    (0..64).filter(|i| set & (1 << i) != 0).collect()
}

/// Alle Stationsanfänge mit höchstens `miss` ausgelassenen Stationen; die wahrscheinlichsten zuerst.
fn sets(n: usize, miss: usize) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for end in (1..=n).rev() {
        let full = (1u64 << end) - 1;
        let mut level = vec![full];
        for _ in 0..=miss {
            let mut next = Vec::new();
            for &s in &level {
                if s != 0 && !out.contains(&s) {
                    out.push(s);
                }
                for i in members(s) {
                    let t = s & !(1 << i);
                    if !next.contains(&t) {
                        next.push(t);
                    }
                }
            }
            level = next;
        }
    }
    out
}

/// Alle Kandidaten-Kombinationen der Stationen; `f` bricht mit `true` ab.
fn each_combo(
    cand: &[Vec<SecretKey>],
    stations: &[usize],
    f: &mut dyn FnMut(&[usize], &[&SecretKey]) -> Result<bool, RiddleError>,
) -> Result<bool, RiddleError> {
    if stations.iter().any(|&i| cand[i].is_empty()) {
        return Ok(false);
    }
    let mut idx = vec![0usize; stations.len()];
    loop {
        let refs: Vec<&SecretKey> = stations
            .iter()
            .zip(&idx)
            .map(|(&i, &k)| &cand[i][k])
            .collect();
        if f(&idx, &refs)? {
            return Ok(true);
        }
        let mut p = idx.len();
        loop {
            if p == 0 {
                return Ok(false);
            }
            p -= 1;
            idx[p] += 1;
            if idx[p] < cand[stations[p]].len() {
                break;
            }
            idx[p] = 0;
        }
    }
}

/// Ein Tresor-Platz nach dem Bauen.
pub struct BuiltSlot {
    pub header: Header,
    pub master: SecretKey,
    /// `Some(0)` = Scheintresor, `Some(k)` = Ebene k, `None` = Füllplatz
    pub rank: Option<u8>,
}

fn level_key(
    gate: Option<&SecretKey>,
    secrets: &[&SecretKey],
    salt: &[u8],
    kdf: KdfParams,
) -> Result<SecretKey, Error> {
    argon2id(&combine_gated(gate, secrets), salt, kdf.m_kib, kdf.t, kdf.p)
}

/// Baut Rätsel und alle [`SLOTS`] Header. `recovery` = Geheimnis des Notfall-Codes.
pub fn build_hidden(
    specs: &[StationSpec],
    level_ends: &[usize],
    decoy: bool,
    recovery: &[u8],
    opts: BuildOptions,
    gate: Option<(&crate::gate::GatePublic, &SecretKey)>,
) -> Result<Vec<BuiltSlot>, RiddleError> {
    build_hidden_optional(specs, level_ends, &[], 0, decoy, recovery, opts, gate)
}

/// Wie [`build_hidden`] mit Kann-Stationen: von `optional` dürfen `miss` falsch sein.
#[allow(clippy::too_many_arguments)]
pub fn build_hidden_optional(
    specs: &[StationSpec],
    level_ends: &[usize],
    optional: &[usize],
    miss: usize,
    decoy: bool,
    recovery: &[u8],
    opts: BuildOptions,
    gate: Option<(&crate::gate::GatePublic, &SecretKey)>,
) -> Result<Vec<BuiltSlot>, RiddleError> {
    if specs.is_empty() {
        return Err(RiddleError::Invalid("keine Stationen".into()));
    }
    if level_ends.is_empty()
        || level_ends.windows(2).any(|w| w[0] >= w[1])
        || level_ends[0] == 0
        || *level_ends.last().unwrap() != specs.len()
    {
        return Err(RiddleError::Invalid("Ebenen-Einteilung ungültig".into()));
    }
    if level_ends.len() > MAX_LEVELS {
        return Err(RiddleError::Invalid(format!(
            "Höchstens {MAX_LEVELS} Ebenen"
        )));
    }
    let mut optional = optional.to_vec();
    optional.sort_unstable();
    optional.dedup();
    if !optional.is_empty() {
        if optional.len() > MAX_OPTIONAL || specs.len() > 60 {
            return Err(RiddleError::Invalid(format!(
                "Höchstens {MAX_OPTIONAL} Kann-Stationen"
            )));
        }
        if optional.iter().any(|&i| i >= specs.len())
            || miss == 0
            || miss >= optional.len()
            || miss > MAX_MISS
        {
            return Err(RiddleError::Invalid("Kann-Stationen ungültig".into()));
        }
    }
    // Jede Ebene muss mindestens eine richtige Antwort mehr verlangen als die darunter.
    let mut before = 0;
    for &end in level_ends {
        let m = optional.iter().filter(|&&i| i < end).count();
        let needed = end - m.min(miss);
        if needed <= before {
            return Err(RiddleError::Invalid(
                "Eine Ebene verlangt durch die Kann-Stationen nichts Zusätzliches: dort eine Pflicht-Station setzen.".into(),
            ));
        }
        before = needed;
    }
    let (stations, secrets) = build_stations(specs, &opts)?;
    // Ein Durchlauf je Argon2 (t = 1), weil je Versuch mehrere Ableitungen nötig sind.
    let mut kdf = KdfParams {
        t: 1,
        ..opts.riddle_kdf
    };
    // Mit Kann-Stationen sind es noch mehr Ableitungen: halber Speicher.
    if !optional.is_empty() {
        kdf.m_kib = (kdf.m_kib / 2).max(KdfParams::TEST.m_kib);
    }
    let salt: [u8; 16] = random_array();
    let gate_key = gate.map(|(_, k)| k);
    // Ebenen-Schlüssel, niedrigste Ebene zuerst
    let mut level_keys: Vec<SecretKey> = Vec::new();
    let opt = if optional.is_empty() {
        for &end in level_ends {
            let refs: Vec<&SecretKey> = secrets[..end].iter().collect();
            level_keys.push(level_key(gate_key, &refs, &salt, kdf)?);
        }
        None
    } else {
        let mut key = SecretKey::random();
        for _ in level_ends {
            level_keys.push(SecretKey(*key.as_bytes()));
            key = level_down(&key);
        }
        level_keys.reverse();
        let mut wraps: Vec<String> = Vec::new();
        for (k, &end) in level_ends.iter().enumerate() {
            let here: Vec<usize> = optional.iter().copied().filter(|&i| i < end).collect();
            for skip in 0u32..1 << here.len() {
                if skip.count_ones() as usize > miss {
                    continue;
                }
                let set = here
                    .iter()
                    .enumerate()
                    .filter(|(b, _)| skip & (1 << b) != 0)
                    .fold((1u64 << end) - 1, |s, (_, &i)| s & !(1 << i));
                let refs: Vec<&SecretKey> = members(set).into_iter().map(|i| &secrets[i]).collect();
                let d = set_key(gate_key, set, &refs, &salt, kdf)?;
                let mut entry = xor(level_keys[k].as_bytes(), d.as_bytes()).to_vec();
                entry.push(u8::from(k + 1 == level_ends.len()) ^ top_mask(&d));
                wraps.push(hex::encode(entry));
            }
        }
        while wraps.len() < WRAPS {
            let mut e = random_array::<32>().to_vec();
            e.extend(random_array::<1>());
            wraps.push(hex::encode(e));
        }
        // Reihenfolge verrät nichts
        wraps.sort();
        Some(Optional { miss, wraps })
    };
    let public = RiddlePublic {
        version: crate::riddle::RIDDLE_VERSION,
        station_kdf: opts.station_kdf,
        stations,
        max_combinations: opts.max_combinations,
        attempts: opts.attempts,
        gate: gate.map(|(p, _)| p.clone()),
        levels: vec![],
        hidden: Some(HiddenPublic {
            salt: hex::encode(salt),
            kdf,
            optional: opt.clone(),
        }),
    };
    let json = serde_json::to_value(&public).map_err(|e| RiddleError::Invalid(e.to_string()))?;
    // Zufällige Verteilung der Plätze
    let mut order: Vec<usize> = (0..SLOTS).collect();
    for i in (1..SLOTS).rev() {
        let r: [u8; 4] = random_array();
        order.swap(i, u32::from_le_bytes(r) as usize % (i + 1));
    }
    let mut ranks: Vec<Option<u8>> = vec![None; SLOTS];
    for k in 0..level_ends.len() {
        ranks[order[k]] = Some(k as u8 + 1);
    }
    if decoy {
        ranks[order[level_ends.len()]] = Some(0);
    }
    let mut out = Vec::new();
    for rank in ranks {
        let master = SecretKey::random();
        let mut header = Header::new();
        header.riddle = json.clone();
        let wrap = match rank {
            Some(0) => level_key(gate_key, &[], &salt, kdf)?,
            Some(r) => SecretKey(*level_keys[r as usize - 1].as_bytes()),
            None => SecretKey::random(),
        };
        header.set_slot_with_key(&master, SlotKind::Riddle, kdf, &salt, &wrap)?;
        // Füllplätze bekommen einen Notfall-Slot, den niemand öffnen kann.
        if rank.is_some() {
            header.set_slot(&master, SlotKind::Recovery, recovery, KdfParams::RECOVERY)?;
        } else {
            let salt: [u8; 16] = random_array();
            header.set_slot_with_key(
                &master,
                SlotKind::Recovery,
                KdfParams::RECOVERY,
                &salt,
                &SecretKey::random(),
            )?;
        }
        out.push(BuiltSlot {
            header,
            master,
            rank,
        });
    }
    Ok(out)
}

/// Ein geöffneter Tresor.
pub struct Opened {
    pub slot: usize,
    pub master: SecretKey,
}

pub enum HiddenResult {
    /// `areas`: geöffnete Tresore, höchste Ebene zuerst. `real` = false: nur der Scheintresor.
    Opened {
        areas: Vec<Opened>,
        real: bool,
    },
    /// Nichts passt und es gibt keinen Scheintresor.
    Failed,
    TooManyCombinations {
        combinations: usize,
    },
    Refused,
}

/// Probiert alle Stationsanfänge. `exhausted`: Versuchslimit erreicht, dann kann nur noch der
/// Scheintresor aufgehen (nach außen gleicher Ablauf).
#[allow(clippy::too_many_arguments)]
pub fn unlock_hidden(
    headers: &[Header],
    inputs: &[Input],
    thesaurus: &Thesaurus,
    gate: Option<&SecretKey>,
    exhausted: bool,
    progress: &mut dyn FnMut(usize, usize),
    before_attempt: &mut dyn FnMut() -> bool,
) -> Result<HiddenResult, RiddleError> {
    let first = headers
        .first()
        .ok_or_else(|| RiddleError::Invalid("kein Tresor".into()))?;
    let public = crate::riddle::public_of(first)?;
    let hidden = public
        .hidden
        .clone()
        .ok_or_else(|| RiddleError::Invalid("kein Stick mit verborgenen Ebenen".into()))?;
    if public.gate.is_some() && gate.is_none() {
        return Err(RiddleError::Invalid("Start-Passwort fehlt".into()));
    }
    let gate = if public.gate.is_some() { gate } else { None };
    let n = public.stations.len();
    if inputs.len() != n {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    let salt = hex::decode(&hidden.salt).map_err(|e| RiddleError::Invalid(e.to_string()))?;
    for (st, inp) in public.stations.iter().zip(inputs) {
        let c = crate::riddle::candidate_count(&st.kind, inp, thesaurus);
        if c > crate::riddle::MAX_CANDIDATES {
            return Ok(HiddenResult::TooManyCombinations { combinations: c });
        }
    }
    let cand = filtered_candidates_from(&public, 0, inputs, thesaurus)?;
    let opt = hidden.optional.as_ref();
    let wraps: Vec<([u8; 32], u8)> = match opt {
        Some(o) => {
            if o.miss > MAX_MISS || o.wraps.len() > WRAPS || n > 60 {
                return Err(RiddleError::Invalid("Kann-Stationen".into()));
            }
            o.wraps
                .iter()
                .map(|h| {
                    let v = hex::decode(h).ok()?;
                    Some((v.get(..32)?.try_into().ok()?, *v.get(32)?))
                })
                .collect::<Option<_>>()
                .ok_or_else(|| RiddleError::Invalid("Eintrag".into()))?
        }
        None => Vec::new(),
    };
    // Stationsauswahlen, die probiert werden (ohne Kann: nur die Stationsanfänge)
    let tries: Vec<u64> = match opt {
        Some(o) => sets(n, o.miss),
        None => (1..=n)
            .rev()
            .map(|e| if e >= 64 { u64::MAX } else { (1u64 << e) - 1 })
            .collect(),
    };
    let mut total = 0usize;
    for &set in &tries {
        let combos = members(set)
            .iter()
            .fold(1usize, |a, &i| a.saturating_mul(cand[i].len()));
        total = total.saturating_add(if opt.is_none() { combos.max(1) } else { combos });
        if combos > public.max_combinations || (opt.is_some() && total > MAX_TRIES) {
            return Ok(HiddenResult::TooManyCombinations {
                combinations: combos.max(total),
            });
        }
    }
    total += 1;
    if !before_attempt() {
        return Ok(HiddenResult::Refused);
    }
    let mut done = 0usize;
    let try_slots = |wrap: &SecretKey| -> Vec<Opened> {
        headers
            .iter()
            .enumerate()
            .filter_map(|(slot, h)| {
                h.unlock_with_key(SlotKind::Riddle, wrap)
                    .ok()
                    .map(|master| Opened { slot, master })
            })
            .collect()
    };
    // Höchste Ebene zuerst
    let mut areas: Vec<Opened> = Vec::new();
    if opt.is_some() {
        for &set in &tries {
            if exhausted {
                break;
            }
            let stations = members(set);
            let top = each_combo(&cand, &stations, &mut |_, refs| {
                let d = set_key(gate, set, refs, &salt, hidden.kdf)?;
                done += 1;
                progress(done.min(total), total);
                let mut top = false;
                for (enc, flag) in &wraps {
                    let mut key = SecretKey(xor(enc, d.as_bytes()));
                    let mut hit = try_slots(&key);
                    if hit.is_empty() {
                        continue;
                    }
                    top |= flag ^ top_mask(&d) == 1;
                    // Höhere Ebene öffnet alle darunter.
                    let mut found = Vec::new();
                    while !hit.is_empty() {
                        found.append(&mut hit);
                        key = level_down(&key);
                        hit = try_slots(&key);
                    }
                    if found.len() > areas.len() {
                        areas = found;
                    }
                }
                Ok(top)
            })?;
            if top {
                break;
            }
        }
        if done == 0 {
            level_key(gate, &[], &salt, hidden.kdf)?;
        }
    } else {
        // Gefundener Kandidat je Station der längsten Lösung
        let mut known: Vec<Vec<SecretKey>> = cand;
        for &set in &tries {
            let stations = members(set);
            // Jeder Stationsanfang kostet mindestens eine Ableitung, damit die Dauer nichts verrät.
            if exhausted || stations.iter().any(|&i| known[i].is_empty()) {
                level_key(gate, &[], &salt, hidden.kdf)?;
                done += 1;
                progress(done.min(total), total);
                continue;
            }
            let mut solved = None;
            each_combo(&known, &stations, &mut |idx, refs| {
                let hit = try_slots(&level_key(gate, refs, &salt, hidden.kdf)?);
                done += 1;
                progress(done.min(total), total);
                if hit.is_empty() {
                    return Ok(false);
                }
                areas.extend(hit);
                solved = Some(idx.to_vec());
                Ok(true)
            })?;
            // Bekannte Kandidaten nicht neu durchprobieren.
            if let Some(idx) = solved {
                for (&i, &k) in stations.iter().zip(&idx) {
                    let key = SecretKey(*known[i][k].as_bytes());
                    known[i] = vec![key];
                }
            }
        }
    }
    let decoy = try_slots(&level_key(gate, &[], &salt, hidden.kdf)?);
    progress(total, total);
    if !areas.is_empty() {
        return Ok(HiddenResult::Opened { areas, real: true });
    }
    Ok(if decoy.is_empty() {
        HiddenResult::Failed
    } else {
        HiddenResult::Opened {
            areas: decoy,
            real: false,
        }
    })
}

/// Nur der Scheintresor (zum Befüllen beim Erstellen). `None` = keiner angelegt.
pub fn open_decoy(
    headers: &[Header],
    gate: Option<&SecretKey>,
) -> Result<Option<Opened>, RiddleError> {
    let first = headers
        .first()
        .ok_or_else(|| RiddleError::Invalid("kein Tresor".into()))?;
    let public = crate::riddle::public_of(first)?;
    let hidden = public
        .hidden
        .ok_or_else(|| RiddleError::Invalid("kein Stick mit verborgenen Ebenen".into()))?;
    let salt = hex::decode(&hidden.salt).map_err(|e| RiddleError::Invalid(e.to_string()))?;
    let gate = if public.gate.is_some() { gate } else { None };
    let wrap = level_key(gate, &[], &salt, hidden.kdf)?;
    Ok(headers.iter().enumerate().find_map(|(slot, h)| {
        h.unlock_with_key(SlotKind::Riddle, &wrap)
            .ok()
            .map(|master| Opened { slot, master })
    }))
}
