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

use crate::normalize::{canonical_phrase, case_phrase, case_words, content_words};
use crate::thesaurus::Thesaurus;
use rv_core::crypto::{argon2id, random_array, sha256, SecretKey};
use rv_core::{Error, Header, KdfParams, SlotKind};
use serde::{Deserialize, Serialize};

pub const RIDDLE_VERSION: u32 = 1;

/// Höchstzahl der Schlüsselwörter einer Antwort.
pub const MAX_WORDS: u8 = 8;
/// Bild-Stationen: so viele Bilder sind erlaubt.
pub const MIN_IMAGES: usize = 2;
pub const MAX_IMAGES: usize = 25;
/// Höchstzahl vorgegebener Antworten einer Auswahlfrage
pub const MAX_CHOICES: usize = 12;
/// Höchstzahl der Kandidaten einer Station beim Entsperren (jeder kostet ein Argon2).
pub const MAX_CANDIDATES: usize = 160;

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
    /// Ort auf einer Weltkarte antippen. `cell`: Kantenlänge eines Rasterfelds in
    /// Web-Mercator-Metern (EPSG:3857), siehe [`geo_cell_for`].
    GeoPoint { cell: f64 },
    /// Ort in einem eigenen Bild (z. B. Karten-Screenshot, offline) mit Radius.
    /// `cell`: Feldgröße als Anteil der Bildbreite (= Radius), `aspect`: Höhe / Breite.
    ImageRadius {
        image: String,
        cell: f32,
        aspect: f32,
    },
    /// Ortsrätsel mit bis zu 8 Orten, von denen `need` getroffen werden müssen (siehe
    /// [`crate::places`]). `image`: Kartenbild (offline), sonst Online-Karte.
    Places {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        #[serde(default = "one_f32")]
        aspect: f32,
        need: usize,
        places: Vec<crate::places::PlacePub>,
        kdf: KdfParams,
    },
    /// Zuordnen: jedem linken Element das richtige rechte zuordnen (rechts mit Ablenkern),
    /// oder jedes linke Element auf einem Kartenbild platzieren (`map`). `need` von `left`
    /// Paaren müssen stimmen. Einträge: Bild-Dateiname oder "" (Wort im Manifest).
    Match {
        left: Vec<String>,
        #[serde(default)]
        right: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        map: Option<MatchMap>,
        need: usize,
        #[serde(default)]
        shares: Vec<crate::places::SealedShare>,
        #[serde(default)]
        slot_bits: u8,
        #[serde(default = "default_kdf")]
        kdf: KdfParams,
    },
    /// Melodie summen: `notes` Töne; gespeichert wird nur der grobe Tonverlauf.
    Melody { notes: usize },
    /// Rhythmus klopfen: `taps` Schläge; gespeichert werden grobe Abstands-Stufen.
    Rhythm { taps: usize },
    /// Auswahlfrage: aus `count` vorgegebenen Antworten genau `pick` richtige anklicken.
    /// Frage und Antworttexte stehen bei Sticks mit Start-Passwort im Manifest.
    Choice {
        count: usize,
        /// Anzahl richtiger Antworten; 0 = wird nicht verraten (siehe `hidden`).
        pick: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
        /// Anzahl der richtigen Antworten nicht verraten: Man darf beliebig viele anklicken.
        #[serde(default, skip_serializing_if = "is_false")]
        hidden: bool,
    },
    /// Frage in normalen Worten beantworten. `words`: höchste Anzahl Schlüsselwörter
    /// einer richtigen Antwort (1–[`MAX_WORDS`]).
    Question {
        text: String,
        mode: AnswerMode,
        words: u8,
        /// Ab 4 Schlüsselwörtern: Wortanzahlen der hinterlegten Antworten. Beim Entsperren
        /// werden nur Wortgruppen dieser Größen probiert (sonst zu viele Kombinationen).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<u8>,
        /// Groß-/Kleinschreibung beachten: Wörter müssen genau so geschrieben sein
        /// (Schlüssel `word:`). Synonyme sind dann aus.
        #[serde(default, skip_serializing_if = "is_false")]
        case: bool,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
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
    /// Start-Passwort (neue Sticks). Fehlt bei alten Sticks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<crate::gate::GatePublic>,
    /// Optionales Versuchslimit für das ganze Rätsel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<AttemptPolicy>,
    /// Ebenen: Ende (exklusiv) der Stationen jeder Ebene, aufsteigend; letzte = Anzahl Stationen.
    /// Leer = eine einzige Ebene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<usize>,
    /// Neue Sticks: verborgene Ebenen (siehe [`crate::hidden`]); `levels` bleibt dann leer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<crate::hidden::HiddenPublic>,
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
    /// Ort (Grad)
    GeoPoint { lat: f64, lon: f64 },
    /// Indizes der richtigen Antworten einer Auswahlfrage
    Choice(Vec<usize>),
    /// Orte eines Ortsrätsels: (lat, lon) bzw. relative Bildpunkte (x, y)
    Places(Vec<(f64, f64)>),
    /// Zuordnen: je linkem Element der Index rechts bzw. der Punkt im Kartenbild
    Match {
        pairs: Vec<usize>,
        points: Vec<(f64, f64)>,
    },
    /// Stufen des Tonverlaufs (siehe [`melody_class`]), eine weniger als Töne
    Melody(Vec<i8>),
    /// Stufen der Abstände (siehe [`rhythm_class`]), eine weniger als Schläge
    Rhythm(Vec<i8>),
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
    /// Ort (Grad)
    GeoPoint {
        lat: f64,
        lon: f64,
    },
    /// Angeklickte Antworten einer Auswahlfrage
    Choice(Vec<usize>),
    /// Markierungen eines Ortsrätsels (ohne Zuordnung zu den Orten)
    Places(Vec<(f64, f64)>),
    /// Zuordnungen (None = offen gelassen)
    Match {
        pairs: Vec<Option<usize>>,
        points: Vec<Option<(f64, f64)>>,
    },
    /// Gesummte Halbtonschritte zwischen den Tönen
    Melody(Vec<f32>),
    /// Geklopfte Abstände in ms
    Rhythm(Vec<f32>),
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

/// Lösungsschlüssel mit Groß-/Kleinschreibung (Wörter genau wie geschrieben).
pub fn question_key_case(concept: &str) -> Option<String> {
    let c = case_phrase(concept);
    (!c.is_empty()).then(|| format!("word:{c}"))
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

/// Web-Mercator-Koordinaten (EPSG:3857) in Metern.
pub fn geo_mercator(lat: f64, lon: f64) -> (f64, f64) {
    const R: f64 = 6_378_137.0;
    let lat = lat.clamp(-85.0, 85.0).to_radians();
    let x = R * lon.clamp(-180.0, 180.0).to_radians();
    let y = R * (std::f64::consts::FRAC_PI_4 + lat / 2.0).tan().ln();
    (x, y)
}

/// Rasterfeld-Größe in Mercator-Metern: ein Feld ist so groß wie der Radius. Am
/// Breitengrad `lat` sind Mercator-Meter um 1/cos(lat) gestreckt.
pub fn geo_cell_for(radius_m: f64, lat: f64) -> f64 {
    let stretch = 1.0 / lat.clamp(-85.0, 85.0).to_radians().cos();
    (radius_m.max(1.0) * stretch).clamp(1.0, 1e7)
}

fn geo_cell(lat: f64, lon: f64, cell: f64) -> (i64, i64) {
    let (x, y) = geo_mercator(lat, lon);
    ((x / cell).floor() as i64, (y / cell).floor() as i64)
}

/// Alle Rasterfelder, die höchstens ein Feld (= Radius) vom Punkt entfernt sind, nächste
/// zuerst: Ein Klick bis zum Radius neben dem Ziel zählt sicher, bis etwa doppelt so weit
/// manchmal.
fn near_cells(prefix: &str, x: f64, y: f64, cell: f64) -> Vec<String> {
    let (hx, hy) = ((x / cell).floor() as i64, (y / cell).floor() as i64);
    let gap = |v: f64, i: i64| -> f64 {
        let (lo, hi) = (i as f64 * cell, (i + 1) as f64 * cell);
        (lo - v).max(v - hi).max(0.0)
    };
    let mut near: Vec<(f64, i64, i64)> = Vec::new();
    for ix in hx - 1..=hx + 1 {
        for iy in hy - 1..=hy + 1 {
            let d = gap(x, ix).hypot(gap(y, iy));
            if d <= cell {
                near.push((d, ix, iy));
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.iter()
        .map(|(_, ix, iy)| format!("{prefix}:{ix},{iy}"))
        .collect()
}

/// Bildpunkt (relativ 0–1) in Einheiten der Bildbreite, damit Felder quadratisch sind.
fn image_radius_xy(x: f32, y: f32, aspect: f32) -> (f64, f64) {
    (
        x.clamp(0.0, 1.0) as f64,
        y.clamp(0.0, 1.0) as f64 * aspect as f64,
    )
}

fn one_f32() -> f32 {
    1.0
}

fn default_kdf() -> KdfParams {
    KdfParams::TEST
}

/// Kartenbild beim Zuordnen „zu Ort“: Feldgröße (Anteil der Bildbreite) je linkem Element.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchMap {
    pub image: String,
    pub aspect: f32,
    pub cells: Vec<f64>,
}

/// Höchstzahl Paare beim Zuordnen / rechte Elemente
pub const MAX_MATCH_LEFT: usize = 8;
pub const MAX_MATCH_RIGHT: usize = 16;
/// Melodie/Rhythmus: erlaubte Länge
pub const MIN_NOTES: usize = 8;
pub const MAX_NOTES: usize = 24;
/// Höchstens so viele unsichere Stellen werden beim Summen/Klopfen doppelt probiert (2^n Kandidaten)
const MAX_AMBIGUOUS: usize = 4;

/// Tonverlauf: Halbtonschritt → Stufe -2..2 (großer/kleiner Schritt ab, gleich, auf).
pub fn melody_class(d: f32) -> i8 {
    if d <= -2.5 {
        -2
    } else if d <= -0.75 {
        -1
    } else if d < 0.75 {
        0
    } else if d < 2.5 {
        1
    } else {
        2
    }
}

/// Rhythmus: Abstand im Verhältnis zum kürzesten → Stufe 1 (kurz), 2 (doppelt), 3 (lang).
pub fn rhythm_class(r: f32) -> i8 {
    if r < 1.5 {
        1
    } else if r < 2.5 {
        2
    } else {
        3
    }
}

/// Abstände (ms) → Verhältnisse zum kürzesten Abstand
pub fn rhythm_ratios(iois: &[f32]) -> Vec<f32> {
    let base = iois
        .iter()
        .copied()
        .filter(|x| *x > 30.0)
        .fold(f32::INFINITY, f32::min);
    if !base.is_finite() {
        return vec![];
    }
    iois.iter().map(|x| x / base).collect()
}

/// Kandidaten mit Toleranz: Werte nahe einer Stufengrenze werden auch als Nachbarstufe probiert
/// (die unsichersten zuerst, höchstens [`MAX_AMBIGUOUS`]).
fn tolerant(values: &[f32], class: fn(f32) -> i8, bounds: &[f32], margin: f32) -> Vec<Vec<i8>> {
    let base: Vec<i8> = values.iter().map(|&v| class(v)).collect();
    let mut amb: Vec<(f32, usize, i8)> = Vec::new();
    for (i, &v) in values.iter().enumerate() {
        for &b in bounds {
            let d = (v - b).abs();
            if d < margin {
                let other = class(if v < b { b + 0.01 } else { b - 0.01 });
                if other != base[i] {
                    amb.push((d, i, other));
                }
            }
        }
    }
    amb.sort_by(|a, b| a.0.total_cmp(&b.0));
    amb.truncate(MAX_AMBIGUOUS);
    let mut out = vec![base];
    for &(_, i, other) in &amb {
        let more: Vec<Vec<i8>> = out
            .iter()
            .map(|c| {
                let mut c = c.clone();
                c[i] = other;
                c
            })
            .collect();
        out.extend(more);
    }
    out
}

fn classes_material(prefix: &str, c: &[i8]) -> String {
    let v: Vec<String> = c.iter().map(|x| x.to_string()).collect();
    format!("{prefix}:{}", v.join(","))
}

/// Grobe Stufen einer gesummten Melodie (Halbtonschritte zwischen den Tönen).
pub fn melody_classes(intervals: &[f32]) -> Vec<i8> {
    intervals.iter().map(|&d| melody_class(d)).collect()
}

/// Grobe Stufen eines geklopften Rhythmus (Abstände in ms).
pub fn rhythm_classes(iois: &[f32]) -> Vec<i8> {
    rhythm_ratios(iois)
        .iter()
        .map(|&r| rhythm_class(r))
        .collect()
}

fn match_material(i: usize, j: usize) -> String {
    format!("mt:{i}:{j}")
}

fn binom(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

fn choice_material(sorted: &[usize]) -> String {
    let joined: Vec<String> = sorted.iter().map(|i| i.to_string()).collect();
    format!("mc:{}", joined.join(","))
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
        (
            StationKind::Choice {
                count,
                pick,
                hidden,
                ..
            },
            Input::Choice(sel),
        ) => {
            let mut s = sel.clone();
            s.sort_unstable();
            s.dedup();
            let size_ok = if *hidden {
                !s.is_empty()
            } else {
                s.len() == *pick
            };
            if !size_ok || s.iter().any(|&i| i >= *count) {
                return vec![];
            }
            vec![choice_material(&s)]
        }
        (StationKind::Melody { notes }, Input::Melody(iv)) => {
            if iv.len() + 1 != *notes || iv.iter().any(|x| !x.is_finite()) {
                return vec![];
            }
            tolerant(iv, melody_class, &[-2.5, -0.75, 0.75, 2.5], 0.45)
                .iter()
                .map(|c| classes_material("mel", c))
                .collect()
        }
        (StationKind::Rhythm { taps }, Input::Rhythm(iois)) => {
            if iois.len() + 1 != *taps {
                return vec![];
            }
            let r = rhythm_ratios(iois);
            if r.len() != iois.len() {
                return vec![];
            }
            tolerant(&r, rhythm_class, &[1.5, 2.5], 0.22)
                .iter()
                .map(|c| classes_material("rhy", c))
                .collect()
        }
        (StationKind::GeoPoint { cell }, Input::GeoPoint { lat, lon }) => {
            if !(lat.is_finite() && lon.is_finite() && *cell >= 1.0) {
                return vec![];
            }
            let (x, y) = geo_mercator(*lat, *lon);
            near_cells("geo", x, y, *cell)
        }
        (StationKind::ImageRadius { cell, aspect, .. }, Input::ImagePoint { x, y }) => {
            if !(x.is_finite() && y.is_finite() && *cell > 0.0) {
                return vec![];
            }
            let (x, y) = image_radius_xy(*x, *y, *aspect);
            near_cells("ir", x, y, *cell as f64)
        }
        (
            StationKind::Question {
                words,
                sizes,
                case: true,
                ..
            },
            Input::Question(text),
        ) => {
            // Groß-/Kleinschreibung zählt: alle Wortgruppen bis `words` (bzw. `sizes`), ohne Synonyme.
            let w = case_words(text);
            let all: Vec<u8> = (1..=*words).collect();
            let sz = if sizes.is_empty() {
                &all[..]
            } else {
                &sizes[..]
            };
            let mut out = Vec::new();
            let mut sz = sz.to_vec();
            sz.sort_unstable_by(|a, b| b.cmp(a));
            for k in sz {
                let mut units = Vec::new();
                subsets(&w, k as usize, &mut units);
                for u in units {
                    let key = format!("word:{u}");
                    if !out.contains(&key) {
                        out.push(key);
                    }
                }
                if out.len() > MAX_CANDIDATES {
                    break;
                }
            }
            out
        }
        (
            StationKind::Question {
                mode, words, sizes, ..
            },
            Input::Question(text),
        ) if *words > 3 => {
            long_answer_candidates(&content_words(text), *mode, *words, sizes, thesaurus)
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

/// Alle Teilmengen der Größe `k` (Wörter sortiert verbunden, wie bei `canonical_phrase`).
/// Bricht ab, sobald `out` mehr als [`MAX_CANDIDATES`] Einträge hat (Antwort zu lang).
fn subsets(w: &[String], k: usize, out: &mut Vec<String>) {
    fn rec(w: &[String], k: usize, start: usize, cur: &mut Vec<String>, out: &mut Vec<String>) {
        if out.len() > MAX_CANDIDATES {
            return;
        }
        if cur.len() == k {
            let mut c = cur.clone();
            c.sort();
            out.push(c.join(" "));
            return;
        }
        for i in start..w.len() {
            if w.len() - i < k - cur.len() {
                break;
            }
            cur.push(w[i].clone());
            rec(w, k, i + 1, cur, out);
            cur.pop();
        }
    }
    if k == 0 || k > w.len() {
        return;
    }
    rec(w, k, 0, &mut Vec::new(), out);
}

/// Kandidaten für Antworten mit mehr als 3 Schlüsselwörtern: nur Wortgruppen der
/// hinterlegten Größen; im Synonym-Modus zusätzlich Einzelwörter/Paare im Thesaurus.
fn long_answer_candidates(
    w: &[String],
    mode: AnswerMode,
    words: u8,
    sizes: &[u8],
    thesaurus: &Thesaurus,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |k: String, out: &mut Vec<String>| {
        if !out.contains(&k) {
            out.push(k);
        }
    };
    if mode == AnswerMode::Synonyms {
        let mut units = w.to_vec();
        subsets(w, 2, &mut units);
        for u in units {
            for k in thesaurus.keys_for_canonical(&u) {
                push(k, &mut out);
            }
        }
    }
    let all: Vec<u8> = (1..=words).collect();
    let sizes = if sizes.is_empty() { &all[..] } else { sizes };
    // Größte Gruppen zuerst: lange Antworten sind wahrscheinlicher gemeint.
    let mut sz: Vec<u8> = sizes.to_vec();
    sz.sort_unstable_by(|a, b| b.cmp(a));
    sz.dedup();
    for k in sz {
        let mut units = Vec::new();
        subsets(w, k as usize, &mut units);
        for u in units {
            push(format!("stem:{u}"), &mut out);
        }
        if out.len() > MAX_CANDIDATES {
            break;
        }
    }
    out
}

/// Anzahl Schlüsselwörter eines Lösungsschlüssels (`stem:a b c` → 3; Synonymgruppen → 1).
pub fn key_words(key: &str) -> usize {
    match key.split_once(':') {
        Some(("stem" | "word", k)) => k.split(' ').filter(|x| !x.is_empty()).count(),
        Some((_, k)) if !k.is_empty() => 1,
        _ => 0,
    }
}

/// Wortanzahlen für [`StationKind::Question::sizes`] (nur ab 4 Schlüsselwörtern gesetzt).
pub fn question_sizes(words: u8, keys: &[String]) -> Vec<u8> {
    if words <= 3 {
        return vec![];
    }
    let mut v: Vec<u8> = keys
        .iter()
        .filter(|k| k.starts_with("stem:") || k.starts_with("word:"))
        .map(|k| key_words(k) as u8)
        .filter(|&n| n > 0)
        .collect();
    v.sort_unstable();
    v.dedup();
    if v.is_empty() {
        v.push(1);
    }
    v
}

/// Prüft ohne Kryptografie, ob ein Beispielsatz zur hinterlegten Lösung passen würde
/// (für den Ersteller-Assistenten: „Antwort testen“).
pub fn answer_would_match(
    kind: &StationKind,
    keys: &[String],
    text: &str,
    thesaurus: &Thesaurus,
) -> bool {
    let kind = match kind {
        StationKind::Question {
            text: t,
            mode,
            words,
            sizes,
            case,
        } if sizes.is_empty() => StationKind::Question {
            text: t.clone(),
            mode: *mode,
            words: *words,
            sizes: question_sizes(*words, keys),
            case: *case,
        },
        k => k.clone(),
    };
    candidates(&kind, &Input::Question(text.to_string()), thesaurus)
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
    combine_gated(None, secrets)
}

/// Wie [`combine`], mit Start-Passwort: `gate` ist der Tor-Schlüssel (siehe [`crate::gate`]).
pub fn combine_gated(gate: Option<&SecretKey>, secrets: &[&SecretKey]) -> [u8; 32] {
    let parts: Vec<&[u8]> = secrets.iter().map(|s| s.as_bytes().as_slice()).collect();
    match gate {
        None => {
            let mut all: Vec<&[u8]> = vec![b"rv/riddle-combine/v1"];
            all.extend(parts);
            sha256(&all)
        }
        Some(g) => {
            let r = crate::gate::riddle_secret(g);
            let mut all: Vec<&[u8]> = vec![b"rv/riddle-combine/v2", r.as_bytes()];
            all.extend(parts);
            sha256(&all)
        }
    }
}

/// Prüft eine Station, ohne etwas zu verschlüsseln (für Hinweise im Ersteller).
pub fn check_station(spec: &StationSpec) -> Result<(), String> {
    validate(spec).map_err(|e| match e {
        RiddleError::Invalid(s) => s,
        e => e.to_string(),
    })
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
            if images.len() < MIN_IMAGES || images.len() > MAX_IMAGES {
                return bad("Eine Bild-Station braucht 2 bis 25 Bilder");
            }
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
        (
            StationKind::Choice {
                count,
                pick,
                options,
                ..
            },
            Solution::Choice(sel),
        ) => {
            if !(2..=MAX_CHOICES).contains(count) {
                return bad("Eine Auswahlfrage braucht 2 bis 12 Antworten");
            }
            if !options.is_empty() && options.len() != *count {
                return bad("Anzahl der Antworten passt nicht");
            }
            let mut s = sel.clone();
            s.sort_unstable();
            s.dedup();
            if *pick == 0 || *pick >= *count || s.len() != sel.len() || sel.len() != *pick {
                return bad("Mindestens eine richtige und eine falsche Antwort nötig");
            }
            if s.iter().any(|&i| i >= *count) {
                return bad("Antwort-Index außerhalb");
            }
        }
        (StationKind::ImageRadius { cell, aspect, .. }, Solution::ImagePoint { x, y }) => {
            if !(0.001..=0.5).contains(cell)
                || !(0.05..=20.0).contains(aspect)
                || !(0.0..=1.0).contains(x)
                || !(0.0..=1.0).contains(y)
            {
                return bad("Ort im Bild ungültig");
            }
        }
        (
            StationKind::Places {
                image,
                aspect,
                need,
                places,
                ..
            },
            Solution::Places(pts),
        ) => {
            if places.is_empty() || places.len() > crate::places::MAX_PLACES {
                return bad("Ein Ortsrätsel braucht 1 bis 8 Orte");
            }
            if pts.len() != places.len() {
                return bad("Nicht jeder Ort ist festgelegt");
            }
            if *need == 0 || *need > places.len() {
                return bad("Anzahl der zu treffenden Orte passt nicht");
            }
            let img = image.is_some();
            if img && !(0.05..=20.0).contains(aspect) {
                return bad("Kartenbild ungültig");
            }
            for (p, (a, b)) in places.iter().zip(pts) {
                let ok_cell = if img {
                    (0.001..=0.5).contains(&p.cell)
                } else {
                    (1.0..=1e7).contains(&p.cell)
                };
                let ok_pt = if img {
                    (0.0..=1.0).contains(a) && (0.0..=1.0).contains(b)
                } else {
                    (-85.0..=85.0).contains(a) && (-180.0..=180.0).contains(b)
                };
                if !ok_cell || !ok_pt {
                    return bad("Ein Ort ist ungültig");
                }
            }
        }
        (StationKind::Melody { notes }, Solution::Melody(c)) => {
            if !(MIN_NOTES..=MAX_NOTES).contains(notes) || c.len() + 1 != *notes {
                return bad("Eine Melodie braucht 8 bis 24 Töne");
            }
            if c.iter().any(|x| !(-2..=2).contains(x)) {
                return bad("Tonverlauf ungültig");
            }
        }
        (StationKind::Rhythm { taps }, Solution::Rhythm(c)) => {
            if !(MIN_NOTES..=MAX_NOTES).contains(taps) || c.len() + 1 != *taps {
                return bad("Ein Rhythmus braucht 8 bis 24 Schläge");
            }
            if c.iter().any(|x| !(1..=3).contains(x)) || !c.contains(&1) {
                return bad("Rhythmus ungültig");
            }
        }
        (
            StationKind::Match {
                left,
                right,
                map,
                need,
                ..
            },
            Solution::Match { pairs, points },
        ) => {
            let n = left.len();
            if !(2..=MAX_MATCH_LEFT).contains(&n) {
                return bad("Zuordnen braucht 2 bis 8 Paare");
            }
            if *need == 0 || *need > n {
                return bad("Anzahl der richtigen Paare passt nicht");
            }
            match map {
                Some(m) => {
                    if points.len() != n || m.cells.len() != n {
                        return bad("Nicht jedes Element hat einen Ort");
                    }
                    if !(0.05..=20.0).contains(&m.aspect)
                        || m.cells.iter().any(|c| !(0.001..=0.5).contains(c))
                        || points
                            .iter()
                            .any(|(x, y)| !(0.0..=1.0).contains(x) || !(0.0..=1.0).contains(y))
                    {
                        return bad("Ort im Kartenbild ungültig");
                    }
                }
                None => {
                    if right.len() < 2 || right.len() > MAX_MATCH_RIGHT {
                        return bad("Rechts braucht es 2 bis 16 Elemente");
                    }
                    if pairs.len() != n || pairs.iter().any(|&j| j >= right.len()) {
                        return bad("Nicht jedes Element ist zugeordnet");
                    }
                }
            }
        }
        (StationKind::GeoPoint { cell }, Solution::GeoPoint { lat, lon }) => {
            if !(1.0..=1e7).contains(cell)
                || !(-85.0..=85.0).contains(lat)
                || !(-180.0..=180.0).contains(lon)
            {
                return bad("Ort ungültig");
            }
        }
        // Der Fragetext darf leer sein: Bei Sticks mit Start-Passwort steht er verschlüsselt im Manifest.
        (StationKind::Question { words, .. }, Solution::Question(keys)) => {
            if keys.is_empty() || !(1..=MAX_WORDS).contains(words) {
                return bad("Frage ungültig");
            }
            for key in keys {
                // Thesaurus-Schlüssel („syn:…“) stehen für ein Wort, auch wenn ihr Name eine Phrase ist.
                let n = key_words(key);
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
    build_levels_gated(headers, masters, specs, level_ends, opts, None)
}

/// Wie [`build_levels`], mit Start-Passwort: Tor-Parameter und -Schlüssel (siehe [`crate::gate`]).
pub fn build_levels_gated(
    headers: &mut [Header],
    masters: &[SecretKey],
    specs: &[StationSpec],
    level_ends: &[usize],
    opts: BuildOptions,
    gate: Option<(&crate::gate::GatePublic, &SecretKey)>,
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
    let (stations, secrets) = build_stations(specs, &opts)?;
    let public = RiddlePublic {
        version: RIDDLE_VERSION,
        station_kdf: opts.station_kdf,
        stations,
        max_combinations: opts.max_combinations,
        attempts: opts.attempts,
        gate: gate.map(|(p, _)| p.clone()),
        hidden: None,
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
        header.set_slot(
            master,
            SlotKind::Riddle,
            &combine_gated(gate.map(|(_, k)| k), &refs),
            opts.riddle_kdf,
        )?;
    }
    Ok(())
}

/// Erzeugt je Station die öffentlichen Daten und das zugehörige Geheimnis.
pub(crate) fn build_stations(
    specs: &[StationSpec],
    opts: &BuildOptions,
) -> Result<(Vec<Station>, Vec<SecretKey>), RiddleError> {
    let mut stations = Vec::new();
    let mut secrets = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        validate(spec).map_err(|e| match e {
            RiddleError::Invalid(s) => RiddleError::Invalid(format!("Station {}: {s}", i + 1)),
            e => e,
        })?;
        if let (
            StationKind::Places {
                image,
                aspect,
                need,
                places,
                ..
            },
            Solution::Places(pts),
        ) = (&spec.kind, &spec.solution)
        {
            let kdf = if opts.station_kdf == KdfParams::TEST {
                KdfParams::TEST
            } else {
                crate::places::PLACE_KDF
            };
            let salt: [u8; 16] = random_array();
            let secret = SecretKey::random();
            let plane: Vec<(f64, f64)> = pts
                .iter()
                .map(|&(a, b)| crate::places::plane(image.is_some(), *aspect, a, b))
                .collect();
            let cells: Vec<f64> = places.iter().map(|p| p.cell).collect();
            let sealed = crate::places::seal(&secret, &cells, &plane, *need, &salt, kdf)?;
            stations.push(Station {
                kind: StationKind::Places {
                    image: image.clone(),
                    aspect: *aspect,
                    need: *need,
                    places: sealed,
                    kdf,
                },
                hint: spec.hint.clone(),
                salt: hex::encode(salt),
                tag_bits: crate::places::STATION_TAG_BITS,
                tag: crate::places::station_tag(&secret),
                slots: vec![],
            });
            secrets.push(secret);
            continue;
        }
        if let (
            StationKind::Match {
                left,
                right,
                map,
                need,
                ..
            },
            Solution::Match { pairs, points },
        ) = (&spec.kind, &spec.solution)
        {
            let kdf = if opts.station_kdf == KdfParams::TEST {
                KdfParams::TEST
            } else {
                crate::places::PLACE_KDF
            };
            let salt: [u8; 16] = random_array();
            let secret = SecretKey::random();
            let (home, slot_bits, tag_bits): (Vec<String>, u8, u8) = match map {
                Some(m) => (
                    points
                        .iter()
                        .zip(&m.cells)
                        .map(|(&(x, y), &c)| {
                            crate::places::home_material(
                                crate::places::plane(true, m.aspect, x, y),
                                c,
                            )
                        })
                        .collect(),
                    crate::places::PLACE_TAG_BITS,
                    crate::places::STATION_TAG_BITS,
                ),
                None => (
                    pairs
                        .iter()
                        .enumerate()
                        .map(|(i, &j)| match_material(i, j))
                        .collect(),
                    0,
                    // Nur so viele Prüfbits, dass beim Lösen etwa eine Kombination übrig bleibt
                    binom(left.len(), *need).log2().ceil().clamp(0.0, 8.0) as u8,
                ),
            };
            let shares = crate::places::seal_slots(&secret, &home, *need, &salt, kdf, slot_bits)?;
            stations.push(Station {
                kind: StationKind::Match {
                    left: left.clone(),
                    right: right.clone(),
                    map: map.clone(),
                    need: *need,
                    shares,
                    slot_bits,
                    kdf,
                },
                hint: spec.hint.clone(),
                salt: hex::encode(salt),
                tag_bits,
                tag: crate::places::station_tag_bits(&secret, tag_bits),
                slots: vec![],
            });
            secrets.push(secret);
            continue;
        }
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
            Solution::ImagePoint { x, y } => match &spec.kind {
                StationKind::ImagePoint { cols, rows, .. } => {
                    vec![format!("pt:{},{}", cell_of(*x, *cols), cell_of(*y, *rows))]
                }
                StationKind::ImageRadius { cell, aspect, .. } => {
                    let (px, py) = image_radius_xy(*x, *y, *aspect);
                    let c = *cell as f64;
                    vec![format!(
                        "ir:{},{}",
                        (px / c).floor() as i64,
                        (py / c).floor() as i64
                    )]
                }
                _ => unreachable!(),
            },
            Solution::Choice(sel) => {
                let mut s = sel.clone();
                s.sort_unstable();
                vec![choice_material(&s)]
            }
            Solution::Places(_) | Solution::Match { .. } => unreachable!(),
            Solution::Melody(c) => vec![classes_material("mel", c)],
            Solution::Rhythm(c) => vec![classes_material("rhy", c)],
            Solution::GeoPoint { lat, lon } => {
                let StationKind::GeoPoint { cell } = &spec.kind else {
                    unreachable!()
                };
                let (ix, iy) = geo_cell(*lat, *lon, *cell);
                vec![format!("geo:{ix},{iy}")]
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
                StationKind::ImageSequence { .. }
                | StationKind::Choice { .. }
                | StationKind::Places { .. }
                | StationKind::Match { .. } => 0,
                // Summen/Klopfen: kurzer Prüfwert, weil mehrere Kandidaten entstehen
                StationKind::Melody { .. } | StationKind::Rhythm { .. } => 3,
                StationKind::ImagePoint { .. }
                | StationKind::GeoPoint { .. }
                | StationKind::ImageRadius { .. } => opts.tag_bits_point,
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
        let kind = match &spec.kind {
            StationKind::Question {
                text,
                mode,
                words,
                case,
                ..
            } => StationKind::Question {
                text: text.clone(),
                mode: if *case { AnswerMode::Exact } else { *mode },
                words: *words,
                sizes: question_sizes(*words, &materials),
                case: *case,
            },
            StationKind::Choice {
                count,
                pick,
                options,
                hidden,
            } => StationKind::Choice {
                count: *count,
                pick: if *hidden { 0 } else { *pick },
                options: options.clone(),
                hidden: *hidden,
            },
            k => k.clone(),
        };
        stations.push(Station {
            kind,
            hint: spec.hint.clone(),
            salt: hex::encode(salt),
            tag_bits,
            tag: tag_of(&secret, tag_bits),
            slots,
        });
        secrets.push(secret);
    }
    Ok((stations, secrets))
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
        if let (
            StationKind::Places {
                image,
                aspect,
                need,
                places,
                kdf,
            },
            Input::Places(marks),
        ) = (&st.kind, inp)
        {
            let plane: Vec<(f64, f64)> = marks
                .iter()
                .map(|&(a, b)| crate::places::plane(image.is_some(), *aspect, a, b))
                .collect();
            per_station.push(crate::places::open(
                places, *need, st.tag, &plane, &salt, *kdf,
            )?);
            continue;
        }
        if let (
            StationKind::Match {
                map,
                need,
                shares,
                slot_bits,
                kdf,
                ..
            },
            Input::Match { pairs, points },
        ) = (&st.kind, inp)
        {
            let cand: Vec<Vec<String>> = (0..shares.len())
                .map(|i| match map {
                    Some(m) => points
                        .get(i)
                        .copied()
                        .flatten()
                        .filter(|(x, y)| x.is_finite() && y.is_finite())
                        .map(|(x, y)| {
                            crate::places::near_materials(
                                crate::places::plane(true, m.aspect, x, y),
                                m.cells[i],
                            )
                        })
                        .unwrap_or_default(),
                    None => pairs
                        .get(i)
                        .copied()
                        .flatten()
                        .map(|j| vec![match_material(i, j)])
                        .unwrap_or_default(),
                })
                .collect();
            per_station.push(crate::places::open_slots(
                shares,
                *need,
                *slot_bits,
                st.tag_bits,
                st.tag,
                &cand,
                &salt,
                *kdf,
            )?);
            continue;
        }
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

/// Zahl der Varianten einer Eingabe (je eine Argon2-Berechnung).
pub(crate) fn candidate_count(kind: &StationKind, input: &Input, thesaurus: &Thesaurus) -> usize {
    candidates(kind, input, thesaurus).len()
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
    unlock_level_gated(
        header,
        level,
        known,
        inputs,
        thesaurus,
        None,
        progress,
        before_attempt,
    )
}

/// Wie [`unlock_level`]; `gate` ist der Tor-Schlüssel aus dem Start-Passwort
/// (Pflicht bei Sticks mit Passwort, sonst `None`).
#[allow(clippy::too_many_arguments)]
pub fn unlock_level_gated(
    header: &Header,
    level: usize,
    known: &[SecretKey],
    inputs: &[Input],
    thesaurus: &Thesaurus,
    gate: Option<&SecretKey>,
    progress: &mut dyn FnMut(usize, usize),
    before_attempt: &mut dyn FnMut() -> bool,
) -> Result<LevelResult, RiddleError> {
    let public = public_of(header)?;
    let gate = match (&public.gate, gate) {
        (Some(_), None) => return Err(RiddleError::Invalid("Start-Passwort fehlt".into())),
        (None, _) => None,
        (Some(_), g) => g,
    };
    let ends = public.level_ends();
    let end = *ends
        .get(level)
        .ok_or_else(|| RiddleError::Invalid("Ebene".into()))?;
    if known.len() + inputs.len() != end {
        return Err(RiddleError::Invalid("Anzahl der Eingaben".into()));
    }
    // Zu lange Antworten erzeugen zu viele Wortgruppen (je ein Argon2): erst kürzen lassen.
    for (st, inp) in public.stations[known.len()..].iter().zip(inputs) {
        let n = candidates(&st.kind, inp, thesaurus).len();
        if n > MAX_CANDIDATES {
            return Ok(LevelResult::TooManyCombinations { combinations: n });
        }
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
        match header.unlock(SlotKind::Riddle, &combine_gated(gate, &combo)) {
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
            // Ort: Fremde suchen etwa in Deutschland (3,6e11 m²), Bekannte im eigenen Umfeld
            // (~1e9 m²). Trefferfläche ≈ 8 Felder (Radius ≤ Feld ≤ Radius·Streckung).
            // Ortsrätsel: Stärke je Ort wie bei einzelnen Orten, dann k von n (siehe places).
            StationKind::Places {
                image,
                aspect,
                need,
                places,
                ..
            } => {
                let area = if image.is_some() {
                    *aspect as f64
                } else if question_bits >= 10.0 {
                    3.6e11
                } else {
                    1e9
                };
                let bits: Vec<f64> = places
                    .iter()
                    .map(|p| (area / (8.1 * p.cell * p.cell)).log2().max(0.0))
                    .collect();
                crate::places::strength(&bits, *need)
            }
            // Zuordnen: je Paar log2(rechts) bzw. Ortsstärke; k von n wie beim Ortsrätsel,
            // aber ohne Prüfwert je Paar (bei Wörtern/Bildern).
            StationKind::Match {
                left,
                right,
                map,
                need,
                ..
            } => match map {
                Some(m) => {
                    let bits: Vec<f64> = m
                        .cells
                        .iter()
                        .map(|c| (m.aspect as f64 / (8.1 * c * c)).log2().max(0.0))
                        .collect();
                    crate::places::strength(&bits, *need)
                }
                None => {
                    let k = (*need).min(left.len());
                    let per = (right.len().max(1) as f64).log2();
                    let tag = binom(left.len(), k).log2().ceil().clamp(0.0, 8.0);
                    (k as f64 * per - tag).max(per)
                }
            },
            // Summen/Klopfen: grobe Stufen sind vorhersehbar (Melodien bewegen sich meist in
            // kleinen Schritten); Toleranz kostet bis zu 4 Bit, der Prüfwert 3 Bit erst nach Argon2.
            StationKind::Melody { notes } => {
                let per = 1.4 * question_bits / 14.0;
                ((*notes as f64 - 1.0) * per - MAX_AMBIGUOUS as f64).max(0.0)
            }
            StationKind::Rhythm { taps } => {
                let per = 1.0 * question_bits / 14.0;
                ((*taps as f64 - 1.0) * per - MAX_AMBIGUOUS as f64).max(0.0)
            }
            // Ort im Bild: Trefferfläche ≈ 8 Felder von der Bildfläche (Breite 1 × aspect).
            StationKind::ImageRadius { cell, aspect, .. } => {
                (*aspect as f64 / (8.1 * (*cell as f64).powi(2))).log2()
            }
            // Auswahlfrage: reine Ratechance, z. B. 1 aus 4 = 2 Bit, 3 aus 10 ≈ 6,9 Bit.
            StationKind::Choice {
                count,
                hidden: true,
                ..
            } => ((2f64).powi(*count as i32) - 2.0).max(1.0).log2(),
            StationKind::Choice { count, pick, .. } => {
                let k = (*pick).min(*count);
                log2_fact_ratio(*count, k) - (1..=k).map(|x| (x as f64).log2()).sum::<f64>()
            }
            StationKind::GeoPoint { cell } => {
                let area = if question_bits >= 10.0 { 3.6e11 } else { 1e9 };
                (area / (8.1 * cell * cell)).log2()
            }
            // Mehrere Antworten: Station einzeln knackbar, trägt praktisch nichts bei.
            StationKind::Question { .. } if answers.get(i).copied().unwrap_or(1) > 1 => 1.0,
            StationKind::Question {
                words, mode, case, ..
            } => {
                // Groß-/Kleinschreibung: etwa 1 Bit mehr je Wort (meist ist sie vorhersehbar).
                let base = question_word_bits(*words, question_bits)
                    + if *case { *words as f64 } else { 0.0 };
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

/// Ratbarkeit einer Antwort mit `words` Schlüsselwörtern. Die Wörter einer Antwort hängen
/// zusammen (ein Satz, ein Name): Ab dem 4. Wort zählt jedes nur noch 40 %.
pub fn question_word_bits(words: u8, question_bits: f64) -> f64 {
    let w = words as f64;
    question_bits * w.min(3.0) + question_bits * 0.4 * (w - 3.0).max(0.0)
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

/// Stärke (Bit) eines Stationsbereichs mit Kann-Stationen: Pflicht zählt voll, von den
/// Kann-Stationen nur die schwächsten, die reichen, abzüglich der Wahlmöglichkeiten.
pub fn optional_bits(
    per_station: &[f64],
    range: std::ops::Range<usize>,
    optional: &[usize],
    miss: usize,
) -> f64 {
    let mut required = 0.0;
    let mut maybe = Vec::new();
    for i in range {
        let bits = per_station.get(i).copied().unwrap_or(0.0);
        if optional.contains(&i) {
            maybe.push(bits);
        } else {
            required += bits;
        }
    }
    maybe.sort_by(f64::total_cmp);
    let m = maybe.len();
    let k = m - miss.min(m);
    let choices: f64 = (0..k).map(|j| (m - j) as f64 / (k - j) as f64).product();
    (required + maybe[..k].iter().sum::<f64>() - choices.log2()).max(0.0)
}

/// Bewertung zu einer Stärke in Bit.
pub fn rating(bits: f64) -> &'static str {
    match bits as u32 {
        0..=39 => "schwach",
        40..=59 => "mittel",
        60..=79 => "stark",
        _ => "sehr stark",
    }
}
