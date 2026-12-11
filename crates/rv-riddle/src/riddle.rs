//! Rätsel-Engine: Stationen definieren, Eingaben in Kandidaten übersetzen,
//! den Tresor über den Rätsel-Slot entsperren.
//!
//! Ablauf beim Entsperren:
//! 1. Jede Station erzeugt aus der Eingabe eine kleine Liste von Kandidaten
//!    (z. B. die Inhaltswörter eines Satzes).
//! 2. Jeder Kandidat wird mit einem leichten Argon2id zu einem Stationsgeheimnis.
//! 3. Ein kurzer Prüfwert (`tag_bits`, 0–6 Bit) sortiert die meisten falschen Kandidaten aus.
//!    Er verrät absichtlich nur wenige Bit – ein Angreifer kann eine Station damit nie
//!    sicher bestätigen.
//! 4. Alle Kombinationen der verbleibenden Kandidaten werden mit dem harten Argon2id
//!    des Rätsel-Slots probiert. Erst hier zeigt sich, ob das ganze Rätsel stimmt.

use crate::normalize::{canonical_phrase, content_words};
use crate::thesaurus::Thesaurus;
use rv_core::crypto::{argon2id, random_array, sha256, SecretKey};
use rv_core::{Error, Header, KdfParams, SlotKind};
use serde::{Deserialize, Serialize};

pub const RIDDLE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerMode {
    /// Gleicher Wortstamm genügt ("Hunde" = "Hund").
    Exact,
    /// Zusätzlich Synonyme laut Thesaurus ("Meer" = "Ozean").
    Synonyms,
}

/// Öffentliche Beschreibung einer Station (steht unverschlüsselt im Header).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationKind {
    /// Aus `images` genau `pick` Bilder anklicken, optional in der richtigen Reihenfolge.
    ImageSequence {
        images: Vec<String>,
        pick: usize,
        ordered: bool,
    },
    /// Eine Stelle in einem Bild antippen. Das Bild wird in `cols` × `rows` Felder geteilt.
    ImagePoint { image: String, cols: u32, rows: u32 },
    /// Frage in normalen Worten beantworten. `words`: höchste Anzahl Schlüsselwörter
    /// einer richtigen Antwort (1–3).
    Question {
        text: String,
        mode: AnswerMode,
        words: u8,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Station {
    #[serde(flatten)]
    pub kind: StationKind,
    /// Optionaler Hinweis, der unter der Station angezeigt wird.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    pub salt: String,
    pub tag_bits: u8,
    pub tag: u32,
    /// Je richtiger Antwort ein Slot: Stationsgeheimnis XOR Argon2(Antwort).
    pub slots: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiddlePublic {
    pub version: u32,
    pub station_kdf: KdfParams,
    pub stations: Vec<Station>,
    /// Höchstzahl der Kombinationen, die beim Entsperren probiert werden.
    pub max_combinations: usize,
    /// Optionales Versuchslimit für das ganze Rätsel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<AttemptPolicy>,
    /// Ebenen: Ende (exklusiv) der Stationen jeder Ebene, aufsteigend; letzte = Anzahl Stationen.
    /// Leer = eine einzige Ebene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<usize>,
}

impl RiddlePublic {
    /// Stationsende je Ebene (mindestens eine Ebene).
    pub fn level_ends(&self) -> Vec<usize> {
        if self.levels.is_empty() {
            vec![self.stations.len()]
        } else {
            self.levels.clone()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnExhausted {
    /// Rätsel-Slot löschen: danach öffnet nur noch der Notfall-Code.
    Wipe,
    /// Sperren, bis der Notfall-Code eingegeben wird (setzt den Zähler zurück).
    Lock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptPolicy {
    pub max: u32,
    pub on_exhausted: OnExhausted,
}

/// Was der Ersteller als richtige Lösung hinterlegt (wird nie gespeichert).
#[derive(Debug, Clone)]
pub enum Solution {
    /// Indizes der Bilder (in Klick-Reihenfolge, falls `ordered`).
    ImageSequence(Vec<usize>),
    /// Punkt im Bild, relativ (0.0–1.0).
    ImagePoint { x: f32, y: f32 },
    /// Schlüssel der richtigen Antworten, siehe [`question_keys`]. Mehr als eine Antwort
    /// macht die Station einzeln angreifbar (siehe Konzept).
    Question(Vec<String>),
}

/// Eingabe beim Entsperren.
#[derive(Debug, Clone)]
pub enum Input {
    ImageSequence(Vec<usize>),
    ImagePoint {
        x: f32,
        y: f32,
    },
    /// Freier Text.
    Question(String),
}

/// Eine Station, wie sie der Ersteller-Assistent anlegt.
#[derive(Debug, Clone)]
pub struct StationSpec {
    pub kind: StationKind,
    pub hint: String,
    pub solution: Solution,
}

#[derive(Debug, Clone, Copy)]
pub struct BuildOptions {
    pub station_kdf: KdfParams,
    pub riddle_kdf: KdfParams,
    pub tag_bits_question: u8,
    pub tag_bits_point: u8,
    pub max_combinations: usize,
    pub attempts: Option<AttemptPolicy>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            station_kdf: KdfParams {
                m_kib: 32 * 1024,
                t: 2,
                p: 1,
            },
            riddle_kdf: KdfParams::RIDDLE_DEFAULT,
            tag_bits_question: 4,
            tag_bits_point: 3,
            max_combinations: 64,
            attempts: None,
        }
    }
}

impl BuildOptions {
    pub fn for_tests() -> Self {
        BuildOptions {
            station_kdf: KdfParams::TEST,
            riddle_kdf: KdfParams::TEST,
            ..Default::default()
        }
    }
}

#[derive(Debug)]
pub enum RiddleError {
    Invalid(String),
    Crypto(Error),
}

impl std::fmt::Display for RiddleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RiddleError::Invalid(s) => write!(f, "Rätsel ungültig: {s}"),
            RiddleError::Crypto(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for RiddleError {}
impl From<Error> for RiddleError {
    fn from(e: Error) -> Self {
        RiddleError::Crypto(e)
    }
}

/// Mögliche Lösungsschlüssel für einen vom Ersteller eingegebenen Begriff.
/// Bei `Exact` genau einer; bei `Synonyms` einer je Synonymgruppe (Ersteller wählt).
pub fn question_keys(concept: &str, mode: AnswerMode, thesaurus: &Thesaurus) -> Vec<String> {
    let c = canonical_phrase(concept);
    if c.is_empty() {
        return vec![];
    }
    match mode {
        AnswerMode::Exact => vec![format!("stem:{c}")],
        AnswerMode::Synonyms => thesaurus.keys_for_canonical(&c),
    }
}

fn cell_of(v: f32, n: u32) -> u32 {
    ((v.clamp(0.0, 0.999_999) * n as f32) as u32).min(n - 1)
}

/// Kandidaten-Material einer Station für eine Eingabe, wahrscheinlichste zuerst.
pub fn candidates(kind: &StationKind, input: &Input, thesaurus: &Thesaurus) -> Vec<String> {
    match (kind, input) {
        (
            StationKind::ImageSequence {
                images,
                pick,
                ordered,
            },
            Input::ImageSequence(sel),
        ) => {
            if sel.len() != *pick || sel.iter().any(|&i| i >= images.len()) {
                return vec![];
            }
            let mut s = sel.clone();
            if !ordered {
                s.sort_unstable();
            }
            let joined: Vec<String> = s.iter().map(|i| i.to_string()).collect();
            vec![format!("img:{}", joined.join(","))]
        }
        (StationKind::ImagePoint { cols, rows, .. }, Input::ImagePoint { x, y }) => {
            // Getroffenes Feld zuerst, dann Nachbarn, wenn der Punkt nahe am Rand liegt.
            const MARGIN: f32 = 0.3;
            let (fx, fy) = (
                x.clamp(0.0, 1.0) * *cols as f32,
                y.clamp(0.0, 1.0) * *rows as f32,
            );
            let (cx, cy) = (cell_of(*x, *cols), cell_of(*y, *rows));
            let near = |f: f32, c: u32, n: u32| -> Vec<u32> {
                let frac = f - c as f32;
                let mut v = vec![c];
                if frac < MARGIN && c > 0 {
                    v.push(c - 1);
                }
                if frac > 1.0 - MARGIN && c + 1 < n {
                    v.push(c + 1);
                }
                v
            };
            let mut out = Vec::new();
            for &ix in &near(fx, cx, *cols) {
                for &iy in &near(fy, cy, *rows) {
                    out.push(format!("pt:{ix},{iy}"));
                }
            }
            out
        }
        (StationKind::Question { mode, words, .. }, Input::Question(text)) => {
            let w = content_words(text);
            let syn = *mode == AnswerMode::Synonyms;
            // Einheiten (Wort, Paar, Dreier) mit Angabe, ob sie als ganze Antwort zählen
            // (`stem:`) oder nur im Thesaurus nachgeschlagen werden. Thesaurus-Begriffe haben
            // bis zu zwei Wörter ("Baltisches Meer" = "Ostsee"), deshalb im Synonym-Modus
            // Paare immer nachschlagen, auch wenn die Antwort selbst nur ein Wort hat.
            let mut units: Vec<(String, bool)> = w.iter().map(|x| (x.clone(), true)).collect();
            if *words >= 2 || syn {
                for i in 0..w.len() {
                    for j in i + 1..w.len() {
                        let mut pair = [w[i].clone(), w[j].clone()];
                        pair.sort();
                        units.push((pair.join(" "), *words >= 2));
                        if *words >= 3 {
                            for k in j + 1..w.len() {
                                let mut tri = [w[i].clone(), w[j].clone(), w[k].clone()];
                                tri.sort();
                                units.push((tri.join(" "), true));
                            }
                        }
                    }
                }
            }
            let mut out: Vec<String> = Vec::new();
            let mut push = |k: String| {
                if !out.contains(&k) {
                    out.push(k);
                }
            };
            for (u, whole) in units {
                // Im Synonym-Modus zuerst die Thesaurus-Gruppen, dann das Wort selbst:
                // eigene Synonyme ohne Thesaurus-Eintrag sind als `stem:` hinterlegt.
                if syn {
                    for k in thesaurus.keys_for_canonical(&u) {
                        push(k);
                    }
                }
                if whole {
                    push(format!("stem:{u}"));
                }
            }
            out
        }
        _ => vec![],
    }
}

/// Prüft ohne Kryptografie, ob ein Beispielsatz zur hinterlegten Lösung passen würde
/// (für den Ersteller-Assistenten: „Antwort testen“).
pub fn answer_would_match(
    kind: &StationKind,
    keys: &[String],
    text: &str,
    thesaurus: &Thesaurus,
) -> bool {
    candidates(kind, &Input::Question(text.to_string()), thesaurus)
        .iter()
        .any(|c| keys.contains(c))
}

fn xor32(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut o = [0u8; 32];
    for i in 0..32 {
        o[i] = a[i] ^ b[i];
    }
    o
}

fn station_secret(material: &str, salt: &[u8], kdf: KdfParams) -> Result<SecretKey, Error> {
    argon2id(material.as_bytes(), salt, kdf.m_kib, kdf.t, kdf.p)
}

fn tag_of(secret: &SecretKey, bits: u8) -> u32 {
    if bits == 0 {
        return 0;
    }
    let h = sha256(&[b"rv/station-tag", secret.as_bytes()]);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]]) & ((1u32 << bits) - 1)
}

/// Kombiniertes Geheimnis für den Rätsel-Slot aus Stationsgeheimnissen (öffentlich für Ebenen).
pub fn combine(secrets: &[&SecretKey]) -> [u8; 32] {
    let parts: Vec<&[u8]> = secrets.iter().map(|s| s.as_bytes().as_slice()).collect();
    let mut all: Vec<&[u8]> = vec![b"rv/riddle-combine/v1"];
    all.extend(parts);
    sha256(&all)
}

fn validate(spec: &StationSpec) -> Result<(), RiddleError> {
    let bad = |s: &str| Err(RiddleError::Invalid(s.into()));
    match (&spec.kind, &spec.solution) {
        (
            StationKind::ImageSequence {
                images,
                pick,
                ordered,
            },
            Solution::ImageSequence(sel),
        ) => {
            if *pick == 0 || *pick > images.len() || sel.len() != *pick {
                return bad("Anzahl der Bilder passt nicht");
            }
            if sel.iter().any(|&i| i >= images.len()) {
                return bad("Bild-Index außerhalb");
            }
            let mut s = sel.clone();
            s.sort_unstable();
            s.dedup();
            if s.len() != sel.len() {
                return bad("Bild doppelt gewählt");
            }
            let _ = ordered;
        }
        (StationKind::ImagePoint { cols, rows, .. }, Solution::ImagePoint { x, y }) => {
            if *cols == 0 || *rows == 0 || !(0.0..=1.0).contains(x) || !(0.0..=1.0).contains(y) {
                return bad("Bildpunkt ungültig");
            }
        }
        (StationKind::Question { words, text, .. }, Solution::Question(keys)) => {
            if text.trim().is_empty() || keys.is_empty() || !(1..=3).contains(words) {
                return bad("Frage ungültig");
            }
            for key in keys {
                let n = key
                    .split_once(':')
                    .map(|(_, k)| k.split(' ').count())
                    .unwrap_or(0);
                if n == 0 || n > *words as usize {
                    return bad("Anzahl der Schlüsselwörter passt nicht zur Antwort");
                }
            }
        }
        _ => return bad("Lösung passt nicht zum Stationstyp"),
    }
    Ok(())
}

/// Erstellt das öffentliche Rätsel und setzt den Rätsel-Slot im Header (eine Ebene).
pub fn build(
    header: &mut Header,
    master: &SecretKey,
    specs: &[StationSpec],
    opts: BuildOptions,
) -> Result<(), RiddleError> {
    build_levels(
        std::slice::from_mut(header),
        std::slice::from_ref(master),
        specs,
        &[specs.len()],
        opts,
    )
}

/// Wie [`build`], aber mit Ebenen: `headers[k]`/`masters[k]` gehören zu Ebene k, deren
/// Stationen `0..level_ends[k]` sind. Jede Ebene bekommt einen eigenen Rätsel-Slot, der
/// alle Stationen bis einschließlich ihrer eigenen braucht.
pub fn build_levels(
    headers: &mut [Header],
    masters: &[SecretKey],
    specs: &[StationSpec],
    level_ends: &[usize],
    opts: BuildOptions,
) -> Result<(), RiddleError> {
    if specs.is_empty() {
        return Err(RiddleError::Invalid("keine Stationen".into()));
    }
    if level_ends.is_empty()
        || headers.len() != level_ends.len()
        || masters.len() != level_ends.len()
        || level_ends.windows(2).any(|w| w[0] >= w[1])
        || level_ends[0] == 0
        || *level_ends.last().unwrap() != specs.len()
    {
        return Err(RiddleError::Invalid("Ebenen-Einteilung ungültig".into()));
    }
    let mut stations = Vec::new();
    let mut secrets = Vec::new();
    for spec in specs {
        validate(spec)?;
        let materials: Vec<String> = match &spec.solution {
            Solution::ImageSequence(sel) => {
                let StationKind::ImageSequence { ordered, .. } = &spec.kind else {
                    unreachable!()
                };
                let mut s = sel.clone();
                if !ordered {
                    s.sort_unstable();
                }
                let joined: Vec<String> = s.iter().map(|i| i.to_string()).collect();
                vec![format!("img:{}", joined.join(","))]
            }
            Solution::ImagePoint { x, y } => {
                let StationKind::ImagePoint { cols, rows, .. } = &spec.kind else {
                    unreachable!()
                };
                vec![format!("pt:{},{}", cell_of(*x, *cols), cell_of(*y, *rows))]
            }
            Solution::Question(keys) => {
                let mut k = keys.clone();
                k.sort();
                k.dedup();
                k
            }
        };
        // Mit mehreren Antworten ist die Station ohnehin einzeln prüfbar; dann darf der
        // Prüfwert lang sein und spart beim Entsperren viele Kombinationen.
        let tag_bits = if materials.len() > 1 {
            16
        } else {
            match spec.kind {
                StationKind::ImageSequence { .. } => 0,
                StationKind::ImagePoint { .. } => opts.tag_bits_point,
                StationKind::Question { .. } => opts.tag_bits_question,
            }
            .min(6)
        };
        let salt: [u8; 16] = random_array();
        let secret = SecretKey::random();
        let mut slots = Vec::new();
        for m in &materials {
            let k = station_secret(m, &salt, opts.station_kdf)?;
            slots.push(hex::encode(xor32(secret.as_bytes(), k.as_bytes())));
        }
        // Reihenfolge der Slots verrät nichts (sortiert nach Inhalt).
        slots.sort();
        stations.push(Station {
            kind: spec.kind.clone(),
            hint: spec.hint.clone(),
            salt: hex::encode(salt),
            tag_bits,
            tag: tag_of(&secret, tag_bits),
            slots,
        });
        secrets.push(secret);
    }
    let public = RiddlePublic {
        version: RIDDLE_VERSION,
        station_kdf: opts.station_kdf,
        stations,
        max_combinations: opts.max_combinations,
        attempts: opts.attempts,
        levels: if level_ends.len() > 1 {
            level_ends.to_vec()
        } else {
            vec![]
        },
    };
    let json = serde_json::to_value(&public).map_err(|e| RiddleError::Invalid(e.to_string()))?;
    for ((header, master), &end) in headers.iter_mut().zip(masters).zip(level_ends) {
        header.riddle = json.clone();
        let refs: Vec<&SecretKey> = secrets[..end].iter().collect();
        header.set_slot(master, SlotKind::Riddle, &combine(&refs), opts.riddle_kdf)?;
    }
    Ok(())
}

pub fn public_of(header: &Header) -> Result<RiddlePublic, RiddleError> {
    let p: RiddlePublic = serde_json::from_value(header.riddle.clone())
        .map_err(|e| RiddleError::Invalid(e.to_string()))?;
    if p.version != RIDDLE_VERSION {
        return Err(RiddleError::Invalid(format!("Version {}", p.version)));
    }
    Ok(p)
}

/// Kandidaten je Station nach Prüfwert-Filter (für Anzeige/Diagnose und zum Entsperren).
pub fn filtered_candidates(
    public: &RiddlePublic,
    inputs: &[Input],
    thesaurus: &Thesaurus,
) -> Result<Vec<Vec<SecretKey>>, RiddleError> {
    if inputs.len() != public.stations.len() {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    filtered_candidates_from(public, 0, inputs, thesaurus)
}

/// Kandidaten für die Stationen `first..first+inputs.len()`.
pub fn filtered_candidates_from(
    public: &RiddlePublic,
    first: usize,
    inputs: &[Input],
    thesaurus: &Thesaurus,
) -> Result<Vec<Vec<SecretKey>>, RiddleError> {
    if first + inputs.len() > public.stations.len() {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    let mut per_station = Vec::new();
    for (st, inp) in public.stations[first..].iter().zip(inputs) {
        let salt = hex::decode(&st.salt).map_err(|e| RiddleError::Invalid(e.to_string()))?;
        let slots: Vec<[u8; 32]> = st
            .slots
            .iter()
            .map(|h| hex::decode(h).ok().and_then(|v| v.try_into().ok()))
            .collect::<Option<_>>()
            .ok_or_else(|| RiddleError::Invalid("Slot".into()))?;
        let mut keep: Vec<SecretKey> = Vec::new();
        for m in candidates(&st.kind, inp, thesaurus) {
            let k = station_secret(&m, &salt, public.station_kdf)?;
            for slot in &slots {
                let s = SecretKey(xor32(slot, k.as_bytes()));
                if tag_of(&s, st.tag_bits) == st.tag
                    && !keep.iter().any(|x| x.as_bytes() == s.as_bytes())
                {
                    keep.push(s);
                }
            }
        }
        per_station.push(keep);
    }
    Ok(per_station)
}

/// Ergebnis eines Entsperrversuchs.
pub enum UnlockResult {
    Unlocked(SecretKey),
    /// Rätsel nicht gelöst. `tried` Kombinationen wurden geprüft.
    Failed {
        tried: usize,
    },
    /// Zu viele Kombinationen – der Nutzer soll Antworten kürzer fassen. Zählt nicht als Versuch.
    TooManyCombinations {
        combinations: usize,
    },
    /// `before_attempt` hat den Versuch abgelehnt (z. B. Versuchslimit erreicht).
    Refused,
}

/// Versucht, den Master-Key über den Rätsel-Slot zu gewinnen.
/// `progress(geprüft, gesamt)` wird nach jeder harten Berechnung aufgerufen.
pub fn unlock(
    header: &Header,
    inputs: &[Input],
    thesaurus: &Thesaurus,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<UnlockResult, RiddleError> {
    unlock_with(header, inputs, thesaurus, progress, &mut || true)
}

/// Wie [`unlock`], ruft aber `before_attempt` auf, sobald feststeht, dass ein echter
/// Versuch stattfindet (also nicht bei „zu viele Kombinationen“). Gibt es `false` zurück,
/// wird abgebrochen.
pub fn unlock_with(
    header: &Header,
    inputs: &[Input],
    thesaurus: &Thesaurus,
    progress: &mut dyn FnMut(usize, usize),
    before_attempt: &mut dyn FnMut() -> bool,
) -> Result<UnlockResult, RiddleError> {
    let public = public_of(header)?;
    if inputs.len() != public.stations.len() {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    let last = public.level_ends().len() - 1;
    Ok(
        match unlock_level(
            header,
            last,
            &[],
            inputs,
            thesaurus,
            progress,
            before_attempt,
        )? {
            LevelResult::Unlocked { master, .. } => UnlockResult::Unlocked(master),
            LevelResult::Failed { tried } => UnlockResult::Failed { tried },
            LevelResult::TooManyCombinations { combinations } => {
                UnlockResult::TooManyCombinations { combinations }
            }
            LevelResult::Refused => UnlockResult::Refused,
        },
    )
}

/// Ergebnis beim Entsperren einer Ebene.
pub enum LevelResult {
    /// `secrets`: Stationsgeheimnisse aller Stationen bis zum Ende dieser Ebene – damit
    /// lässt sich die nächste Ebene öffnen, ohne die bisherigen Stationen erneut zu prüfen.
    Unlocked {
        master: SecretKey,
        secrets: Vec<SecretKey>,
    },
    Failed {
        tried: usize,
    },
    TooManyCombinations {
        combinations: usize,
    },
    Refused,
}

/// Entsperrt Ebene `level` (Header dieser Ebene). `known` sind die Stationsgeheimnisse der
/// bereits gelösten Stationen `0..known.len()`; `inputs` die Eingaben für die übrigen
/// Stationen bis zum Ende der Ebene.
pub fn unlock_level(
    header: &Header,
    level: usize,
    known: &[SecretKey],
    inputs: &[Input],
    thesaurus: &Thesaurus,
    progress: &mut dyn FnMut(usize, usize),
    before_attempt: &mut dyn FnMut() -> bool,
) -> Result<LevelResult, RiddleError> {
    let public = public_of(header)?;
    let ends = public.level_ends();
    let end = *ends
        .get(level)
        .ok_or_else(|| RiddleError::Invalid("Ebene".into()))?;
    if known.len() + inputs.len() != end {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    let per_station = filtered_candidates_from(&public, known.len(), inputs, thesaurus)?;
    if per_station.iter().any(|c| c.is_empty()) {
        if !before_attempt() {
            return Ok(LevelResult::Refused);
        }
        // Mindestens eine Station hat sicher keinen passenden Kandidaten. Wir verraten nicht,
        // welche – trotzdem eine harte Berechnung, damit die Antwortzeit nichts verrät.
        let _ = header.unlock(SlotKind::Riddle, &[0u8; 32]);
        return Ok(LevelResult::Failed { tried: 0 });
    }
    let total = per_station
        .iter()
        .map(|c| c.len())
        .try_fold(1usize, |a, n| a.checked_mul(n));
    let total = match total {
        Some(t) if t <= public.max_combinations => t,
        Some(t) => return Ok(LevelResult::TooManyCombinations { combinations: t }),
        None => {
            return Ok(LevelResult::TooManyCombinations {
                combinations: usize::MAX,
            })
        }
    };
    if !before_attempt() {
        return Ok(LevelResult::Refused);
    }
    let mut idx = vec![0usize; per_station.len()];
    for n in 0..total {
        let mut combo: Vec<&SecretKey> = known.iter().collect();
        combo.extend(idx.iter().zip(&per_station).map(|(&i, c)| &c[i]));
        match header.unlock(SlotKind::Riddle, &combine(&combo)) {
            Ok(master) => {
                let secrets = combo.into_iter().cloned().collect();
                return Ok(LevelResult::Unlocked { master, secrets });
            }
            Err(Error::WrongKey) => {}
            Err(e) => return Err(e.into()),
        }
        progress(n + 1, total);
        // nächste Kombination (gemischtes Zahlensystem, letzte Station zuerst)
        for k in (0..idx.len()).rev() {
            idx[k] += 1;
            if idx[k] < per_station[k].len() {
                break;
            }
            idx[k] = 0;
        }
    }
    Ok(LevelResult::Failed { tried: total })
}

/// Grobe Stärke-Schätzung in Bit (gegen einen Angreifer, der die Fragen kennt).
#[derive(Debug, Clone)]
pub struct Strength {
    pub per_station: Vec<f64>,
    pub total_bits: f64,
    pub rating: &'static str,
}

/// `question_bits`: angenommene Ratbarkeit einer Antwort (Fremder ~14, Bekannter ~8).
/// `answers[i]`: Anzahl richtiger Antworten der Station i (bei Bildern 1).
pub fn estimate_strength(kinds: &[StationKind], answers: &[usize], question_bits: f64) -> Strength {
    let log2_fact_ratio =
        |n: usize, k: usize| -> f64 { ((n - k + 1)..=n).map(|x| (x as f64).log2()).sum() };
    let per: Vec<f64> = kinds
        .iter()
        .enumerate()
        .map(|(i, k)| match k {
            StationKind::ImageSequence {
                images,
                pick,
                ordered,
            } => {
                let n = images.len();
                let k = (*pick).min(n);
                let perm = log2_fact_ratio(n, k);
                if *ordered {
                    perm
                } else {
                    perm - (1..=k).map(|x| (x as f64).log2()).sum::<f64>()
                }
            }
            // Toleranz kostet ca. 1 Bit; der Prüfwert verrät 3 Bit, aber erst nach Argon2.
            StationKind::ImagePoint { cols, rows, .. } => ((*cols * *rows) as f64).log2() - 1.0,
            // Mehrere Antworten: Station einzeln knackbar, trägt praktisch nichts bei.
            StationKind::Question { .. } if answers.get(i).copied().unwrap_or(1) > 1 => 1.0,
            StationKind::Question { words, mode, .. } => {
                let base = question_bits * *words as f64;
                if *mode == AnswerMode::Synonyms {
                    base - 1.5
                } else {
                    base
                }
            }
        })
        .map(|b| b.max(0.0))
        .collect();
    let total: f64 = per.iter().sum();
    let rating = match total as u32 {
        0..=39 => "schwach",
        40..=59 => "mittel",
        60..=79 => "stark",
        _ => "sehr stark",
    };
    Strength {
        per_station: per,
        total_bits: total,
        rating,
    }
}

/// Stärke je Ebene: Weil eine geöffnete Ebene bestätigt, dass ihre Stationen stimmen,
/// zählt für jede Ebene nur die Stärke ihrer *eigenen* Stationen.
pub fn estimate_levels(
    kinds: &[StationKind],
    answers: &[usize],
    level_ends: &[usize],
    question_bits: f64,
) -> Vec<Strength> {
    let all = estimate_strength(kinds, answers, question_bits);
    let mut out = Vec::new();
    let mut start = 0;
    for &end in level_ends {
        let per: Vec<f64> =
            all.per_station[start.min(end)..end.min(all.per_station.len())].to_vec();
        let total: f64 = per.iter().sum();
        let rating = match total as u32 {
            0..=39 => "schwach",
            40..=59 => "mittel",
            60..=79 => "stark",
            _ => "sehr stark",
        };
        out.push(Strength {
            per_station: per,
            total_bits: total,
            rating,
        });
        start = end;
    }
    out
}
