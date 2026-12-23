//! riddle-vault im Browser.
//!
//! Dieser Teil läuft als WebAssembly in einem Web Worker. Er rechnet nur: Schlüssel,
//! Rätsel, Index und Blöcke ver-/entschlüsseln. Alles Lesen und Schreiben auf dem Stick
//! erledigt die Browser-Seite (File System Access API) und reicht die Bytes herein.
//! Das Dateiformat ist identisch mit der Desktop-App.

use rv_core::crypto::SecretKey;
use rv_core::pool;
use rv_core::vault::{BlobOpener, BlobSealer, PoolFile, VaultCore};
use rv_core::{EntryKind, Header, KdfParams, RecoveryCode, SlotKind};
use rv_riddle::attempts::{self, AttemptState, Counter};
use rv_riddle::gate::{self, GatePublic, Manifest, MapView, VideoRef};
use rv_riddle::hidden::{build_hidden_optional, unlock_hidden, HiddenResult};
use rv_riddle::{
    answer_would_match, combine_gated, estimate_strength, public_of, question_keys,
    unlock_level_gated, AnswerMode, AttemptPolicy, BuildOptions, Input, LevelResult, Solution,
    StationKind, StationSpec, Thesaurus,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

type R<T> = Result<T, JsValue>;

fn jerr<E: std::fmt::Display>(e: E) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn to_js<T: Serialize>(v: &T) -> R<JsValue> {
    v.serialize(
        &serde_wasm_bindgen::Serializer::new()
            .serialize_maps_as_objects(true)
            .serialize_missing_as_null(true),
    )
    .map_err(jerr)
}

fn from_js<T: for<'de> Deserialize<'de>>(v: JsValue) -> R<T> {
    serde_wasm_bindgen::from_value(v).map_err(jerr)
}

#[derive(Default)]
struct State {
    thesaurus: Option<Thesaurus>,
    /// Header + Index je Ebene des geöffneten Sticks (Rohbytes).
    levels: Vec<LevelFiles>,
    vaults: Vec<Option<VaultCore>>,
    known: Vec<SecretKey>,
    sealers: HashMap<u32, (usize, String, BlobSealer)>,
    /// Aufgefüllter Stick: laufende Schreibvorgänge (Ebene, Pfad, Blöcke, nächster Block).
    pool_writers: HashMap<u32, (usize, String, PoolFile, usize)>,
    pool_readers: HashMap<u32, (PoolFile, u64)>,
    /// Ersteller: Pool-Schlüssel des Sticks, der gerade aufgefüllt wird.
    new_pool: Option<SecretKey>,
    /// Pool-Schlüssel aus dem Notfall-Code, falls ohne Start-Passwort geöffnet.
    rescue: Option<(SecretKey, u32)>,
    openers: HashMap<u32, BlobOpener>,
    next_handle: u32,
    /// Ersteller: Tor (Start-Passwort) des Sticks, der gerade geschrieben wird.
    new_gate: Option<(GatePublic, SecretKey)>,
    /// Ersteller: blockweise Verschlüsselung des Intro-Videos.
    asset_sealers: HashMap<u32, BlobSealer>,
    /// Stick: Tor-Schlüssel und Manifest nach richtigem Start-Passwort.
    gate: Option<(SecretKey, Manifest)>,
}

#[derive(Deserialize, Clone)]
pub struct LevelFiles {
    #[serde(with = "serde_bytes_vec")]
    header: Vec<u8>,
    #[serde(with = "serde_bytes_vec")]
    index: Vec<u8>,
}

/// Uint8Array <-> Vec<u8> über serde-wasm-bindgen (kommt als Zahlenfolge oder Bytes an).
mod serde_bytes_vec {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum B {
            Bytes(serde_bytes::ByteBuf),
            Seq(Vec<u8>),
        }
        Ok(match B::deserialize(d)? {
            B::Bytes(b) => b.into_vec(),
            B::Seq(v) => v,
        })
    }
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> R<T>) -> R<T> {
    ST.with(|s| f(&mut s.borrow_mut()))
}

fn thesaurus(st: &State) -> R<&Thesaurus> {
    st.thesaurus
        .as_ref()
        .ok_or_else(|| jerr("Thesaurus noch nicht geladen"))
}

// ---------------------------------------------------------------- Allgemein

#[wasm_bindgen]
pub fn load_thesaurus(text: &str) -> usize {
    let t = Thesaurus::from_text(text);
    let n = t.len();
    ST.with(|s| s.borrow_mut().thesaurus = Some(t));
    n
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").into()
}

// ---------------------------------------------------------------- Ersteller

#[derive(Serialize)]
struct SynsetInfo {
    key: String,
    members: Vec<String>,
}

#[derive(Serialize)]
struct ConceptInfo {
    words: Vec<String>,
    exact_key: Option<String>,
    case_key: Option<String>,
    synsets: Vec<SynsetInfo>,
}

#[wasm_bindgen]
pub fn lookup_concept(concept: &str) -> R<JsValue> {
    with(|st| {
        let t = thesaurus(st)?;
        to_js(&ConceptInfo {
            words: rv_riddle::normalize::content_tokens(concept),
            case_key: rv_riddle::question_key_case(concept),
            exact_key: question_keys(concept, AnswerMode::Exact, t)
                .into_iter()
                .next(),
            synsets: t
                .synsets_for(concept)
                .into_iter()
                .map(|s| SynsetInfo {
                    key: s.key.clone(),
                    members: s.members.clone(),
                })
                .collect(),
        })
    })
}

#[wasm_bindgen]
pub fn test_answer(
    mode: JsValue,
    words: u8,
    keys: JsValue,
    text: &str,
    case: Option<bool>,
) -> R<bool> {
    let mode: AnswerMode = from_js(mode)?;
    let keys: Vec<String> = from_js(keys)?;
    with(|st| {
        let kind = StationKind::Question {
            text: String::new(),
            mode,
            words,
            sizes: vec![],
            case: case.unwrap_or(false),
        };
        Ok(answer_would_match(&kind, &keys, text, thesaurus(st)?))
    })
}

#[wasm_bindgen]
pub fn analyze_answer(text: &str) -> R<JsValue> {
    to_js(&rv_riddle::normalize::content_tokens(text))
}

/// Station, wie die Oberfläche sie schickt. Bilder sind hier schon Dateinamen in `riddle/`.
#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationReq {
    ImageSequence {
        images: Vec<String>,
        pick: usize,
        ordered: bool,
        #[serde(default)]
        solution: Vec<usize>,
        #[serde(default)]
        hint: String,
        #[serde(default)]
        text: String,
    },
    ImagePoint {
        image: String,
        cols: u32,
        rows: u32,
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        hint: String,
        #[serde(default)]
        text: String,
    },
    Question {
        text: String,
        mode: AnswerMode,
        words: u8,
        keys: Vec<String>,
        #[serde(default)]
        hint: String,
        #[serde(default)]
        case: bool,
    },
    /// Ort im eigenen Bild (offline-Karte); `radius` als Anteil der Bildbreite,
    /// `aspect` = Bildhöhe / Bildbreite.
    ImageRadius {
        image: String,
        x: f32,
        y: f32,
        radius: f32,
        aspect: f32,
        #[serde(default)]
        text: String,
        #[serde(default)]
        hint: String,
    },
    /// Ortsrätsel mit bis zu 8 Orten. `image`: Kartenbild (offline), sonst Online-Karte.
    /// Orte: (lat, lon) bzw. relative Bildpunkte; `radius` in Metern bzw. als Anteil der Bildbreite.
    Places {
        #[serde(default)]
        text: String,
        #[serde(default)]
        image: Option<String>,
        #[serde(default = "one_f32")]
        aspect: f32,
        need: usize,
        places: Vec<PlaceReq>,
        #[serde(default)]
        view: Option<MapView>,
        #[serde(default)]
        hint: String,
    },
    /// Auswahlfrage: `options` vorgegeben, `solution` = Indizes der richtigen.
    Choice {
        #[serde(default)]
        text: String,
        options: Vec<String>,
        #[serde(default)]
        solution: Vec<usize>,
        #[serde(default)]
        hidden: bool,
        #[serde(default)]
        hint: String,
    },
    GeoPoint {
        #[serde(default)]
        lat: f64,
        #[serde(default)]
        lon: f64,
        radius: f64,
        #[serde(default)]
        text: String,
        #[serde(default)]
        hint: String,
        #[serde(default)]
        view: Option<MapView>,
    },
    /// Zuordnen (siehe Desktop-App); Bilder sind Dateinamen in `riddle/`
    Match {
        #[serde(default)]
        text: String,
        left: Vec<MatchItem>,
        #[serde(default)]
        right: Vec<MatchItem>,
        #[serde(default)]
        map: Option<String>,
        #[serde(default = "one_f32")]
        aspect: f32,
        need: usize,
        #[serde(default)]
        solution: Vec<usize>,
        #[serde(default)]
        points: Vec<PlaceReq>,
        #[serde(default)]
        hint: String,
    },
    Melody {
        #[serde(default)]
        text: String,
        intervals: Vec<f32>,
        #[serde(default)]
        hint: String,
    },
    Rhythm {
        #[serde(default)]
        text: String,
        iois: Vec<f32>,
        #[serde(default)]
        hint: String,
    },
}

#[derive(Deserialize, Clone, Default)]
pub struct MatchItem {
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub word: String,
}

#[derive(Deserialize, Clone)]
pub struct PlaceReq {
    pub a: f64,
    pub b: f64,
    pub radius: f64,
    #[serde(default)]
    pub label: String,
}

fn one_f32() -> f32 {
    1.0
}

fn places_kind(
    image: &Option<String>,
    aspect: f32,
    need: usize,
    places: &[PlaceReq],
) -> StationKind {
    StationKind::Places {
        image: image.clone(),
        aspect,
        need,
        places: places
            .iter()
            .map(|p| rv_riddle::places::PlacePub {
                cell: if image.is_some() {
                    p.radius
                } else {
                    rv_riddle::geo_cell_for(p.radius, p.a)
                },
                share: String::new(),
                tag: 0,
            })
            .collect(),
        kdf: KdfParams::TEST, // wird beim Bauen gesetzt
    }
}

impl StationReq {
    fn kind(&self) -> StationKind {
        match self {
            StationReq::ImageSequence {
                images,
                pick,
                ordered,
                ..
            } => StationKind::ImageSequence {
                images: images.clone(),
                pick: *pick,
                ordered: *ordered,
            },
            StationReq::ImagePoint {
                image, cols, rows, ..
            } => StationKind::ImagePoint {
                image: image.clone(),
                cols: *cols,
                rows: *rows,
            },
            StationReq::Question {
                text,
                mode,
                words,
                case,
                ..
            } => StationKind::Question {
                text: text.clone(),
                mode: *mode,
                words: *words,
                sizes: vec![],
                case: *case,
            },
            StationReq::ImageRadius {
                image,
                radius,
                aspect,
                ..
            } => StationKind::ImageRadius {
                image: image.clone(),
                cell: *radius,
                aspect: *aspect,
            },
            StationReq::Places {
                image,
                aspect,
                need,
                places,
                ..
            } => places_kind(image, *aspect, *need, places),
            StationReq::Choice {
                options,
                solution,
                hidden,
                ..
            } => StationKind::Choice {
                count: options.len(),
                pick: solution.len(),
                options: vec![],
                hidden: *hidden,
            },
            StationReq::GeoPoint { lat, radius, .. } => StationKind::GeoPoint {
                cell: rv_riddle::geo_cell_for(*radius, *lat),
            },
            StationReq::Match {
                left,
                right,
                map,
                aspect,
                need,
                points,
                ..
            } => {
                let names = |v: &[MatchItem]| -> Vec<String> {
                    v.iter()
                        .map(|m| m.image.clone().unwrap_or_default())
                        .collect()
                };
                StationKind::Match {
                    left: names(left),
                    right: if map.is_some() { vec![] } else { names(right) },
                    map: map.as_ref().map(|image| rv_riddle::MatchMap {
                        image: image.clone(),
                        aspect: *aspect,
                        cells: points.iter().map(|p| p.radius).collect(),
                    }),
                    need: *need,
                    shares: vec![],
                    slot_bits: 0,
                    kdf: KdfParams::TEST,
                }
            }
            StationReq::Melody { intervals, .. } => StationKind::Melody {
                notes: intervals.len() + 1,
            },
            StationReq::Rhythm { iois, .. } => StationKind::Rhythm {
                taps: iois.len() + 1,
            },
        }
    }

    fn spec(&self) -> StationSpec {
        let (hint, solution) = match self {
            StationReq::ImageSequence { solution, hint, .. } => {
                (hint, Solution::ImageSequence(solution.clone()))
            }
            StationReq::ImagePoint { x, y, hint, .. } => {
                (hint, Solution::ImagePoint { x: *x, y: *y })
            }
            StationReq::Question { keys, hint, .. } => (hint, Solution::Question(keys.clone())),
            StationReq::Choice { solution, hint, .. } => (hint, Solution::Choice(solution.clone())),
            StationReq::Places { places, hint, .. } => (
                hint,
                Solution::Places(places.iter().map(|p| (p.a, p.b)).collect()),
            ),
            StationReq::ImageRadius { x, y, hint, .. } => {
                (hint, Solution::ImagePoint { x: *x, y: *y })
            }
            StationReq::GeoPoint { lat, lon, hint, .. } => (
                hint,
                Solution::GeoPoint {
                    lat: *lat,
                    lon: *lon,
                },
            ),
            StationReq::Match {
                solution,
                points,
                hint,
                ..
            } => (
                hint,
                Solution::Match {
                    pairs: solution.clone(),
                    points: points.iter().map(|p| (p.a, p.b)).collect(),
                },
            ),
            StationReq::Melody {
                intervals, hint, ..
            } => (hint, Solution::Melody(rv_riddle::melody_classes(intervals))),
            StationReq::Rhythm { iois, hint, .. } => {
                (hint, Solution::Rhythm(rv_riddle::rhythm_classes(iois)))
            }
        };
        StationSpec {
            kind: self.kind(),
            hint: hint.clone(),
            solution,
        }
    }

    fn answers(&self) -> usize {
        match self {
            StationReq::Question { keys, .. } => keys.len().max(1),
            _ => 1,
        }
    }
}

#[derive(Serialize)]
struct LevelStrength {
    strangers_bits: f64,
    strangers_rating: &'static str,
    acquaintances_bits: f64,
    acquaintances_rating: &'static str,
}

#[derive(Serialize)]
struct StrengthInfo {
    strangers_bits: f64,
    strangers_rating: &'static str,
    acquaintances_bits: f64,
    acquaintances_rating: &'static str,
    per_station: Vec<f64>,
    levels: Vec<LevelStrength>,
    password_bits: f64,
}

/// Prüft jede Station; je Station `null` (in Ordnung) oder ein Hinweis.
#[wasm_bindgen]
pub fn check_stations(stations: JsValue) -> R<JsValue> {
    let stations: Vec<StationReq> = from_js(stations)?;
    let out: Vec<Option<String>> = stations
        .iter()
        .map(|s| rv_riddle::check_station(&s.spec()).err())
        .collect();
    to_js(&out)
}

#[wasm_bindgen]
pub fn strength(
    stations: JsValue,
    levels: JsValue,
    password: Option<String>,
    optional: JsValue,
    miss: Option<usize>,
) -> R<JsValue> {
    let stations: Vec<StationReq> = from_js(stations)?;
    let levels: Option<Vec<usize>> = from_js(levels).unwrap_or(None);
    let kinds: Vec<StationKind> = stations.iter().map(|s| s.kind()).collect();
    let answers: Vec<usize> = stations.iter().map(|s| s.answers()).collect();
    let a = estimate_strength(&kinds, &answers, 14.0);
    let b = estimate_strength(&kinds, &answers, 7.0);
    let ends = levels
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| vec![kinds.len()]);
    let opt: Vec<usize> = from_js::<Option<Vec<usize>>>(optional)
        .unwrap_or(None)
        .unwrap_or_default();
    let miss = miss.unwrap_or(0);
    let mut start = 0;
    let levels = ends
        .iter()
        .map(|&end| {
            let r = start..end;
            start = end;
            let x = rv_riddle::optional_bits(&a.per_station, r.clone(), &opt, miss);
            let y = rv_riddle::optional_bits(&b.per_station, r, &opt, miss);
            LevelStrength {
                strangers_bits: x,
                strangers_rating: rv_riddle::rating(x),
                acquaintances_bits: y,
                acquaintances_rating: rv_riddle::rating(y),
            }
        })
        .collect();
    let all = 0..a.per_station.len();
    let strangers = rv_riddle::optional_bits(&a.per_station, all.clone(), &opt, miss);
    let known = rv_riddle::optional_bits(&b.per_station, all, &opt, miss);
    to_js(&StrengthInfo {
        levels,
        strangers_bits: strangers,
        strangers_rating: rv_riddle::rating(strangers),
        acquaintances_bits: known,
        acquaintances_rating: rv_riddle::rating(known),
        per_station: a.per_station,
        password_bits: gate::password_bits(password.as_deref().unwrap_or("")),
    })
}

#[derive(Deserialize)]
struct TwoReq {
    owner: Vec<u8>,
    #[serde(default)]
    sticks: bool,
}

#[derive(Deserialize)]
struct BuildReq {
    stations: Vec<StationReq>,
    /// Intro-Text (kommt verschlüsselt ins Manifest)
    #[serde(default)]
    intro_text: String,
    /// Verschlüsseltes Intro-Video: Dateiname in intro/ und ursprüngliche Endung
    #[serde(default)]
    video: Option<VideoReq>,
    /// Mehrere Intro-Videos in Abspielreihenfolge
    #[serde(default)]
    videos: Vec<VideoReq>,
    #[serde(default)]
    shuffle_images: bool,
    #[serde(default)]
    attempts: Option<AttemptPolicy>,
    #[serde(default)]
    levels: Vec<usize>,
    /// Kann-Stationen (Indizes) und wie viele davon falsch sein dürfen.
    #[serde(default)]
    optional: Vec<usize>,
    #[serde(default)]
    optional_miss: usize,
    /// Zu zweit öffnen
    #[serde(default)]
    two: Option<TwoReq>,
    /// Scheintresor anlegen (Inhalt schreibt die Browser-Seite danach).
    #[serde(default)]
    decoy: bool,
    /// Stick auffüllen: Anzahl der Blöcke (0 = nicht) und wie viele der Scheintresor braucht.
    #[serde(default)]
    pool_total: u32,
    #[serde(default)]
    decoy_need: u32,
    /// Schein-Rätsel vor dem Scheintresor
    #[serde(default)]
    stage: Option<rv_riddle::decoy::Stage>,
}

#[derive(Deserialize)]
struct VideoReq {
    file: String,
    ext: String,
}

#[derive(Serialize)]
struct OutFile {
    path: String,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

#[derive(Serialize)]
struct BuildResult {
    recovery_code: String,
    /// Dateien relativ zum Stick (vault/header.json, vault/index.bin, vault-2/…)
    files: Vec<OutFile>,
    /// Ordner, die angelegt werden müssen
    dirs: Vec<String>,
    /// Inhalt der Schlüsseldatei für den zweiten Stick
    second: Option<Vec<u8>>,
}

fn level_dir_name(k: usize) -> String {
    if k == 0 {
        "cache".into()
    } else {
        format!("cache-{}", k + 1)
    }
}

// ---- Start-Passwort beim Erstellen: erst `gate_new`, dann Bilder/Video mit `asset_seal*`,
// ---- zuletzt `build_vaults` (schreibt auch das verschlüsselte Manifest).

/// Legt das Tor (Start-Passwort, darf leer sein) für den neuen Stick an.
#[wasm_bindgen]
pub fn gate_new(password: &str) -> R<()> {
    let g = gate::new_gate(password).map_err(jerr)?;
    with(|st| {
        st.new_gate = Some(g);
        Ok(())
    })
}

fn new_gate_key(st: &State) -> R<SecretKey> {
    st.new_gate
        .as_ref()
        .map(|(_, k)| k.clone())
        .ok_or_else(|| jerr("Start-Passwort fehlt (gate_new)"))
}

/// Verschlüsselt eine kleine Datei (Rätselbild) für den neuen Stick.
#[wasm_bindgen]
pub fn asset_seal(name: &str, data: &[u8]) -> R<Vec<u8>> {
    with(|st| gate::seal_bytes(&new_gate_key(st)?, name, data).map_err(jerr))
}

#[derive(Serialize)]
struct AssetSealStart {
    handle: u32,
    #[serde(with = "serde_bytes")]
    header: Vec<u8>,
    chunk_size: usize,
}

/// Beginnt die blockweise Verschlüsselung einer großen Datei (Intro-Video).
#[wasm_bindgen]
pub fn asset_seal_begin(name: &str) -> R<JsValue> {
    with(|st| {
        let s = gate::asset_sealer(&new_gate_key(st)?, name);
        st.next_handle += 1;
        let h = st.next_handle;
        let out = AssetSealStart {
            handle: h,
            header: s.header_bytes(),
            chunk_size: rv_core::vault::CHUNK_SIZE,
        };
        st.asset_sealers.insert(h, s);
        to_js(&out)
    })
}

#[wasm_bindgen]
pub fn asset_seal_chunk(handle: u32, data: &[u8], last: bool) -> R<Vec<u8>> {
    with(|st| {
        let s = st
            .asset_sealers
            .get_mut(&handle)
            .ok_or_else(|| jerr("Verschlüsselung unbekannt"))?;
        let ct = s.seal_chunk(data, last).map_err(jerr)?;
        if last {
            st.asset_sealers.remove(&handle);
        }
        Ok(ct)
    })
}

/// Baut Rätsel und leere Tresore (wie `create_stick` der Desktop-App, ohne Dateizugriff).
/// Vorher muss [`gate_new`] gelaufen sein. Fragetexte und Hinweise landen verschlüsselt im
/// Manifest `intro/intro.bin` (in den Rätseldaten bleiben sie leer).
#[wasm_bindgen]
pub fn build_vaults(req: JsValue) -> R<JsValue> {
    let req: BuildReq = from_js(req)?;
    if req.stations.is_empty() {
        return Err(jerr("Mindestens eine Station ist nötig."));
    }
    let (gate_public, gate_key) = with(|st| {
        st.new_gate
            .clone()
            .ok_or_else(|| jerr("Start-Passwort fehlt (gate_new)"))
    })?;
    let mut manifest = Manifest {
        text: req.intro_text.clone(),
        shuffle_images: req.shuffle_images,
        pool: req.pool_total,
        videos: req
            .video
            .iter()
            .chain(req.videos.iter())
            .map(|v| VideoRef {
                file: v.file.clone(),
                ext: v.ext.clone(),
            })
            .collect(),
        ..Manifest::default()
    };
    for s in &req.stations {
        let (q, h) = match s {
            StationReq::Question { text, hint, .. } => {
                if text.trim().is_empty() {
                    return Err(jerr("Eine Frage hat keinen Text."));
                }
                (text.clone(), hint.clone())
            }
            StationReq::GeoPoint { text, hint, .. }
            | StationReq::ImageRadius { text, hint, .. }
            | StationReq::Places { text, hint, .. }
            | StationReq::Melody { text, hint, .. }
            | StationReq::Rhythm { text, hint, .. } => (text.clone(), hint.clone()),
            StationReq::Match {
                text,
                left,
                right,
                hint,
                map,
                ..
            } => {
                let right: &[MatchItem] = if map.is_some() { &[] } else { right };
                if left
                    .iter()
                    .chain(right)
                    .any(|m| m.image.is_none() && m.word.trim().is_empty())
                {
                    return Err(jerr("Beim Zuordnen ist ein Feld leer."));
                }
                (text.clone(), hint.clone())
            }
            StationReq::Choice {
                text,
                options,
                hint,
                ..
            } => {
                if options.iter().any(|o| o.trim().is_empty()) {
                    return Err(jerr("Eine Auswahlfrage hat eine leere Antwort."));
                }
                (text.clone(), hint.clone())
            }
            StationReq::ImageSequence { text, hint, .. }
            | StationReq::ImagePoint { text, hint, .. } => (text.clone(), hint.clone()),
        };
        manifest.questions.push(q);
        manifest.hints.push(h);
        manifest.place_labels.push(match s {
            StationReq::Places { places, .. } => places.iter().map(|p| p.label.clone()).collect(),
            _ => vec![],
        });
        manifest.maps.push(match s {
            StationReq::GeoPoint { view, .. } | StationReq::Places { view, .. } => {
                Some(view.unwrap_or_default())
            }
            _ => None,
        });
        manifest.choices.push(match s {
            StationReq::Choice { options, .. } => options.clone(),
            _ => vec![],
        });
        manifest.match_words.push(match s {
            StationReq::Match {
                left, right, map, ..
            } => {
                let w = |v: &[MatchItem]| -> Vec<String> {
                    v.iter()
                        .map(|m| {
                            if m.image.is_some() {
                                String::new()
                            } else {
                                m.word.trim().to_string()
                            }
                        })
                        .collect()
                };
                rv_riddle::gate::MatchWords {
                    left: w(left),
                    right: if map.is_some() { vec![] } else { w(right) },
                }
            }
            _ => Default::default(),
        });
    }
    if let Some(a) = &req.attempts {
        if a.max == 0 || a.max > 999 {
            return Err(jerr("Versuchsanzahl muss zwischen 1 und 999 liegen."));
        }
    }
    let specs: Vec<StationSpec> = req
        .stations
        .iter()
        .map(|s| {
            let mut sp = s.spec();
            sp.hint.clear();
            if let StationKind::Question { text, .. } = &mut sp.kind {
                text.clear();
            }
            sp
        })
        .collect();
    let ends = if req.levels.is_empty() {
        vec![specs.len()]
    } else {
        req.levels.clone()
    };
    // Zu zweit: bei zwei Sticks fließt eine Zufallsdatei vom zweiten Stick in das Rätsel ein.
    let mut second = None;
    let mut riddle_gate = SecretKey(*gate_key.as_bytes());
    if let Some(t) = &req.two {
        let mut two = gate::TwoPerson {
            owner: t.owner.clone(),
            sticks: t.sticks,
            check: String::new(),
        };
        two.validate(&ends, &req.optional).map_err(jerr)?;
        if t.sticks {
            let secret: [u8; 32] = rv_core::crypto::random_array();
            two.check = gate::second_check(&secret);
            riddle_gate = two.riddle_gate(&gate_key, Some(&secret)).map_err(jerr)?;
            second = Some(secret.to_vec());
        }
        manifest.two = Some(two);
    }
    let stage_field = rv_riddle::decoy::stage_field(req.stage.as_ref()).map_err(jerr)?;
    let no_stage = rv_riddle::decoy::stage_field(None).map_err(jerr)?;
    let code = RecoveryCode::generate();
    let opts = BuildOptions {
        attempts: req.attempts,
        ..BuildOptions::default()
    };
    let slots = build_hidden_optional(
        &specs,
        &ends,
        &req.optional,
        req.optional_miss,
        req.decoy,
        code.secret(),
        opts,
        Some((&gate_public, &riddle_gate)),
    )
    .map_err(jerr)?;
    let pool_key = (req.pool_total > 0).then(|| pool::key_from_gate(&gate_key));
    let mut files = vec![OutFile {
        path: format!("intro/{}", gate::MANIFEST_FILE),
        data: gate::seal_manifest(&gate_key, &manifest).map_err(jerr)?,
    }];
    // Aufgefüllter Stick: jeder echte Bereich bekommt ein festes Kontingent an Blöcken.
    if let Some(k) = &pool_key {
        files.push(OutFile {
            path: format!("intro/{}", pool::RESCUE_FILE),
            data: pool::seal_rescue(code.secret(), k, req.pool_total),
        });
    }
    let need: Vec<u32> = slots
        .iter()
        .filter_map(|s| s.rank)
        .map(|r| if r == 0 { req.decoy_need } else { 0 })
        .collect();
    let mut quotas = match pool_key {
        Some(_) => pool::distribute(req.pool_total, &need).map_err(jerr)?,
        None => Vec::new(),
    }
    .into_iter();
    for (k, slot) in slots.into_iter().enumerate() {
        let d = level_dir_name(k);
        let mut core = VaultCore::new(slot.header, slot.master).map_err(jerr)?;
        core.set_rank(slot.rank);
        // Jeder Tresor bekommt das gleich lange Feld, nur beim Scheintresor steht etwas darin.
        core.set_extra(if slot.rank == Some(0) {
            stage_field.clone()
        } else {
            no_stage.clone()
        });
        let mut index_quota = Vec::new();
        if pool_key.is_some() {
            if slot.rank.is_some() {
                index_quota = quotas.next().unwrap_or_default();
            }
            core.set_quota(req.pool_total, &index_quota);
        }
        let index = core.index_bin().map_err(jerr)?;
        files.push(OutFile {
            path: format!("{d}/header.json"),
            data: core.header().to_json().map_err(jerr)?,
        });
        files.push(OutFile {
            path: format!("{d}/index.bin"),
            data: match &pool_key {
                Some(k) => pool::wrap_index(k, &index),
                None => index,
            },
        });
    }
    // Alle Tresore teilen sich einen Datenordner.
    let dirs = vec![format!("{}/data", level_dir_name(0))];
    with(|st| {
        st.new_gate = None;
        st.new_pool = pool_key;
        Ok(())
    })?;
    to_js(&BuildResult {
        recovery_code: code.to_display(),
        files,
        dirs,
        second,
    })
}

/// Zufälliger Dateiname für eine verschlüsselte Datei (Rätselbild, Video).
#[wasm_bindgen]
pub fn random_image_name() -> String {
    gate::random_asset_name()
}

// ---------------------------------------------------------------- Aufgefüllter Stick

/// Pool-Schlüssel des geöffneten Sticks, falls er aufgefüllt ist.
fn pool_of(st: &State) -> Option<(SecretKey, u32)> {
    st.gate
        .as_ref()
        .filter(|(_, m)| m.pool > 0)
        .map(|(k, m)| (pool::key_from_gate(k), m.pool))
        .or_else(|| st.rescue.clone())
}

fn pool_key(st: &State) -> Option<SecretKey> {
    pool_of(st).map(|(k, _)| k)
}

fn open_core(st: &State, header: Header, master: SecretKey, index: &[u8]) -> R<VaultCore> {
    let pt = match pool_key(st) {
        Some(k) => pool::unwrap_index(&k, index).map_err(jerr)?,
        None => index.to_vec(),
    };
    VaultCore::open(header, master, &pt).map_err(jerr)
}

/// Größe eines Blocks auf dem Stick in Byte.
#[wasm_bindgen]
pub fn pool_slot_len() -> u32 {
    pool::SLOT_FILE_LEN as u32
}

#[derive(Serialize)]
struct Block {
    name: String,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

/// Füllblock `n` beim Erstellen (nach `build_vaults`).
#[wasm_bindgen]
pub fn pool_new_filler(n: u32) -> R<JsValue> {
    with(|st| {
        let k = st.new_pool.as_ref().ok_or_else(|| jerr("Kein Auffüllen"))?;
        to_js(&Block {
            name: pool::slot_name(k, n),
            data: pool::filler(k, n),
        })
    })
}

#[derive(Serialize)]
struct Pick {
    n: u32,
    name: String,
}

/// Blöcke, die neu geschrieben werden: alle (Auffrischen) oder eine Auswahl (Rauschen).
/// Leer, wenn der Stick nicht aufgefüllt ist.
#[wasm_bindgen]
pub fn pool_picks(full: bool) -> R<JsValue> {
    with(|st| {
        let Some((k, total)) = pool_of(st) else {
            return to_js(&Vec::<Pick>::new());
        };
        let picks = if full {
            (0..total).collect()
        } else {
            pool::noise_picks(total)
        };
        to_js(
            &picks
                .into_iter()
                .map(|n| Pick {
                    n,
                    name: pool::slot_name(&k, n),
                })
                .collect::<Vec<_>>(),
        )
    })
}

/// Neuer Inhalt für Block `n`: eigene freie Blöcke neues Füllmaterial, alle anderen nur neue
/// äußere Verschlüsselung. Leer = nicht anfassen.
#[wasm_bindgen]
pub fn pool_renew(n: u32, data: &[u8]) -> R<Vec<u8>> {
    with(|st| {
        let k = pool_key(st).ok_or_else(|| jerr("Kein Auffüllen"))?;
        if st
            .vaults
            .iter()
            .flatten()
            .any(|v| v.free_slots().contains(&n))
        {
            return Ok(pool::filler(&k, n));
        }
        Ok(pool::rewrap(&k, n, data).unwrap_or_default())
    })
}

/// `index.bin` neu verpacken (Inhalt unverändert).
#[wasm_bindgen]
pub fn pool_renew_index(level: usize, data: &[u8]) -> R<Vec<u8>> {
    with(|st| {
        let k = pool_key(st).ok_or_else(|| jerr("Kein Auffüllen"))?;
        let new = pool::wrap_index(&k, &pool::unwrap_index(&k, data).map_err(jerr)?);
        if let Some(l) = st.levels.get_mut(level) {
            l.index = new.clone();
        }
        Ok(new)
    })
}

#[derive(Serialize)]
struct PoolWriteStart {
    handle: u32,
    chunk_size: usize,
}

#[wasm_bindgen]
pub fn pool_write_begin(level: usize, path: &str) -> R<JsValue> {
    with(|st| {
        let file = vault(st, level)?.pool_begin(path).map_err(jerr)?;
        st.next_handle += 1;
        let h = st.next_handle;
        st.pool_writers
            .insert(h, (level, path.to_string(), file, 0));
        to_js(&PoolWriteStart {
            handle: h,
            chunk_size: pool::BLOCK,
        })
    })
}

#[wasm_bindgen]
pub fn pool_write_chunk(handle: u32, data: &[u8]) -> R<JsValue> {
    with(|st| {
        let k = pool_key(st).ok_or_else(|| jerr("Kein Auffüllen"))?;
        let (_, _, file, next) = st
            .pool_writers
            .get_mut(&handle)
            .ok_or_else(|| jerr("Schreibvorgang unbekannt"))?;
        let (n, block) = file.seal(&k, *next, data).map_err(jerr)?;
        *next += 1;
        to_js(&Block {
            name: pool::slot_name(&k, n),
            data: block,
        })
    })
}

#[wasm_bindgen]
pub fn pool_write_commit(handle: u32, size: f64) -> R<JsValue> {
    with(|st| {
        let (level, path, file, _) = st
            .pool_writers
            .remove(&handle)
            .ok_or_else(|| jerr("Schreibvorgang unbekannt"))?;
        vault(st, level)?
            .pool_commit(&path, file, size as u64)
            .map_err(jerr)?;
        change(st, level, vec![])
    })
}

#[derive(Serialize)]
struct PoolReadStart {
    handle: u32,
    names: Vec<String>,
}

#[wasm_bindgen]
pub fn pool_read_begin(level: usize, path: &str) -> R<JsValue> {
    with(|st| {
        let k = pool_key(st).ok_or_else(|| jerr("Kein Auffüllen"))?;
        let (file, size) = vault(st, level)?.pool_open(path).map_err(jerr)?;
        let names = file.slots.iter().map(|&n| pool::slot_name(&k, n)).collect();
        st.next_handle += 1;
        let h = st.next_handle;
        st.pool_readers.insert(h, (file, size));
        to_js(&PoolReadStart { handle: h, names })
    })
}

#[wasm_bindgen]
pub fn pool_read_chunk(handle: u32, index: usize, data: &[u8]) -> R<Vec<u8>> {
    with(|st| {
        let k = pool_key(st).ok_or_else(|| jerr("Kein Auffüllen"))?;
        let (file, size) = st
            .pool_readers
            .get(&handle)
            .ok_or_else(|| jerr("Lesevorgang unbekannt"))?;
        file.open(&k, index, data, *size).map_err(jerr)
    })
}

/// Freies Kontingent in Byte, `null` wenn der Stick nicht aufgefüllt ist.
#[wasm_bindgen]
pub fn fs_free_bytes(level: usize) -> R<JsValue> {
    with(|st| {
        let v = vault(st, level)?;
        Ok(match v.pool_total() {
            Some(_) => JsValue::from((v.free_slots().len() * pool::BLOCK) as f64),
            None => JsValue::NULL,
        })
    })
}

// ---------------------------------------------------------------- Stick

/// Übergibt Header und Index aller Ebenen des geöffneten Sticks. Sperrt alles.
#[wasm_bindgen]
pub fn stick_load(levels: JsValue) -> R<usize> {
    let levels: Vec<LevelFiles> = from_js(levels)?;
    with(|st| {
        for l in &levels {
            Header::from_json(&l.header).map_err(jerr)?;
        }
        let n = levels.len();
        st.levels = levels;
        st.vaults = (0..n).map(|_| None).collect();
        st.known.clear();
        st.sealers.clear();
        st.openers.clear();
        st.pool_writers.clear();
        st.pool_readers.clear();
        st.rescue = None;
        st.gate = None;
        Ok(n)
    })
}

#[wasm_bindgen]
pub fn stick_lock() {
    ST.with(|s| {
        let mut st = s.borrow_mut();
        let n = st.levels.len();
        st.vaults = (0..n).map(|_| None).collect();
        st.known.clear();
        st.sealers.clear();
        st.openers.clear();
        st.pool_writers.clear();
        st.pool_readers.clear();
        st.rescue = None;
        // Auch das Start-Passwort vergessen: danach kommt wieder die Passwortabfrage.
        st.gate = None;
    })
}

/// Hat der Stick ein Start-Passwort? (neue Sticks immer)
#[wasm_bindgen]
pub fn stick_has_gate() -> R<bool> {
    with(|st| Ok(public_of(&header_of(st, 0)?).map_err(jerr)?.gate.is_some()))
}

/// Wurde das Start-Passwort in dieser Sitzung schon richtig eingegeben?
#[wasm_bindgen]
pub fn stick_gate_is_open() -> bool {
    ST.with(|s| s.borrow().gate.is_some())
}

/// Prüft das Start-Passwort mit dem Manifest (`intro/intro.bin`). `false` = falsch.
#[wasm_bindgen]
pub fn stick_gate_open(password: &str, manifest: &[u8]) -> R<bool> {
    let gp = with(|st| {
        public_of(&header_of(st, 0)?)
            .map_err(jerr)?
            .gate
            .ok_or_else(|| jerr("Dieser Stick hat kein Start-Passwort."))
    })?;
    let key = gate::gate_key(&gp, password).map_err(jerr)?;
    match gate::open_manifest(&key, manifest) {
        Ok(m) => with(|st| {
            st.gate = Some((key, m));
            Ok(true)
        }),
        Err(rv_core::Error::WrongKey) => Ok(false),
        Err(e) => Err(jerr(e)),
    }
}

#[derive(Serialize)]
struct ManifestView {
    text: String,
    videos: Vec<VideoView>,
}

#[derive(Serialize)]
struct VideoView {
    file: String,
    ext: String,
}

/// Intro-Text und Video-Datei aus dem Manifest (`null` ohne Start-Passwort).
#[wasm_bindgen]
pub fn stick_manifest() -> R<JsValue> {
    with(|st| match &st.gate {
        None => Ok(JsValue::NULL),
        Some((_, m)) => to_js(&ManifestView {
            text: m.text.clone(),
            videos: m
                .all_videos()
                .iter()
                .map(|v| VideoView {
                    file: gate::asset_name(&v.file).to_string(),
                    ext: v
                        .ext
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .collect(),
                })
                .collect(),
        }),
    })
}

/// Zu zweit mit zwei Sticks: die Schlüsseldatei gehört zum Rätsel-Schlüssel.
fn riddle_gate_of(st: &State, gate: SecretKey, second: Option<&[u8]>) -> R<SecretKey> {
    match st.gate.as_ref().and_then(|(_, m)| m.two.as_ref()) {
        Some(t) => t.riddle_gate(&gate, second).map_err(jerr),
        None => Ok(gate),
    }
}

fn gate_key_of(st: &State) -> R<SecretKey> {
    st.gate
        .as_ref()
        .map(|(k, _)| k.clone())
        .ok_or_else(|| jerr("Bitte zuerst das Passwort eingeben."))
}

/// Entschlüsselt ein Rätselbild.
#[wasm_bindgen]
pub fn asset_open(name: &str, data: &[u8]) -> R<Vec<u8>> {
    with(|st| {
        gate::open_bytes(&gate_key_of(st)?, name, data)
            .map_err(|_| jerr("Ein Rätselbild ist beschädigt."))
    })
}

/// Beginnt das blockweise Entschlüsseln einer großen Datei (Intro-Video). Danach wie beim
/// Tresor `fs_read_header`, `fs_read_chunk`, `fs_read_end` mit dem Handle.
#[wasm_bindgen]
pub fn asset_read_begin(name: &str) -> R<JsValue> {
    with(|st| {
        let o = gate::asset_opener(&gate_key_of(st)?, name);
        st.next_handle += 1;
        let h = st.next_handle;
        st.openers.insert(h, o);
        to_js(&ReadStart {
            handle: h,
            blob: gate::asset_name(name).to_string(),
            size: 0.0,
            header_len: BlobOpener::HEADER_LEN,
        })
    })
}

fn header_of(st: &State, level: usize) -> R<Header> {
    let l = st.levels.get(level).ok_or_else(|| jerr("Ebene fehlt"))?;
    Header::from_json(&l.header).map_err(jerr)
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StationView {
    ImageSequence {
        images: Vec<String>,
        pick: usize,
        ordered: bool,
        hint: String,
        text: String,
    },
    ImagePoint {
        image: String,
        cols: u32,
        rows: u32,
        hint: String,
        text: String,
    },
    Question {
        text: String,
        words: u8,
        hint: String,
    },
    GeoPoint {
        text: String,
        hint: String,
        view: MapView,
    },
    /// Ort im eigenen Bild
    ImageRadius {
        image: String,
        text: String,
        hint: String,
    },
    /// Ortsrätsel: `image` = Kartenbild (sonst Online-Karte), `labels` = Namen der Orte
    Places {
        text: String,
        image: Option<String>,
        labels: Vec<String>,
        count: usize,
        need: usize,
        view: MapView,
        hint: String,
    },
    /// Auswahlfrage; `pick` 0 = Anzahl richtiger wird nicht verraten
    Choice {
        text: String,
        options: Vec<String>,
        pick: usize,
        hint: String,
    },
    /// Zuordnen: Bilder als Dateinamen in `riddle/`
    Match {
        text: String,
        left: Vec<ItemView>,
        right: Vec<ItemView>,
        map: Option<String>,
        need: usize,
        hint: String,
    },
    Melody {
        text: String,
        notes: usize,
        hint: String,
    },
    Rhythm {
        text: String,
        taps: usize,
        hint: String,
    },
}

#[derive(Serialize)]
struct ItemView {
    image: Option<String>,
    word: String,
}

#[derive(Serialize)]
struct RiddleView {
    stations: Vec<StationView>,
    levels: Vec<usize>,
    shuffle: bool,
    hidden: bool,
    two: Option<gate::TwoPerson>,
}

/// Öffentliche Rätseldaten. Bilder als Dateinamen in `riddle/` (die Browser-Seite lädt sie).
#[wasm_bindgen]
pub fn stick_riddle() -> R<JsValue> {
    with(|st| {
        let public = public_of(&header_of(st, 0)?).map_err(jerr)?;
        if public.gate.is_some() && st.gate.is_none() {
            return Err(jerr("Bitte zuerst das Passwort eingeben."));
        }
        let m = st.gate.as_ref().map(|(_, m)| m);
        let text_of = |i: usize, t: &str| -> String {
            m.and_then(|m| m.questions.get(i).cloned())
                .unwrap_or_else(|| t.to_string())
        };
        let hint_of = |i: usize, t: &str| -> String {
            m.and_then(|m| m.hints.get(i).cloned())
                .unwrap_or_else(|| t.to_string())
        };
        let file = |n: &str| n.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        let stations = public
            .stations
            .iter()
            .enumerate()
            .map(|(i, s)| match &s.kind {
                StationKind::ImageSequence {
                    images,
                    pick,
                    ordered,
                } => StationView::ImageSequence {
                    images: images.iter().map(|i| file(i)).collect(),
                    pick: *pick,
                    ordered: *ordered,
                    hint: hint_of(i, &s.hint),
                    text: text_of(i, ""),
                },
                StationKind::ImagePoint { image, cols, rows } => StationView::ImagePoint {
                    image: file(image),
                    cols: *cols,
                    rows: *rows,
                    hint: hint_of(i, &s.hint),
                    text: text_of(i, ""),
                },
                StationKind::Question { text, words, .. } => StationView::Question {
                    text: text_of(i, text),
                    words: *words,
                    hint: hint_of(i, &s.hint),
                },
                StationKind::ImageRadius { image, .. } => StationView::ImageRadius {
                    image: file(image),
                    text: text_of(i, ""),
                    hint: hint_of(i, &s.hint),
                },
                StationKind::Places {
                    image,
                    need,
                    places,
                    ..
                } => StationView::Places {
                    text: text_of(i, ""),
                    image: match image {
                        Some(i) => Some(file(i)),
                        None => None,
                    },
                    labels: m
                        .and_then(|m| m.place_labels.get(i).cloned())
                        .unwrap_or_default(),
                    count: places.len(),
                    need: *need,
                    view: m
                        .and_then(|m| m.maps.get(i).copied().flatten())
                        .unwrap_or_default(),
                    hint: hint_of(i, &s.hint),
                },
                StationKind::Choice {
                    count,
                    pick,
                    options,
                    ..
                } => StationView::Choice {
                    text: text_of(i, ""),
                    options: m
                        .and_then(|m| m.choices.get(i).cloned())
                        .filter(|o| o.len() == *count)
                        .unwrap_or_else(|| {
                            if options.len() == *count {
                                options.clone()
                            } else {
                                (1..=*count).map(|k| format!("Antwort {k}")).collect()
                            }
                        }),
                    pick: *pick,
                    hint: hint_of(i, &s.hint),
                },
                StationKind::Match {
                    left,
                    right,
                    map,
                    need,
                    ..
                } => {
                    let words = m.and_then(|m| m.match_words.get(i));
                    let items = |v: &[String], w: Option<&Vec<String>>| -> Vec<ItemView> {
                        v.iter()
                            .enumerate()
                            .map(|(k, name)| {
                                if name.is_empty() {
                                    ItemView {
                                        image: None,
                                        word: w
                                            .and_then(|w| w.get(k).cloned())
                                            .unwrap_or_else(|| format!("{}", k + 1)),
                                    }
                                } else {
                                    ItemView {
                                        image: Some(file(name)),
                                        word: String::new(),
                                    }
                                }
                            })
                            .collect()
                    };
                    StationView::Match {
                        text: text_of(i, ""),
                        left: items(left, words.map(|w| &w.left)),
                        right: items(right, words.map(|w| &w.right)),
                        map: map.as_ref().map(|mm| file(&mm.image)),
                        need: *need,
                        hint: hint_of(i, &s.hint),
                    }
                }
                StationKind::Melody { notes } => StationView::Melody {
                    text: text_of(i, ""),
                    notes: *notes,
                    hint: hint_of(i, &s.hint),
                },
                StationKind::Rhythm { taps } => StationView::Rhythm {
                    text: text_of(i, ""),
                    taps: *taps,
                    hint: hint_of(i, &s.hint),
                },
                StationKind::GeoPoint { .. } => StationView::GeoPoint {
                    text: text_of(i, ""),
                    hint: hint_of(i, &s.hint),
                    view: m
                        .and_then(|m| m.maps.get(i).copied().flatten())
                        .unwrap_or_default(),
                },
            })
            .collect();
        to_js(&RiddleView {
            stations,
            shuffle: m.is_some_and(|m| m.shuffle_images),
            two: m.and_then(|m| m.two.clone()),
            levels: public.level_ends(),
            hidden: public.hidden.is_some(),
        })
    })
}

fn counter(bytes: &JsValue) -> Counter {
    let v: Option<Vec<u8>> = if bytes.is_null() || bytes.is_undefined() {
        None
    } else {
        Some(js_sys::Uint8Array::new(bytes).to_vec())
    };
    Counter::from_bytes(v.as_deref())
}

/// Zustand des Versuchszählers. `attempts` = Inhalt von vault/attempts.json oder null.
#[wasm_bindgen]
pub fn stick_attempts(attempts: JsValue) -> R<JsValue> {
    with(|st| {
        let header = header_of(st, 0)?;
        // Verborgene Ebenen: den Zähler nicht anzeigen.
        if public_of(&header).map_err(jerr)?.hidden.is_some() {
            return to_js(&AttemptState::Unlimited);
        }
        to_js(&attempts::state_of(&counter(&attempts), &header))
    })
}

/// Verborgene Ebenen? (dann teilen sich alle Tresore den Datenordner des ersten)
#[wasm_bindgen]
pub fn stick_is_hidden() -> R<bool> {
    with(|st| {
        Ok(public_of(&header_of(st, 0)?)
            .map_err(jerr)?
            .hidden
            .is_some())
    })
}

/// Vor einem Versuch: neuer Zählerinhalt zum Speichern, oder null wenn kein Versuch erlaubt.
#[wasm_bindgen]
pub fn attempts_begin(attempts: JsValue) -> R<JsValue> {
    with(|st| {
        let mut c = counter(&attempts);
        let header = header_of(st, 0)?;
        let public = public_of(&header).map_err(jerr)?;
        // Verborgene Ebenen: immer weiter zählen, nie ablehnen (nur der Scheintresor geht dann noch).
        if public.hidden.is_some() {
            if public.attempts.is_some() {
                c.used = c.used.saturating_add(1);
            }
            return Ok(js_sys::Uint8Array::from(&c.to_bytes()[..]).into());
        }
        Ok(match attempts::state_of(&c, &header) {
            AttemptState::Unlimited => js_sys::Uint8Array::from(&c.to_bytes()[..]).into(),
            AttemptState::Remaining { .. } => {
                c.used += 1;
                js_sys::Uint8Array::from(&c.to_bytes()[..]).into()
            }
            _ => JsValue::NULL,
        })
    })
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum InputReq {
    ImageSequence {
        selection: Vec<usize>,
    },
    ImagePoint {
        x: f32,
        y: f32,
    },
    GeoPoint {
        lat: f64,
        lon: f64,
    },
    Choice {
        selection: Vec<usize>,
    },
    Places {
        marks: Vec<(f64, f64)>,
    },
    Match {
        #[serde(default)]
        pairs: Vec<Option<usize>>,
        #[serde(default)]
        points: Vec<Option<(f64, f64)>>,
    },
    Melody {
        intervals: Vec<f32>,
    },
    Rhythm {
        iois: Vec<f32>,
    },
    Question {
        text: String,
    },
}

#[derive(Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
enum UnlockReply {
    Unlocked {
        /// false = nur der Scheintresor (Zähler bleibt stehen)
        real: bool,
    },
    Failed {
        attempts: AttemptState,
        /// Neuer Inhalt von vault/header.json, falls der Rätsel-Slot gelöscht wurde.
        #[serde(with = "serde_bytes", skip_serializing_if = "Vec::is_empty")]
        new_header: Vec<u8>,
    },
    TooMany {
        combinations: usize,
    },
    NoAttemptsLeft {
        attempts: AttemptState,
    },
}

/// Entsperrt Ebene `level`. Der Versuch muss vorher mit [`attempts_begin`] gezählt und
/// gespeichert sein; `attempts` ist der Zählerstand danach. Bei `too_many` wurde kein Versuch
/// verbraucht (die Browser-Seite stellt den alten Zähler wieder her).
#[wasm_bindgen]
pub fn stick_unlock(
    level: usize,
    inputs: JsValue,
    attempts: JsValue,
    second: Option<Vec<u8>>,
    progress: &js_sys::Function,
) -> R<JsValue> {
    let inputs: Vec<InputReq> = from_js(inputs)?;
    let inputs: Vec<Input> = inputs
        .into_iter()
        .map(|i| match i {
            InputReq::ImageSequence { selection } => Input::ImageSequence(selection),
            InputReq::ImagePoint { x, y } => Input::ImagePoint { x, y },
            InputReq::GeoPoint { lat, lon } => Input::GeoPoint { lat, lon },
            InputReq::Choice { selection } => Input::Choice(selection),
            InputReq::Places { marks } => Input::Places(marks),
            InputReq::Match { pairs, points } => Input::Match { pairs, points },
            InputReq::Melody { intervals } => Input::Melody(intervals),
            InputReq::Rhythm { iois } => Input::Rhythm(iois),
            InputReq::Question { text } => Input::Question(text),
        })
        .collect();
    let c = counter(&attempts);
    with(|st| {
        if public_of(&header_of(st, 0)?)
            .map_err(jerr)?
            .hidden
            .is_some()
        {
            return to_js(&unlock_hidden_web(
                st,
                &inputs,
                c.used,
                second.as_deref(),
                progress,
            )?);
        }
        let mut base = header_of(st, 0)?;
        let header = header_of(st, level)?;
        if !base.has_slot(SlotKind::Riddle) {
            return to_js(&UnlockReply::NoAttemptsLeft {
                attempts: AttemptState::Wiped,
            });
        }
        let known = st.known.clone();
        let gate = if public_of(&base).map_err(jerr)?.gate.is_some() {
            Some(gate_key_of(st)?)
        } else {
            None
        };
        let res = unlock_level_gated(
            &header,
            level,
            &known,
            &inputs,
            thesaurus(st)?,
            gate.as_ref(),
            &mut |done, total| {
                let _ = progress.call2(
                    &JsValue::NULL,
                    &JsValue::from(done as u32),
                    &JsValue::from(total as u32),
                );
            },
            &mut || true,
        )
        .map_err(jerr)?;
        match res {
            LevelResult::Unlocked { master, secrets } => {
                let idx = st.levels[level].index.clone();
                st.vaults[level] = Some(open_core(st, header, master, &idx)?);
                // Niedrigere Ebenen gleich mit öffnen.
                let ends = public_of(&base).map_err(jerr)?.level_ends();
                for (j, &end) in ends.iter().enumerate().take(level) {
                    if st.vaults[j].is_some() {
                        continue;
                    }
                    let h = header_of(st, j)?;
                    let refs: Vec<&SecretKey> = secrets[..end].iter().collect();
                    let m = h
                        .unlock(SlotKind::Riddle, &combine_gated(gate.as_ref(), &refs))
                        .map_err(jerr)?;
                    let idx = st.levels[j].index.clone();
                    st.vaults[j] = Some(open_core(st, h, m, &idx)?);
                }
                st.known = secrets;
                to_js(&UnlockReply::Unlocked { real: true })
            }
            LevelResult::Failed { .. } => {
                let (state, changed) = attempts::after_failure_of(&c, &mut base);
                let new_header = if changed {
                    let j = base.to_json().map_err(jerr)?;
                    st.levels[0].header = j.clone();
                    j
                } else {
                    Vec::new()
                };
                to_js(&UnlockReply::Failed {
                    attempts: state,
                    new_header,
                })
            }
            LevelResult::TooManyCombinations { combinations } => {
                to_js(&UnlockReply::TooMany { combinations })
            }
            LevelResult::Refused => to_js(&UnlockReply::NoAttemptsLeft {
                attempts: attempts::state_of(&c, &base),
            }),
        }
    })
}

/// Alle Stationen auf einmal. `used`: Versuche einschließlich dieses.
fn unlock_hidden_web(
    st: &mut State,
    inputs: &[Input],
    used: u32,
    second: Option<&[u8]>,
    progress: &js_sys::Function,
) -> R<UnlockReply> {
    let mut headers = Vec::new();
    for k in 0..st.levels.len() {
        headers.push(header_of(st, k)?);
    }
    let public = public_of(&headers[0]).map_err(jerr)?;
    let exhausted = public.attempts.is_some_and(|p| used > p.max);
    let gate = if public.gate.is_some() {
        Some(riddle_gate_of(st, gate_key_of(st)?, second)?)
    } else {
        None
    };
    let res = unlock_hidden(
        &headers,
        inputs,
        thesaurus(st)?,
        gate.as_ref(),
        exhausted,
        &mut |done, total| {
            let _ = progress.call2(
                &JsValue::NULL,
                &JsValue::from(done as u32),
                &JsValue::from(total as u32),
            );
        },
        &mut || true,
    )
    .map_err(jerr)?;
    let locked = public.attempts.is_some_and(|p| used >= p.max);
    Ok(match res {
        HiddenResult::Opened { areas, real } => {
            st.vaults = (0..st.levels.len()).map(|_| None).collect();
            for o in areas {
                let core = open_core(
                    st,
                    headers[o.slot].clone(),
                    o.master,
                    &st.levels[o.slot].index,
                )?;
                st.vaults[o.slot] = Some(core);
            }
            UnlockReply::Unlocked { real }
        }
        HiddenResult::Failed if exhausted => UnlockReply::NoAttemptsLeft {
            attempts: AttemptState::Locked,
        },
        HiddenResult::Failed => UnlockReply::Failed {
            attempts: if locked {
                AttemptState::Locked
            } else {
                AttemptState::Unlimited
            },
            new_header: Vec::new(),
        },
        HiddenResult::TooManyCombinations { combinations } => UnlockReply::TooMany { combinations },
        HiddenResult::Refused => UnlockReply::NoAttemptsLeft {
            attempts: AttemptState::Locked,
        },
    })
}

#[derive(Serialize)]
struct Areas {
    areas: Vec<usize>,
    decoy: Option<usize>,
    hidden: bool,
    /// Schein-Rätsel, das vor dem Scheintresor kommt (nur wenn sonst nichts offen ist)
    stage: Option<rv_riddle::decoy::Stage>,
}

/// Geöffnete Tresore, höchste Ebene zuerst; `decoy` nur, wenn zusätzlich zu echten offen.
#[wasm_bindgen]
pub fn stick_areas() -> R<JsValue> {
    with(|st| {
        let mut open: Vec<(u8, usize)> = st
            .vaults
            .iter()
            .enumerate()
            .filter_map(|(k, v)| v.as_ref().map(|v| (v.rank().unwrap_or(0), k)))
            .collect();
        open.sort_by(|a, b| b.cmp(a));
        let real = open.iter().any(|(r, _)| *r > 0);
        to_js(&Areas {
            hidden: public_of(&header_of(st, 0)?)
                .map_err(jerr)?
                .hidden
                .is_some(),
            areas: open
                .iter()
                .filter(|(r, _)| !real || *r > 0)
                .map(|(_, k)| *k)
                .collect(),
            decoy: open.iter().find(|(r, _)| real && *r == 0).map(|(_, k)| *k),
            stage: open
                .iter()
                .find(|(r, _)| !real && *r == 0)
                .and_then(|(_, k)| st.vaults[*k].as_ref())
                .and_then(|v| rv_riddle::decoy::read_stage(v.extra())),
        })
    })
}

/// Zum Befüllen beim Erstellen: öffnet den Scheintresor und liefert seinen Platz.
#[wasm_bindgen]
pub fn open_decoy(second: Option<Vec<u8>>) -> R<Option<usize>> {
    with(|st| {
        let mut headers = Vec::new();
        for k in 0..st.levels.len() {
            headers.push(header_of(st, k)?);
        }
        let gate = match gate_key_of(st).ok() {
            Some(g) => Some(riddle_gate_of(st, g, second.as_deref())?),
            None => None,
        };
        let Some(o) = rv_riddle::hidden::open_decoy(&headers, gate.as_ref()).map_err(jerr)? else {
            return Ok(None);
        };
        let core = open_core(
            st,
            headers[o.slot].clone(),
            o.master,
            &st.levels[o.slot].index,
        )?;
        st.vaults[o.slot] = Some(core);
        Ok(Some(o.slot))
    })
}

#[derive(Serialize)]
struct DecoyZip {
    name: String,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

/// Prüft das Schein-Rätsel, bevor etwas geschrieben wird.
#[wasm_bindgen]
pub fn check_stage(stage: JsValue) -> R<()> {
    let s: rv_riddle::decoy::Stage = from_js(stage)?;
    rv_riddle::decoy::stage_field(Some(&s))
        .map(|_| ())
        .map_err(jerr)
}

/// ZIP für den Scheintresor; `null`, wenn nichts hineinkommt. `files`: [Name, Bytes].
#[wasm_bindgen]
pub fn decoy_zip(
    zip_name: &str,
    doc_name: &str,
    doc_text: &str,
    files: JsValue,
    password: &str,
) -> R<JsValue> {
    let files: Vec<(String, serde_bytes::ByteBuf)> = from_js(files)?;
    let extra = files.into_iter().map(|(n, d)| (n, d.into_vec())).collect();
    let zip = rv_riddle::decoy::pack(doc_name, doc_text, extra, password).map_err(jerr)?;
    to_js(&zip.map(|data| DecoyZip {
        name: rv_riddle::decoy::zip_file_name(zip_name),
        data,
    }))
}

/// Notfall-Code: öffnet alle Ebenen. `false` = falscher Code.
#[wasm_bindgen]
pub fn stick_unlock_recovery(code: &str, rescue: Option<Vec<u8>>) -> R<bool> {
    let code = RecoveryCode::parse(code)
        .map_err(|_| jerr("Der Notfall-Code ist ungültig (Tippfehler?)."))?;
    with(|st| {
        let hidden = public_of(&header_of(st, 0)?)
            .map_err(jerr)?
            .hidden
            .is_some();
        st.rescue = rescue
            .as_deref()
            .and_then(|d| pool::open_rescue(code.secret(), d));
        let mut opened = Vec::new();
        for (k, l) in st.levels.iter().enumerate() {
            let h = header_of(st, k)?;
            match h.unlock(SlotKind::Recovery, code.secret()) {
                Ok(m) => opened.push(Some(open_core(st, h, m, &l.index)?)),
                // Verborgene Ebenen: Füllplätze lassen sich mit keinem Code öffnen.
                Err(rv_core::Error::WrongKey) if hidden => opened.push(None),
                Err(rv_core::Error::WrongKey) => return Ok(false),
                Err(e) => return Err(jerr(e)),
            }
        }
        if opened.iter().all(|v| v.is_none()) {
            return Ok(false);
        }
        st.vaults = opened;
        st.known.clear();
        Ok(true)
    })
}

#[wasm_bindgen]
pub fn stick_levels() -> R<JsValue> {
    with(|st| to_js(&st.vaults.iter().map(|v| v.is_some()).collect::<Vec<_>>()))
}

// ---------------------------------------------------------------- Datei-Browser

fn vault(st: &mut State, level: usize) -> R<&mut VaultCore> {
    st.vaults
        .get_mut(level)
        .and_then(|v| v.as_mut())
        .ok_or_else(|| jerr("Diese Ebene ist gesperrt"))
}

fn join(dir: &str, name: &str) -> String {
    if dir == "/" || dir.is_empty() {
        format!("/{name}")
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

#[derive(Serialize)]
struct FileEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified: u64,
}

#[wasm_bindgen]
pub fn fs_list(level: usize, dir: &str) -> R<JsValue> {
    with(|st| {
        let v = vault(st, level)?;
        let out: Vec<FileEntry> = v
            .list(dir)
            .map_err(jerr)?
            .into_iter()
            .map(|(name, e)| FileEntry {
                path: join(dir, &name),
                name,
                is_dir: e.kind == EntryKind::Dir,
                size: e.size,
                modified: e.modified,
            })
            .collect();
        to_js(&out)
    })
}

#[derive(Serialize)]
struct Stat {
    is_dir: bool,
    size: u64,
}

/// `null`, wenn es den Pfad nicht gibt.
#[wasm_bindgen]
pub fn fs_stat(level: usize, path: &str) -> R<JsValue> {
    with(|st| match vault(st, level)?.stat(path) {
        Ok(e) => to_js(&Stat {
            is_dir: e.kind == EntryKind::Dir,
            size: e.size,
        }),
        Err(_) => Ok(JsValue::NULL),
    })
}

#[wasm_bindgen]
pub fn fs_total_size(level: usize) -> R<f64> {
    with(|st| Ok(vault(st, level)?.total_size() as f64))
}

/// Ergebnis einer Änderung: neuer Index zum Speichern und freigewordene Blobs.
#[derive(Serialize)]
struct Change {
    #[serde(with = "serde_bytes")]
    index: Vec<u8>,
    drop_blobs: Vec<String>,
}

fn change(st: &mut State, level: usize, drop_blobs: Vec<String>) -> R<JsValue> {
    let mut index = vault(st, level)?.index_bin().map_err(jerr)?;
    if let Some(k) = pool_key(st) {
        index = pool::wrap_index(&k, &index);
    }
    st.levels[level].index = index.clone();
    to_js(&Change { index, drop_blobs })
}

#[wasm_bindgen]
pub fn fs_mkdir(level: usize, path: &str) -> R<JsValue> {
    with(|st| {
        vault(st, level)?.mkdir(path).map_err(jerr)?;
        change(st, level, vec![])
    })
}

#[wasm_bindgen]
pub fn fs_rename(level: usize, from: &str, to: &str) -> R<JsValue> {
    with(|st| {
        vault(st, level)?.rename(from, to).map_err(jerr)?;
        change(st, level, vec![])
    })
}

#[wasm_bindgen]
pub fn fs_remove(level: usize, paths: JsValue) -> R<JsValue> {
    let paths: Vec<String> = from_js(paths)?;
    with(|st| {
        let mut blobs = Vec::new();
        for p in &paths {
            blobs.extend(vault(st, level)?.remove(p).map_err(jerr)?);
        }
        change(st, level, blobs)
    })
}

#[derive(Serialize)]
struct WriteStart {
    handle: u32,
    blob: String,
    #[serde(with = "serde_bytes")]
    header: Vec<u8>,
    chunk_size: usize,
}

/// Beginnt eine neue Datei. Danach `fs_write_chunk` je Block, dann `fs_write_commit`.
#[wasm_bindgen]
pub fn fs_write_begin(level: usize, path: &str) -> R<JsValue> {
    with(|st| {
        let sealer = vault(st, level)?.begin_file(path).map_err(jerr)?;
        st.next_handle += 1;
        let h = st.next_handle;
        let out = WriteStart {
            handle: h,
            blob: sealer.id().to_string(),
            header: sealer.header_bytes(),
            chunk_size: rv_core::vault::CHUNK_SIZE,
        };
        st.sealers.insert(h, (level, path.to_string(), sealer));
        to_js(&out)
    })
}

#[wasm_bindgen]
pub fn fs_write_chunk(handle: u32, data: &[u8], last: bool) -> R<Vec<u8>> {
    with(|st| {
        let (_, _, s) = st
            .sealers
            .get_mut(&handle)
            .ok_or_else(|| jerr("Schreibvorgang unbekannt"))?;
        s.seal_chunk(data, last).map_err(jerr)
    })
}

/// Trägt die fertige Datei ein. Gibt den neuen Index und ggf. den ersetzten Blob zurück.
#[wasm_bindgen]
pub fn fs_write_commit(handle: u32, size: f64) -> R<JsValue> {
    with(|st| {
        let (level, path, s) = st
            .sealers
            .remove(&handle)
            .ok_or_else(|| jerr("Schreibvorgang unbekannt"))?;
        let old = vault(st, level)?
            .commit_file(&path, &s, size as u64)
            .map_err(jerr)?;
        change(st, level, old.into_iter().collect())
    })
}

#[wasm_bindgen]
pub fn fs_write_abort(handle: u32) {
    ST.with(|s| {
        s.borrow_mut().sealers.remove(&handle);
    })
}

#[derive(Serialize)]
struct ReadStart {
    handle: u32,
    blob: String,
    size: f64,
    header_len: usize,
}

/// Beginnt das Lesen einer Datei. Danach `fs_read_header` mit den ersten `header_len` Byte
/// des Blobs, dann `fs_read_chunk` je Block.
#[wasm_bindgen]
pub fn fs_read_begin(level: usize, path: &str) -> R<JsValue> {
    with(|st| {
        let (id, size, opener) = vault(st, level)?.open_file(path).map_err(jerr)?;
        st.next_handle += 1;
        let h = st.next_handle;
        st.openers.insert(h, opener);
        to_js(&ReadStart {
            handle: h,
            blob: id,
            size: size as f64,
            header_len: BlobOpener::HEADER_LEN,
        })
    })
}

/// Gibt die Länge eines vollen verschlüsselten Blocks zurück.
#[wasm_bindgen]
pub fn fs_read_header(handle: u32, hdr: &[u8]) -> R<usize> {
    with(|st| {
        st.openers
            .get_mut(&handle)
            .ok_or_else(|| jerr("Lesevorgang unbekannt"))?
            .read_header(hdr)
            .map_err(jerr)
    })
}

#[wasm_bindgen]
pub fn fs_read_chunk(handle: u32, ct: &[u8], counter: u32, last: bool) -> R<Vec<u8>> {
    with(|st| {
        st.openers
            .get(&handle)
            .ok_or_else(|| jerr("Lesevorgang unbekannt"))?
            .open_chunk(ct, counter, last)
            .map_err(jerr)
    })
}

#[wasm_bindgen]
pub fn fs_read_end(handle: u32) {
    ST.with(|s| {
        s.borrow_mut().openers.remove(&handle);
    })
}
