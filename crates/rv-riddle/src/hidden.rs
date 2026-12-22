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

/// Höchstzahl der Kann-Stationen (hält das Durchprobieren beim Öffnen klein).
pub const MAX_OPTIONAL: usize = 6;

/// Kann-Stationen: höchstens `miss` davon dürfen falsch oder leer sein.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Optional {
    /// Indizes der Kann-Stationen, aufsteigend
    pub stations: Vec<usize>,
    pub miss: usize,
    /// Je Stationsanfang (1..n) ein Anteil pro Kann-Station darin; leer, wenn dort keine nötig ist.
    pub shares: Vec<Vec<String>>,
}

impl Optional {
    /// Kann-Stationen im Stationsanfang `end` und wie viele davon stimmen müssen.
    pub fn part(&self, end: usize) -> (&[usize], usize) {
        let m = self.stations.iter().take_while(|&&i| i < end).count();
        (&self.stations[..m], m.saturating_sub(self.miss))
    }
}

fn mask(end: usize, station: usize, secret: &SecretKey) -> [u8; 32] {
    sha256(&[
        b"rv/optional/v1",
        &[end as u8, station as u8],
        secret.as_bytes(),
    ])
}

fn xor(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

/// Alle Auswahlen von `k` aus `0..m`.
fn subsets(m: usize, k: usize) -> Vec<Vec<usize>> {
    (0u32..1 << m)
        .filter(|b| b.count_ones() as usize == k)
        .map(|b| (0..m).filter(|i| b & (1 << i) != 0).collect())
        .collect()
}

/// Ein Durchprobier-Fall eines Stationsanfangs: je Station in `stations` ein Kandidat.
struct Case {
    stations: Vec<usize>,
    /// Anzahl Pflicht-Stationen am Anfang von `stations`
    required: usize,
}

fn cases(end: usize, opt: Option<&Optional>) -> Vec<Case> {
    let (optional, need) = opt.map_or((&[][..], 0), |o| o.part(end));
    let required: Vec<usize> = (0..end).filter(|i| !optional.contains(i)).collect();
    subsets(optional.len(), need)
        .into_iter()
        .map(|s| Case {
            required: required.len(),
            stations: required
                .iter()
                .copied()
                .chain(s.into_iter().map(|j| optional[j]))
                .collect(),
        })
        .collect()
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
        if optional.len() > MAX_OPTIONAL {
            return Err(RiddleError::Invalid(format!(
                "Höchstens {MAX_OPTIONAL} Kann-Stationen"
            )));
        }
        if optional.iter().any(|&i| i >= specs.len()) || miss == 0 || miss >= optional.len() {
            return Err(RiddleError::Invalid("Kann-Stationen ungültig".into()));
        }
    }
    let (stations, secrets) = build_stations(specs, &opts)?;
    // Je Stationsanfang ein eigenes Teilgeheimnis; so verraten die Daten keine Ebenen.
    let mut shared: Vec<Option<SecretKey>> = vec![None; specs.len()];
    let opt = (!optional.is_empty()).then(|| {
        let mut o = Optional {
            stations: optional.clone(),
            miss,
            shares: Vec::new(),
        };
        for end in 1..=specs.len() {
            let (part, need) = o.part(end);
            let mut row = Vec::new();
            if need > 0 {
                let s = SecretKey::random();
                for (share, &i) in crate::places::split(s.as_bytes(), part.len(), need)
                    .iter()
                    .zip(part)
                {
                    row.push(hex::encode(xor(share, &mask(end, i, &secrets[i]))));
                }
                shared[end - 1] = Some(s);
            }
            o.shares.push(row);
        }
        o
    });
    // Jede Ebene muss mindestens eine richtige Antwort mehr verlangen als die darunter.
    let mut before = 0;
    for &end in level_ends {
        let needed = opt.as_ref().map_or(end, |o| {
            let (part, need) = o.part(end);
            end - part.len() + need
        });
        if needed <= before {
            return Err(RiddleError::Invalid(
                "Eine Ebene verlangt durch die Kann-Stationen nichts Zusätzliches: dort eine Pflicht-Station setzen.".into(),
            ));
        }
        before = needed;
    }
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
                let part: &[usize] = opt.as_ref().map_or(&[], |o| o.part(end).0);
                let mut refs: Vec<&SecretKey> = (0..end)
                    .filter(|i| !part.contains(i))
                    .map(|i| &secrets[i])
                    .collect();
                if end > 0 {
                    refs.extend(shared[end - 1].as_ref());
                }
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
    let opt = hidden.optional.as_ref();
    if let Some(o) = opt {
        let ok = o.stations.len() <= MAX_OPTIONAL
            && o.stations.windows(2).all(|w| w[0] < w[1])
            && o.stations.iter().all(|&i| i < n)
            && o.shares.len() == n;
        if !ok {
            return Err(RiddleError::Invalid("Kann-Stationen".into()));
        }
    }
    let product = |c: &Case| {
        c.stations
            .iter()
            .fold(1usize, |a, &i| a.saturating_mul(cand[i].len()))
    };
    // Kombinationen je Stationsanfang (0 = zu viele Stationen ohne Kandidaten)
    let mut counts = Vec::with_capacity(n);
    for end in 1..=n {
        let combos = cases(end, opt)
            .iter()
            .fold(0usize, |a, c| a.saturating_add(product(c)));
        if combos > public.max_combinations {
            return Ok(HiddenResult::TooManyCombinations {
                combinations: combos,
            });
        }
        counts.push(combos);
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
    // Gefundener Kandidat je Station der längsten Lösung
    let mut solved: Vec<Option<usize>> = vec![None; n];
    for end in (1..=n).rev() {
        let combos = counts[end - 1];
        if combos == 0 || exhausted {
            level_key(gate, &[], &salt, hidden.kdf)?;
            done += combos.max(1);
            progress(done.min(total), total);
            continue;
        }
        let before = done;
        'end: for case in cases(end, opt) {
            // Bekannte Kandidaten einer höheren Ebene nicht neu durchprobieren.
            let range: Vec<Vec<usize>> = case
                .stations
                .iter()
                .map(|&i| match solved[i] {
                    Some(k) => vec![k],
                    None => (0..cand[i].len()).collect(),
                })
                .collect();
            if range.iter().any(|r| r.is_empty()) {
                continue;
            }
            let mut idx = vec![0usize; range.len()];
            loop {
                let picked: Vec<usize> = idx.iter().zip(&range).map(|(&j, r)| r[j]).collect();
                let key_of = |p: usize| &cand[case.stations[p]][picked[p]];
                let mut refs: Vec<&SecretKey> = (0..case.required).map(key_of).collect();
                // Teilgeheimnis aus den gewählten Kann-Stationen zusammensetzen.
                let shared = match opt {
                    Some(o) if case.stations.len() > case.required => {
                        let part = o.part(end).0;
                        let mut shares = Vec::new();
                        for p in case.required..case.stations.len() {
                            let st = case.stations[p];
                            let enc: [u8; 32] = part
                                .iter()
                                .position(|&x| x == st)
                                .and_then(|x| o.shares[end - 1].get(x))
                                .and_then(|h| hex::decode(h).ok())
                                .and_then(|v| v.try_into().ok())
                                .ok_or_else(|| RiddleError::Invalid("Anteil".into()))?;
                            let x = part.iter().position(|&x| x == st).unwrap_or(0) + 1;
                            shares.push((x as u8, xor(&enc, &mask(end, st, key_of(p)))));
                        }
                        Some(SecretKey(crate::places::combine(&shares)))
                    }
                    _ => None,
                };
                refs.extend(shared.as_ref());
                let hit = try_slots(&level_key(gate, &refs, &salt, hidden.kdf)?);
                done += 1;
                progress(done.min(total), total);
                if !hit.is_empty() {
                    // Zwei Stationsanfänge können denselben Schlüssel haben (entbehrliche Station).
                    for o in hit {
                        if !areas.iter().any(|a| a.slot == o.slot) {
                            areas.push(o);
                        }
                    }
                    for (&st, &k) in case.stations.iter().zip(&picked) {
                        solved[st].get_or_insert(k);
                    }
                    break 'end;
                }
                let mut k = idx.len();
                loop {
                    if k == 0 {
                        continue 'end;
                    }
                    k -= 1;
                    idx[k] += 1;
                    if idx[k] < range[k].len() {
                        break;
                    }
                    idx[k] = 0;
                }
            }
        }
        done = before + combos;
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
