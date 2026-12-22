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
use rv_core::crypto::{argon2id, random_array, SecretKey};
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
    let (stations, secrets) = build_stations(specs, &opts)?;
    // Ein Durchlauf je Argon2 (t = 1), weil je Versuch mehrere Ableitungen nötig sind.
    let kdf = KdfParams {
        t: 1,
        ..opts.riddle_kdf
    };
    let salt: [u8; 16] = random_array();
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
    let gate_key = gate.map(|(_, k)| k);
    let mut out = Vec::new();
    for rank in ranks {
        let master = SecretKey::random();
        let mut header = Header::new();
        header.riddle = json.clone();
        let wrap = match rank {
            Some(r) => {
                let end = if r == 0 {
                    0
                } else {
                    level_ends[r as usize - 1]
                };
                let refs: Vec<&SecretKey> = secrets[..end].iter().collect();
                level_key(gate_key, &refs, &salt, kdf)?
            }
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
    // Kombinationen je Stationsanfang (0 = eine Station ohne Kandidaten)
    let mut counts = Vec::with_capacity(n);
    let mut acc = 1usize;
    for c in &cand {
        acc = acc.saturating_mul(c.len());
        if acc > public.max_combinations {
            return Ok(HiddenResult::TooManyCombinations { combinations: acc });
        }
        counts.push(acc);
    }
    if !before_attempt() {
        return Ok(HiddenResult::Refused);
    }
    // Jeder Stationsanfang kostet mindestens eine Ableitung, damit die Dauer nichts verrät.
    let total: usize = counts.iter().map(|&c| c.max(1)).sum::<usize>() + 1;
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
    let mut areas: Vec<Opened> = Vec::new();
    // Kandidaten-Index je Station der bereits gefundenen längsten Lösung
    let mut solved: Option<Vec<usize>> = None;
    for end in (1..=n).rev() {
        let combos = counts[end - 1];
        if combos == 0 || exhausted {
            level_key(gate, &[], &salt, hidden.kdf)?;
            done += combos.max(1);
            progress(done, total);
            continue;
        }
        let mut idx = match &solved {
            Some(s) => s[..end].to_vec(),
            None => vec![0usize; end],
        };
        let tries = if solved.is_some() { 1 } else { combos };
        for t in 0..tries {
            let refs: Vec<&SecretKey> = idx.iter().zip(&cand).map(|(&i, c)| &c[i]).collect();
            let hit = try_slots(&level_key(gate, &refs, &salt, hidden.kdf)?);
            done += 1;
            progress(done.min(total), total);
            if !hit.is_empty() {
                areas.extend(hit);
                if solved.is_none() {
                    solved = Some(idx.clone());
                }
            }
            if solved.is_some() || t + 1 == tries {
                break;
            }
            for k in (0..end).rev() {
                idx[k] += 1;
                if idx[k] < cand[k].len() {
                    break;
                }
                idx[k] = 0;
            }
        }
        if solved.is_some() {
            done += combos - 1;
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
