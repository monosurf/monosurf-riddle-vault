//! Ersteller-Assistent: Stick vorbereiten, Rätsel bauen, Tresor anlegen.

use crate::common::*;
use rv_core::crypto::SecretKey;
use rv_core::pool;
use rv_core::vault::write_slot;
use rv_core::{KdfParams, RecoveryCode, Vault};
use rv_riddle::gate::{self, Manifest, MapView, TwoPerson, VideoRef};
use rv_riddle::{
    answer_would_match, estimate_strength, geo_cell_for, question_keys, AnswerMode, BuildOptions,
    Solution, StationKind, StationSpec,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Runtime};

#[derive(Serialize)]
pub struct SynsetInfo {
    key: String,
    members: Vec<String>,
}

#[derive(Serialize)]
pub struct ConceptInfo {
    /// Erkannte Inhaltswörter (kanonisch), zur Kontrolle
    words: Vec<String>,
    exact_key: Option<String>,
    /// Schlüssel mit Groß-/Kleinschreibung (`word:`)
    case_key: Option<String>,
    synsets: Vec<SynsetInfo>,
}

/// Analysiert einen vom Ersteller eingegebenen Antwortbegriff.
#[tauri::command]
pub fn lookup_concept(concept: String) -> ConceptInfo {
    let t = thesaurus();
    let words = rv_riddle::normalize::content_tokens(&concept);
    let exact_key = question_keys(&concept, AnswerMode::Exact, t)
        .into_iter()
        .next();
    let synsets = t
        .synsets_for(&concept)
        .into_iter()
        .map(|s| SynsetInfo {
            key: s.key.clone(),
            members: s.members.clone(),
        })
        .collect();
    ConceptInfo {
        words,
        case_key: rv_riddle::question_key_case(&concept),
        exact_key,
        synsets,
    }
}

/// Prüft, ob ein Beispielsatz akzeptiert würde.
#[tauri::command]
pub fn test_answer(
    mode: AnswerMode,
    words: u8,
    keys: Vec<String>,
    text: String,
    case_sensitive: Option<bool>,
) -> bool {
    let kind = StationKind::Question {
        text: String::new(),
        mode,
        words,
        sizes: vec![],
        case: case_sensitive.unwrap_or(false),
    };
    answer_would_match(&kind, &keys, &text, thesaurus())
}

/// Inhaltswörter eines Satzes (für die Chip-Anzeige).
#[tauri::command]
pub fn analyze_answer(text: String) -> Vec<String> {
    rv_riddle::normalize::content_tokens(&text)
}

#[tauri::command]
pub fn image_preview(path: String, max: Option<u32>) -> CmdResult<String> {
    image_data_url(Path::new(&path), max.unwrap_or(400))
}

#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationReq {
    ImageSequence {
        images: Vec<String>,
        pick: usize,
        ordered: bool,
        solution: Vec<usize>,
        hint: String,
        /// Fragetext über dem Rätsel (leer = Standard)
        #[serde(default)]
        text: String,
    },
    ImagePoint {
        image: String,
        cols: u32,
        rows: u32,
        x: f32,
        y: f32,
        hint: String,
        #[serde(default)]
        text: String,
    },
    Question {
        text: String,
        mode: AnswerMode,
        words: u8,
        keys: Vec<String>,
        hint: String,
        /// Groß-/Kleinschreibung beachten
        #[serde(default)]
        case: bool,
    },
    /// Ort auf der Karte; `radius` in Metern, `view`: Start-Ausschnitt beim Rätsel.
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
        lat: f64,
        lon: f64,
        radius: f64,
        #[serde(default)]
        text: String,
        hint: String,
        #[serde(default)]
        view: Option<MapView>,
    },
    /// Zuordnen: `left` je Element Bild oder Wort; rechts entweder Elemente (`right`, mit
    /// Ablenkern, `solution` = Index rechts je linkem Element) oder ein Kartenbild (`map`,
    /// `points` = Ort je linkem Element). `need` Paare müssen stimmen.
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
    /// Melodie summen: Halbtonschritte zwischen den Tönen (aus der Aufnahme)
    Melody {
        #[serde(default)]
        text: String,
        intervals: Vec<f32>,
        #[serde(default)]
        hint: String,
    },
    /// Rhythmus klopfen: Abstände zwischen den Schlägen in ms
    Rhythm {
        #[serde(default)]
        text: String,
        iois: Vec<f32>,
        #[serde(default)]
        hint: String,
    },
}

/// Ein Element beim Zuordnen: Bildpfad oder Wort
#[derive(Deserialize, Clone, Default)]
pub struct MatchItem {
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub word: String,
}

fn match_kind(
    left: Vec<String>,
    right: Vec<String>,
    map: Option<String>,
    aspect: f32,
    need: usize,
    points: &[PlaceReq],
) -> StationKind {
    StationKind::Match {
        map: map.map(|image| rv_riddle::MatchMap {
            image,
            aspect,
            cells: points.iter().map(|p| p.radius).collect(),
        }),
        left,
        right: right.clone(),
        need,
        shares: vec![],
        slot_bits: 0,
        kdf: KdfParams::TEST,
    }
}

impl StationReq {
    /// Lösung der Station (ohne Bilder)
    fn solution(&self) -> Solution {
        match self {
            StationReq::ImageSequence { solution, .. } => Solution::ImageSequence(solution.clone()),
            StationReq::ImagePoint { x, y, .. } | StationReq::ImageRadius { x, y, .. } => {
                Solution::ImagePoint { x: *x, y: *y }
            }
            StationReq::Question { keys, .. } => Solution::Question(keys.clone()),
            StationReq::Choice { solution, .. } => Solution::Choice(solution.clone()),
            StationReq::Places { places, .. } => {
                Solution::Places(places.iter().map(|p| (p.a, p.b)).collect())
            }
            StationReq::GeoPoint { lat, lon, .. } => Solution::GeoPoint {
                lat: *lat,
                lon: *lon,
            },
            StationReq::Match {
                solution, points, ..
            } => Solution::Match {
                pairs: solution.clone(),
                points: points.iter().map(|p| (p.a, p.b)).collect(),
            },
            StationReq::Melody { intervals, .. } => {
                Solution::Melody(rv_riddle::melody_classes(intervals))
            }
            StationReq::Rhythm { iois, .. } => Solution::Rhythm(rv_riddle::rhythm_classes(iois)),
        }
    }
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
                    geo_cell_for(p.radius, p.a)
                },
                share: String::new(),
                tag: 0,
            })
            .collect(),
        kdf: KdfParams::TEST, // wird beim Bauen gesetzt
    }
}

impl StationReq {
    /// Stationstyp mit Platzhalter-Bildnamen – reicht für die Stärke-Schätzung.
    fn kind_for_estimate(&self) -> StationKind {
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
            StationReq::ImagePoint { cols, rows, .. } => StationKind::ImagePoint {
                image: String::new(),
                cols: *cols,
                rows: *rows,
            },
            StationReq::ImageRadius { radius, aspect, .. } => StationKind::ImageRadius {
                image: String::new(),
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
                cell: geo_cell_for(*radius, *lat),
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
            StationReq::Match {
                left,
                right,
                map,
                aspect,
                need,
                points,
                ..
            } => match_kind(
                vec![String::new(); left.len()],
                if map.is_some() {
                    vec![]
                } else {
                    vec![String::new(); right.len()]
                },
                map.as_ref().map(|_| String::new()),
                *aspect,
                *need,
                points,
            ),
            StationReq::Melody { intervals, .. } => StationKind::Melody {
                notes: intervals.len() + 1,
            },
            StationReq::Rhythm { iois, .. } => StationKind::Rhythm {
                taps: iois.len() + 1,
            },
        }
    }
}

#[derive(Serialize)]
pub struct LevelStrength {
    strangers_bits: f64,
    strangers_rating: &'static str,
    acquaintances_bits: f64,
    acquaintances_rating: &'static str,
}

#[derive(Serialize)]
pub struct StrengthInfo {
    strangers_bits: f64,
    strangers_rating: &'static str,
    acquaintances_bits: f64,
    acquaintances_rating: &'static str,
    per_station: Vec<f64>,
    levels: Vec<LevelStrength>,
    /// Grobe Stärke des Start-Passworts (0 = leer). Zählt nicht zum Rätsel.
    password_bits: f64,
}

/// Prüft jede Station; je Station `None` (in Ordnung) oder ein Hinweis.
#[tauri::command]
pub fn check_stations(stations: Vec<StationReq>) -> Vec<Option<String>> {
    stations
        .iter()
        .map(|s| {
            let solution = s.solution();
            rv_riddle::check_station(&StationSpec {
                kind: s.kind_for_estimate(),
                hint: String::new(),
                solution,
            })
            .err()
        })
        .collect()
}

#[tauri::command]
pub fn strength(
    stations: Vec<StationReq>,
    levels: Option<Vec<usize>>,
    password: Option<String>,
    optional: Option<Vec<usize>>,
    optional_miss: Option<usize>,
) -> StrengthInfo {
    let kinds: Vec<StationKind> = stations.iter().map(|s| s.kind_for_estimate()).collect();
    let answers: Vec<usize> = stations
        .iter()
        .map(|s| match s {
            StationReq::Question { keys, .. } => keys.len().max(1),
            _ => 1,
        })
        .collect();
    let a = estimate_strength(&kinds, &answers, 14.0);
    let b = estimate_strength(&kinds, &answers, 7.0);
    let ends = levels
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| vec![kinds.len()]);
    let (opt, miss) = (optional.unwrap_or_default(), optional_miss.unwrap_or(0));
    let mut start = 0;
    let level_bits: Vec<(f64, f64)> = ends
        .iter()
        .map(|&end| {
            let r = start..end;
            start = end;
            (
                rv_riddle::optional_bits(&a.per_station, r.clone(), &opt, miss),
                rv_riddle::optional_bits(&b.per_station, r, &opt, miss),
            )
        })
        .collect();
    let all = 0..a.per_station.len();
    let strangers = rv_riddle::optional_bits(&a.per_station, all.clone(), &opt, miss);
    let known = rv_riddle::optional_bits(&b.per_station, all, &opt, miss);
    let levels = level_bits
        .into_iter()
        .map(|(x, y)| LevelStrength {
            strangers_bits: x,
            strangers_rating: rv_riddle::rating(x),
            acquaintances_bits: y,
            acquaintances_rating: rv_riddle::rating(y),
        })
        .collect();
    StrengthInfo {
        levels,
        strangers_bits: strangers,
        strangers_rating: rv_riddle::rating(strangers),
        acquaintances_bits: known,
        acquaintances_rating: rv_riddle::rating(known),
        per_station: a.per_station,
        password_bits: gate::password_bits(password.as_deref().unwrap_or("")),
    }
}

#[derive(Deserialize, Clone)]
pub struct CreateReq {
    pub target: String,
    pub title: String,
    pub intro_text: String,
    pub video: Option<String>,
    /// Mehrere Intro-Videos in Abspielreihenfolge (zusätzlich zu `video`).
    #[serde(default)]
    pub videos: Vec<String>,
    /// Bilder auf dem Stick bei jedem Start mischen.
    #[serde(default)]
    pub shuffle_images: bool,
    /// Start-Passwort (darf leer sein, wird trotzdem abgefragt).
    #[serde(default)]
    pub password: String,
    pub stations: Vec<StationReq>,
    #[serde(default)]
    pub attempts: Option<rv_riddle::AttemptPolicy>,
    /// Ebenen: Ende (exklusiv) der Stationen je Ebene. Leer = eine Ebene.
    #[serde(default)]
    pub levels: Vec<usize>,
    /// Kann-Stationen (Indizes) und wie viele davon falsch sein dürfen.
    #[serde(default)]
    pub optional: Vec<usize>,
    #[serde(default)]
    pub optional_miss: usize,
    /// Scheintresor: öffnet, wenn nichts passt.
    #[serde(default)]
    pub decoy: Option<DecoyReq>,
    /// Stick bis zu dieser Größe auffüllen (Byte, 0 = nicht auffüllen).
    #[serde(default)]
    pub fill_bytes: u64,
    /// Zu zweit öffnen
    #[serde(default)]
    pub two: Option<TwoReq>,
}

#[derive(Deserialize, Clone, Default)]
pub struct TwoReq {
    pub owner: Vec<u8>,
    #[serde(default)]
    pub sticks: bool,
    /// Ordner auf dem zweiten Stick
    #[serde(default)]
    pub key_target: Option<String>,
}

/// Inhalt des Scheintresors.
#[derive(Deserialize, Clone, Default)]
pub struct DecoyReq {
    #[serde(default)]
    pub zip_password: String,
    #[serde(default)]
    pub zip_name: String,
    #[serde(default)]
    pub doc_name: String,
    #[serde(default)]
    pub doc_text: String,
    /// Dateien, die mit in die ZIP kommen
    #[serde(default)]
    pub zip_files: Vec<String>,
    /// Dateien, die offen im Scheintresor liegen
    #[serde(default)]
    pub files: Vec<String>,
    /// Schein-Rätsel vor dem Scheintresor
    #[serde(default)]
    pub stage: Option<rv_riddle::decoy::Stage>,
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Datei".into())
}

/// ZIP des Scheintresors (vor dem Schreiben, damit Fehler früh auffallen).
fn decoy_zip(d: &DecoyReq) -> CmdResult<Option<Vec<u8>>> {
    let mut extra = Vec::new();
    for p in &d.zip_files {
        let data = std::fs::read(p).map_err(|e| format!("{p} kann nicht gelesen werden: {e}"))?;
        extra.push((file_name_of(p), data));
    }
    rv_riddle::decoy::pack(&d.doc_name, &d.doc_text, extra, &d.zip_password)
}

/// Anzahl der Blöcke für `fill_bytes` und wie viele davon der Scheintresor gleich braucht.
fn pool_size(req: &CreateReq, zip: Option<&Vec<u8>>, areas: usize) -> CmdResult<(u32, u32)> {
    if req.fill_bytes == 0 {
        return Ok((0, 0));
    }
    let total = (req.fill_bytes / pool::SLOT_FILE_LEN as u64).min(1 << 17) as u32;
    let mut need = zip.map_or(0, |z| pool::blocks_for(z.len() as u64));
    for p in req.decoy.iter().flat_map(|d| &d.files) {
        let len = std::fs::metadata(p)
            .map_err(|e| format!("{p} kann nicht gelesen werden: {e}"))?
            .len();
        need += pool::blocks_for(len);
    }
    if (total as u64) < need as u64 + areas as u64 {
        return Err(format!(
            "Die gewählte Größe zum Auffüllen ist zu klein: mindestens {} MB.",
            (need as u64 + areas as u64) * 4 + 4
        ));
    }
    Ok((total, need))
}

/// Entfernt nach einem Abbruch die angelegten Tresor-Dateien (nur die selbst geschriebenen).
fn remove_vaults(target: &Path, key: &SecretKey, total: u32) {
    let data = level_dir(target, 0).join(rv_core::vault::DATA_DIR);
    for n in 0..total {
        let _ = std::fs::remove_file(data.join(pool::slot_name(key, n)));
    }
    let _ = std::fs::remove_dir(&data);
    for k in 0..rv_riddle::hidden::SLOTS {
        let dir = level_dir(target, k);
        let _ = std::fs::remove_file(dir.join(rv_core::header::HEADER_FILE));
        let _ = std::fs::remove_file(dir.join(rv_core::vault::INDEX_FILE));
        let _ = std::fs::remove_dir(&dir);
    }
}

fn fill_decoy(v: &mut Vault, d: &DecoyReq, zip: Option<Vec<u8>>) -> CmdResult<()> {
    let mut used = Vec::new();
    if let Some(z) = zip {
        let name =
            rv_riddle::decoy::unique_name(&rv_riddle::decoy::zip_file_name(&d.zip_name), &mut used);
        v.write_bytes(&format!("/{name}"), &z).map_err(err)?;
    }
    for p in &d.files {
        let name = rv_riddle::decoy::unique_name(&file_name_of(p), &mut used);
        v.add_file(Path::new(p), &format!("/{name}"), &mut |_| {})
            .map_err(err)?;
    }
    Ok(())
}

#[derive(Serialize, Clone)]
struct Progress {
    step: String,
    pct: f64,
}

fn emit<R: Runtime>(app: &AppHandle<R>, step: &str, pct: f64) {
    let _ = app.emit(
        "create-progress",
        Progress {
            step: step.into(),
            pct,
        },
    );
}

#[derive(Serialize)]
pub struct TargetInfo {
    free_bytes: Option<u64>,
    has_vault: bool,
    entries: usize,
    /// Anzahl aller Dateien (rekursiv), für die Lösch-Bestätigung
    files: usize,
    /// Anzeigename (Ordnername bzw. Laufwerk)
    name: String,
    /// Einträge im Ordner (Vorschau für die Lösch-Bestätigung)
    preview: Vec<String>,
}

/// Von Windows verwaltete Ordner im Laufwerksstamm: werden nie gelöscht.
const SYSTEM_ENTRIES: [&str; 2] = ["System Volume Information", "$RECYCLE.BIN"];

fn count_files(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| !SYSTEM_ENTRIES.contains(&e.file_name().to_string_lossy().as_ref()))
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => count_files(&e.path()),
            _ => 1,
        })
        .sum()
}

fn preview_entries(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .filter(|e| !SYSTEM_ENTRIES.contains(&e.file_name().to_string_lossy().as_ref()))
                .map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    if e.path().is_dir() {
                        n + "/"
                    } else {
                        n
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

/// Löscht alles in einem Ordner (Schreibschutz-Attribute werden vorher entfernt).
fn remove_all_in(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        if SYSTEM_ENTRIES.contains(&e.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            remove_all_in(&path)?;
            std::fs::remove_dir(&path)?;
        } else {
            #[allow(clippy::permissions_set_readonly_false)]
            if meta.permissions().readonly() {
                let mut perm = meta.permissions();
                perm.set_readonly(false);
                let _ = std::fs::set_permissions(&path, perm);
            }
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Ordner, die nie geleert werden: Benutzerordner (und alles darüber) und Systemlaufwerke.
fn protected_dir(p: &Path) -> bool {
    let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .and_then(|h| h.canonicalize().ok());
    if home.is_some_and(|h| h.starts_with(&p)) {
        return true;
    }
    p.parent().is_none()
        && (p.join("Windows").is_dir()
            || p.join("Program Files").is_dir()
            || p.join("usr").is_dir()
            || p.join("etc").is_dir())
}

/// Leert einen Stick (alle Dateien und Ordner). Kein sicheres Löschen: Die Daten
/// bleiben auf dem Datenträger, bis sie überschrieben werden. `files` muss zur aktuellen
/// Dateizahl passen (Schutz gegen versehentlich falsches Ziel).
#[tauri::command]
pub fn clear_target(path: String, files: usize) -> CmdResult<usize> {
    let p = PathBuf::from(&path);
    if !p.is_dir() {
        return Err("Ordner nicht gefunden".into());
    }
    if protected_dir(&p) {
        return Err(
            "Dieser Ordner sieht nicht nach einem USB-Stick aus (Benutzer- oder Systemordner). Leeren abgelehnt."
                .into(),
        );
    }
    let now = count_files(&p);
    if now != files {
        return Err("Der Inhalt hat sich geändert. Bitte den Stick neu wählen.".into());
    }
    remove_all_in(&p).map_err(|e| format!("Leeren fehlgeschlagen: {e}"))?;
    Ok(now)
}

#[tauri::command]
pub fn inspect_target(path: String) -> CmdResult<TargetInfo> {
    let p = PathBuf::from(&path);
    if !p.is_dir() {
        return Err("Ordner nicht gefunden".into());
    }
    let entries = std::fs::read_dir(&p).map_err(err)?.count();
    Ok(TargetInfo {
        free_bytes: None,
        has_vault: is_stick_root(&p),
        entries,
        files: count_files(&p),
        name: display_name(&p),
        preview: preview_entries(&p),
    })
}

fn copy_with_progress<R: Runtime>(
    src: &Path,
    dest: &Path,
    app: &AppHandle<R>,
    step: &str,
    from: f64,
    to: f64,
) -> CmdResult<()> {
    use std::io::{Read, Write};
    let total = std::fs::metadata(src).map_err(err)?.len().max(1);
    let mut r = std::fs::File::open(src).map_err(err)?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(dest).map_err(err)?);
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = r.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n]).map_err(err)?;
        done += n as u64;
        emit(app, step, from + (to - from) * done as f64 / total as f64);
    }
    w.flush().map_err(err)?;
    Ok(())
}

/// Verschlüsselt eine Datei blockweise mit dem Tor-Schlüssel (für das Intro-Video).
fn seal_with_progress<R: Runtime>(
    src: &Path,
    dest: &Path,
    gate_key: &SecretKey,
    app: &AppHandle<R>,
    step: &str,
    from: f64,
    to: f64,
) -> CmdResult<()> {
    use rv_core::vault::CHUNK_SIZE;
    use std::io::{Read, Write};
    let total = std::fs::metadata(src).map_err(err)?.len();
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let mut sealer = gate::asset_sealer(gate_key, &name);
    let mut r = std::fs::File::open(src).map_err(err)?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(dest).map_err(err)?);
    w.write_all(&sealer.header_bytes()).map_err(err)?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut done = 0u64;
    loop {
        // Block ganz füllen (read liefert evtl. weniger)
        let mut n = 0;
        while n < CHUNK_SIZE {
            let k = r.read(&mut buf[n..]).map_err(err)?;
            if k == 0 {
                break;
            }
            n += k;
        }
        done += n as u64;
        let last = done >= total || n < CHUNK_SIZE;
        w.write_all(&sealer.seal_chunk(&buf[..n], last).map_err(err)?)
            .map_err(err)?;
        emit(
            app,
            step,
            from + (to - from) * done as f64 / total.max(1) as f64,
        );
        if last {
            break;
        }
    }
    w.flush().map_err(err)?;
    Ok(())
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Kopiert die Startprogramme (Windows/Linux) auf den Stick, soweit vorhanden.
fn copy_launchers<R: Runtime>(target: &Path, app: &AppHandle<R>) -> CmdResult<Vec<String>> {
    let mut copied = Vec::new();
    let me = std::env::var("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|_| std::env::current_exe())
        .map_err(err)?;
    let mut candidates = vec![me];
    // Liegt die jeweils andere Plattform-Version daneben (Release-Paket), nehmen wir sie mit.
    if let Some(dir) = exe_dir() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                // Das Installationsprogramm (…-setup.exe) ist kein Startprogramm.
                if name.starts_with("riddle-vault")
                    && !name.contains("setup")
                    && (name.ends_with(".exe")
                        || name.ends_with(".appimage")
                        || name.ends_with(".html"))
                {
                    candidates.push(e.path());
                }
            }
        }
    }
    for src in candidates {
        let target_name = match ext_of(&src).as_str() {
            "exe" => "Start.exe",
            "appimage" => "Start-Linux.AppImage",
            "html" => "Start.html",
            _ if cfg!(target_os = "linux") => "Start-Linux",
            _ => continue,
        };
        if copied.iter().any(|c| c == target_name) {
            continue;
        }
        let dest = target.join(target_name);
        copy_with_progress(&src, &dest, app, "Startprogramm kopieren", 0.9, 0.97)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
        copied.push(target_name.to_string());
    }
    Ok(copied)
}

#[derive(Serialize)]
pub struct CreateResult {
    pub recovery_code: String,
    pub launchers: Vec<String>,
}

/// Baut die Stationen. Bilder werden verschlüsselt gespeichert; Fragetexte und Hinweise
/// kommen ins verschlüsselte Manifest (in den Rätseldaten bleiben sie leer).
fn build_specs<R: Runtime>(
    stations: &[StationReq],
    riddle_dir: &Path,
    gate_key: &SecretKey,
    manifest: &mut Manifest,
    app: &AppHandle<R>,
) -> CmdResult<Vec<StationSpec>> {
    let total_images: usize = stations
        .iter()
        .map(|s| match s {
            StationReq::ImageSequence { images, .. } => images.len(),
            StationReq::ImagePoint { .. } | StationReq::ImageRadius { .. } => 1,
            StationReq::Places { image, .. } => image.is_some() as usize,
            StationReq::Match {
                left, right, map, ..
            } => {
                left.iter()
                    .chain(right)
                    .filter(|m| m.image.is_some())
                    .count()
                    + map.is_some() as usize
            }
            _ => 0,
        })
        .sum::<usize>()
        .max(1);
    let mut done = 0usize;
    let mut store = |src: &str| -> CmdResult<String> {
        let name = gate::random_asset_name();
        let jpeg = reencode_image_bytes(Path::new(src))?;
        let sealed = gate::seal_bytes(gate_key, &name, &jpeg).map_err(err)?;
        std::fs::write(riddle_dir.join(&name), sealed).map_err(err)?;
        done += 1;
        emit(
            app,
            "Rätselbilder speichern",
            0.05 + 0.15 * done as f64 / total_images as f64,
        );
        Ok(name)
    };
    let mut specs = Vec::new();
    for s in stations {
        let (question, hint) = match s {
            StationReq::Question { text, hint, .. }
            | StationReq::GeoPoint { text, hint, .. }
            | StationReq::ImageRadius { text, hint, .. }
            | StationReq::Places { text, hint, .. }
            | StationReq::Choice { text, hint, .. }
            | StationReq::Match { text, hint, .. }
            | StationReq::Melody { text, hint, .. }
            | StationReq::Rhythm { text, hint, .. } => (text.clone(), hint.clone()),
            StationReq::ImageSequence { text, hint, .. }
            | StationReq::ImagePoint { text, hint, .. } => (text.clone(), hint.clone()),
        };
        if let StationReq::Question { text, .. } = s {
            if text.trim().is_empty() {
                return Err("Eine Frage hat keinen Text.".into());
            }
        }
        manifest.questions.push(question);
        manifest.hints.push(hint);
        manifest.place_labels.push(match s {
            StationReq::Places { places, .. } => places.iter().map(|p| p.label.clone()).collect(),
            _ => vec![],
        });
        manifest.match_words.push(match s {
            StationReq::Match { left, right, .. } => {
                let words = |v: &[MatchItem]| -> CmdResult<Vec<String>> {
                    v.iter()
                        .map(|m| {
                            if m.image.is_none() && m.word.trim().is_empty() {
                                Err("Beim Zuordnen ist ein Feld leer.".to_string())
                            } else {
                                Ok(if m.image.is_some() {
                                    String::new()
                                } else {
                                    m.word.trim().to_string()
                                })
                            }
                        })
                        .collect()
                };
                rv_riddle::gate::MatchWords {
                    left: words(left)?,
                    right: words(right)?,
                }
            }
            _ => Default::default(),
        });
        manifest.maps.push(match s {
            StationReq::GeoPoint { view, .. } | StationReq::Places { view, .. } => {
                Some(view.unwrap_or_default())
            }
            _ => None,
        });
        manifest.choices.push(match s {
            StationReq::Choice { options, .. } => {
                if options.iter().any(|o| o.trim().is_empty()) {
                    return Err("Eine Auswahlfrage hat eine leere Antwort.".into());
                }
                options.clone()
            }
            _ => vec![],
        });
        specs.push(match s {
            StationReq::ImageSequence {
                images,
                pick,
                ordered,
                solution,
                ..
            } => {
                let names = images
                    .iter()
                    .map(|p| store(p))
                    .collect::<CmdResult<Vec<_>>>()?;
                StationSpec {
                    kind: StationKind::ImageSequence {
                        images: names,
                        pick: *pick,
                        ordered: *ordered,
                    },
                    hint: String::new(),
                    solution: Solution::ImageSequence(solution.clone()),
                }
            }
            StationReq::ImagePoint {
                image,
                cols,
                rows,
                x,
                y,
                ..
            } => StationSpec {
                kind: StationKind::ImagePoint {
                    image: store(image)?,
                    cols: *cols,
                    rows: *rows,
                },
                hint: String::new(),
                solution: Solution::ImagePoint { x: *x, y: *y },
            },
            StationReq::ImageRadius {
                image,
                x,
                y,
                radius,
                aspect,
                ..
            } => StationSpec {
                kind: StationKind::ImageRadius {
                    image: store(image)?,
                    cell: *radius,
                    aspect: *aspect,
                },
                hint: String::new(),
                solution: Solution::ImagePoint { x: *x, y: *y },
            },
            StationReq::Places {
                image,
                aspect,
                need,
                places,
                ..
            } => {
                let image = match image {
                    Some(src) => Some(store(src)?),
                    None => None,
                };
                StationSpec {
                    kind: places_kind(&image, *aspect, *need, places),
                    hint: String::new(),
                    solution: Solution::Places(places.iter().map(|p| (p.a, p.b)).collect()),
                }
            }
            StationReq::Choice { solution, .. } => StationSpec {
                kind: s.kind_for_estimate(),
                hint: String::new(),
                solution: Solution::Choice(solution.clone()),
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
                let mut names = |v: &[MatchItem]| -> CmdResult<Vec<String>> {
                    v.iter()
                        .map(|m| match &m.image {
                            Some(p) => store(p),
                            None => Ok(String::new()),
                        })
                        .collect()
                };
                let l = names(left)?;
                let r = if map.is_some() { vec![] } else { names(right)? };
                let map = match map {
                    Some(p) => Some(store(p)?),
                    None => None,
                };
                StationSpec {
                    kind: match_kind(l, r, map, *aspect, *need, points),
                    hint: String::new(),
                    solution: s.solution(),
                }
            }
            StationReq::Melody { .. } | StationReq::Rhythm { .. } => StationSpec {
                kind: s.kind_for_estimate(),
                hint: String::new(),
                solution: s.solution(),
            },
            StationReq::GeoPoint {
                lat, lon, radius, ..
            } => StationSpec {
                kind: StationKind::GeoPoint {
                    cell: geo_cell_for(*radius, *lat),
                },
                hint: String::new(),
                solution: Solution::GeoPoint {
                    lat: *lat,
                    lon: *lon,
                },
            },
            StationReq::Question {
                mode,
                words,
                keys,
                case,
                ..
            } => StationSpec {
                kind: StationKind::Question {
                    text: String::new(),
                    mode: *mode,
                    words: *words,
                    sizes: vec![],
                    case: *case,
                },
                hint: String::new(),
                solution: Solution::Question(keys.clone()),
            },
        });
    }
    Ok(specs)
}

/// Schreibt den kompletten Stick. Läuft in einem eigenen Thread (async command).
#[tauri::command]
pub async fn create_stick(app: AppHandle, req: CreateReq) -> CmdResult<CreateResult> {
    tauri::async_runtime::spawn_blocking(move || create_stick_blocking(&app, req))
        .await
        .map_err(err)?
}

pub fn create_stick_blocking<R: Runtime>(
    app: &AppHandle<R>,
    req: CreateReq,
) -> CmdResult<CreateResult> {
    let target = PathBuf::from(&req.target);
    if !target.is_dir() {
        return Err("Ziel-Ordner nicht gefunden".into());
    }
    if is_stick_root(&target) || target.join(VAULT_DIR).exists() || target.join("vault").exists() {
        return Err("Auf diesem Stick liegt bereits ein Tresor. Bitte einen leeren Stick oder Ordner wählen.".into());
    }
    if req.stations.is_empty() {
        return Err("Mindestens eine Station ist nötig.".into());
    }
    emit(app, "Ordner anlegen", 0.02);
    CANCEL.store(false, Ordering::SeqCst);
    // Inhalt des Scheintresors und Größe zuerst prüfen, bevor etwas geschrieben wird.
    let zip = match &req.decoy {
        Some(d) => decoy_zip(d)?,
        None => None,
    };
    let stage_field =
        rv_riddle::decoy::stage_field(req.decoy.as_ref().and_then(|d| d.stage.as_ref()))?;
    let no_stage = rv_riddle::decoy::stage_field(None)?;
    let areas = req.levels.len().max(1) + usize::from(req.decoy.is_some());
    let (pool_total, decoy_need) = pool_size(&req, zip.as_ref(), areas)?;
    let riddle_dir = target.join(RIDDLE_DIR);
    let intro_dir = target.join(INTRO_DIR);
    std::fs::create_dir_all(&riddle_dir).map_err(err)?;
    std::fs::create_dir_all(&intro_dir).map_err(err)?;

    // Start-Passwort: daraus der Schlüssel für Bilder, Video, Texte (und ein Teil des Rätsel-Slots).
    emit(app, "Passwort verarbeiten", 0.03);
    let (gate_public, gate_key) = gate::new_gate(&req.password).map_err(err)?;
    let mut manifest = Manifest {
        text: req.intro_text.clone(),
        shuffle_images: req.shuffle_images,
        pool: pool_total,
        ..Manifest::default()
    };
    let specs = build_specs(&req.stations, &riddle_dir, &gate_key, &mut manifest, app)?;

    // Intro: öffentlich nur der Titel, alles andere verschlüsselt.
    let intro = IntroConfig {
        title: req.title.clone(),
        text: String::new(),
        video: None,
        sealed: true,
    };
    let videos: Vec<&String> = req
        .video
        .iter()
        .chain(req.videos.iter())
        .filter(|v| !v.is_empty())
        .collect();
    let nv = videos.len().max(1) as f64;
    for (i, v) in videos.iter().enumerate() {
        let src = PathBuf::from(v);
        let name = gate::random_asset_name();
        seal_with_progress(
            &src,
            &intro_dir.join(&name),
            &gate_key,
            app,
            &format!("Intro-Video {} von {} verschlüsseln", i + 1, videos.len()),
            0.2 + 0.4 * i as f64 / nv,
            0.2 + 0.4 * (i + 1) as f64 / nv,
        )?;
        manifest.videos.push(VideoRef {
            file: name,
            ext: ext_of(&src),
        });
    }
    // Zu zweit: bei zwei Sticks fließt eine Zufallsdatei vom zweiten Stick in das Rätsel ein.
    let mut second: Option<(PathBuf, [u8; 32])> = None;
    let mut riddle_gate = SecretKey(*gate_key.as_bytes());
    if let Some(t) = &req.two {
        let mut two = TwoPerson {
            owner: t.owner.clone(),
            sticks: t.sticks,
            check: String::new(),
        };
        let ends = if req.levels.is_empty() {
            vec![specs.len()]
        } else {
            req.levels.clone()
        };
        two.validate(&ends, &req.optional)?;
        if t.sticks {
            let dir = PathBuf::from(
                t.key_target
                    .as_deref()
                    .filter(|d| !d.is_empty())
                    .ok_or("Bitte den zweiten Stick auswählen.")?,
            );
            if !dir.is_dir() || dir.starts_with(&target) || target.starts_with(&dir) {
                return Err("Der zweite Stick muss ein anderer Ordner oder Stick sein.".into());
            }
            let secret: [u8; 32] = rv_core::crypto::random_array();
            two.check = gate::second_check(&secret);
            riddle_gate = two.riddle_gate(&gate_key, Some(&secret))?;
            second = Some((dir.join(gate::SECOND_FILE), secret));
        }
        manifest.two = Some(two);
    }
    std::fs::write(
        intro_dir.join(gate::MANIFEST_FILE),
        gate::seal_manifest(&gate_key, &manifest).map_err(err)?,
    )
    .map_err(err)?;
    std::fs::write(
        intro_dir.join(INTRO_FILE),
        serde_json::to_vec_pretty(&intro).map_err(err)?,
    )
    .map_err(err)?;

    // Tresor
    emit(app, "Schlüssel berechnen (dauert ein paar Sekunden)", 0.65);
    let ends = if req.levels.is_empty() {
        vec![specs.len()]
    } else {
        req.levels.clone()
    };
    let code = RecoveryCode::generate();
    if let Some(a) = req.attempts {
        if a.max == 0 || a.max > 999 {
            return Err("Versuchsanzahl muss zwischen 1 und 999 liegen.".into());
        }
    }
    let opts = BuildOptions {
        attempts: req.attempts,
        ..BuildOptions::default()
    };
    let slots = rv_riddle::hidden::build_hidden_optional(
        &specs,
        &ends,
        &req.optional,
        req.optional_miss,
        req.decoy.is_some(),
        code.secret(),
        opts,
        Some((&gate_public, &riddle_gate)),
    )
    .map_err(err)?;
    emit(app, "Tresor anlegen", 0.85);
    let data = level_dir(&target, 0).join(rv_core::vault::DATA_DIR);
    let mut vaults = Vec::new();
    for (k, slot) in slots.into_iter().enumerate() {
        let dir = level_dir(&target, k);
        let rank = slot.rank;
        // Jeder Tresor bekommt das gleich lange Feld, nur beim Scheintresor steht etwas darin.
        let extra = if rank == Some(0) {
            &stage_field
        } else {
            &no_stage
        };
        let v = Vault::create_shared(
            &dir,
            &data,
            slot.header,
            slot.master,
            rank,
            Some(extra.clone()),
        )
        .map_err(err)?;
        vaults.push((dir, rank, v));
    }
    if pool_total > 0 {
        let key = pool::key_from_gate(&gate_key);
        for n in 0..pool_total {
            if cancelled() {
                remove_vaults(&target, &key, pool_total);
                return Err("Abgebrochen.".into());
            }
            let path = data.join(pool::slot_name(&key, n));
            if let Err(e) = write_slot(&path, &pool::filler(&key, n)) {
                remove_vaults(&target, &key, pool_total);
                return Err(format!("Auffüllen fehlgeschlagen (Stick voll?): {e}"));
            }
            emit(
                app,
                &format!("Stick auffüllen ({} von {pool_total} Blöcken)", n + 1),
                0.85 + 0.05 * (n + 1) as f64 / pool_total as f64,
            );
        }
        // Der Notfall-Code funktioniert auch ohne Start-Passwort.
        std::fs::write(
            intro_dir.join(pool::RESCUE_FILE),
            pool::seal_rescue(code.secret(), &key, pool_total),
        )
        .map_err(err)?;
        // Jeder echte Bereich bekommt ein festes Kontingent; der Scheintresor zuerst seinen Inhalt.
        let ranked: Vec<usize> = (0..vaults.len())
            .filter(|&i| vaults[i].1.is_some())
            .collect();
        let need: Vec<u32> = ranked
            .iter()
            .map(|&i| {
                if vaults[i].1 == Some(0) {
                    decoy_need
                } else {
                    0
                }
            })
            .collect();
        let quotas = pool::distribute(pool_total, &need).map_err(err)?;
        for (i, (_, _, v)) in vaults.iter_mut().enumerate() {
            let own = ranked
                .iter()
                .position(|&r| r == i)
                .map_or(&[][..], |p| &quotas[p]);
            v.make_pooled(key.clone(), pool_total, own).map_err(err)?;
        }
    }
    let mut zip = zip;
    for (dir, rank, mut v) in vaults {
        if let (Some(0), Some(d)) = (rank, &req.decoy) {
            fill_decoy(&mut v, d, zip.take())?;
        }
        hide(&dir);
    }
    hide(&riddle_dir);
    let launchers = copy_launchers(&target, app)?;
    if let Some((path, secret)) = second {
        std::fs::write(path, secret).map_err(|e| format!("Zweiter Stick: {e}"))?;
    }
    std::fs::write(
        target.join("LIESMICH.txt"),
        readme_text(&intro.title, &launchers),
    )
    .map_err(err)?;
    emit(app, "Fertig", 1.0);
    Ok(CreateResult {
        recovery_code: code.to_display(),
        launchers,
    })
}

/// Nennt nur die Startprogramme, die wirklich auf dem Stick liegen.
fn readme_text(title: &str, launchers: &[String]) -> String {
    let start: String = launchers
        .iter()
        .filter_map(|l| match l.as_str() {
            "Start.exe" => Some("Windows: Start.exe doppelt anklicken.\r\n"),
            "Start.html" => {
                Some("Ohne Installation: Start.html im Browser (Edge/Chrome) öffnen.\r\n")
            }
            "Start-Linux.AppImage" => {
                Some("Linux:   Start-Linux.AppImage ausführen (ggf. vorher ausführbar machen).\r\n")
            }
            "Start-Linux" => {
                Some("Linux:   Start-Linux ausführen (ggf. vorher ausführbar machen).\r\n")
            }
            _ => None,
        })
        .collect();
    format!(
        "{title}\r\n\r\nDieser Stick ist mit riddle-vault verschlüsselt.\r\n\r\n{start}\r\n\
         Ordner cache/ und assets/ (evtl. versteckt) bitte nicht verändern.\r\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rv_core::Header;
    use rv_core::SlotKind;
    use rv_riddle::hidden::{unlock_hidden, HiddenResult, Opened};
    use rv_riddle::{public_of, Input};

    fn open_all(headers: &[Header], inputs: &[Input], gate: &SecretKey) -> Option<Vec<Opened>> {
        match unlock_hidden(
            headers,
            inputs,
            thesaurus(),
            Some(gate),
            false,
            &mut |_, _| {},
            &mut || true,
        )
        .unwrap()
        {
            HiddenResult::Opened { areas, real: true } => Some(areas),
            _ => None,
        }
    }

    fn make_image(path: &Path, shade: u8) {
        let img = image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([shade, (x * 4) as u8, (y * 5) as u8])
        });
        img.save(path).unwrap();
    }

    /// Aufgefüllt: gleich große Blöcke, Scheintresor und Ebene haben getrennte Kontingente,
    /// Auffrischen ändert alle Blöcke, ohne Inhalt zu verlieren.
    #[test]
    fn filled_stick() {
        let app = tauri::test::mock_app();
        let tmp = tempfile::tempdir().unwrap();
        let stick = tmp.path().join("stick");
        std::fs::create_dir_all(&stick).unwrap();
        let req = CreateReq {
            target: stick.display().to_string(),
            title: String::new(),
            intro_text: String::new(),
            video: None,
            videos: vec![],
            shuffle_images: false,
            fill_bytes: 6 * pool::SLOT_FILE_LEN as u64,
            optional: vec![],
            optional_miss: 0,
            two: None,
            password: "pw".into(),
            stations: vec![StationReq::Choice {
                text: "Welche?".into(),
                options: vec!["a".into(), "b".into(), "c".into(), "d".into()],
                solution: vec![1],
                hidden: false,
                hint: String::new(),
            }],
            attempts: None,
            levels: vec![],
            decoy: Some(DecoyReq {
                zip_password: "zippw".into(),
                doc_text: "x".into(),
                ..DecoyReq::default()
            }),
        };
        let code = create_stick_blocking(app.handle(), req)
            .unwrap()
            .recovery_code;

        let data = level_dir(&stick, 0).join(rv_core::vault::DATA_DIR);
        let blocks = || -> Vec<(String, Vec<u8>)> {
            let mut v: Vec<_> = std::fs::read_dir(&data)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    (
                        e.file_name().to_string_lossy().to_string(),
                        std::fs::read(e.path()).unwrap(),
                    )
                })
                .collect();
            v.sort();
            v
        };
        let before = blocks();
        assert_eq!(before.len(), 6);
        assert!(before.iter().all(|b| b.1.len() == pool::SLOT_FILE_LEN));

        let m = std::fs::read(stick.join(INTRO_DIR).join(gate::MANIFEST_FILE)).unwrap();
        let headers: Vec<Header> = (0..rv_riddle::hidden::SLOTS)
            .map(|k| Header::load(&level_dir(&stick, k)).unwrap())
            .collect();
        let gp = public_of(&headers[0]).unwrap().gate.unwrap();
        let gk = gate::gate_key(&gp, "pw").unwrap();
        assert_eq!(gate::open_manifest(&gk, &m).unwrap().pool, 6);
        let key = pool::key_from_gate(&gk);
        let mut areas = open_all(&headers, &[Input::Choice(vec![1])], &gk).unwrap();
        areas.extend(rv_riddle::hidden::open_decoy(&headers, Some(&gk)).unwrap());
        let mut level: Vec<Vault> = Vec::new();
        for o in areas {
            level.push(
                Vault::open_pooled(
                    &level_dir(&stick, o.slot),
                    &data,
                    headers[o.slot].clone(),
                    o.master,
                    Some(key.clone()),
                )
                .unwrap(),
            );
        }
        level.sort_by_key(|v| v.rank());
        let [decoy, real] = &mut level[..] else {
            panic!("Scheintresor und Ebene erwartet");
        };
        // 1 Block ZIP, der Rest (5) wird geteilt.
        let d = decoy.free_slots().len();
        let r = real.free_slots().len();
        assert_eq!(d + r, 5);
        assert!(r >= 2 && d >= 2);
        let big = vec![7u8; (r - 1) * pool::BLOCK + 5];
        real.write_bytes("/gross.bin", &big).unwrap();
        assert!(matches!(
            real.write_bytes("/zuviel.bin", b"x"),
            Err(rv_core::Error::NoSpace)
        ));
        // Der Scheintresor kann sein Kontingent füllen, ohne die Ebene zu treffen.
        decoy
            .write_bytes("/voll.bin", &vec![1u8; d * pool::BLOCK])
            .unwrap();
        assert_eq!(real.read_bytes("/gross.bin").unwrap(), big);
        assert_eq!(blocks().len(), 6);

        // Notfall-Code ohne Start-Passwort findet den Pool-Schlüssel.
        let rescue = std::fs::read(stick.join(INTRO_DIR).join(pool::RESCUE_FILE)).unwrap();
        let code = rv_core::RecoveryCode::parse(&code).unwrap();
        let (k2, total) = pool::open_rescue(code.secret(), &rescue).unwrap();
        assert_eq!((k2.as_bytes(), total), (key.as_bytes(), 6));

        let before = blocks();
        for (name, data_) in &before {
            let n = (0..6).find(|&n| &pool::slot_name(&key, n) == name).unwrap();
            std::fs::write(data.join(name), pool::rewrap(&key, n, data_).unwrap()).unwrap();
        }
        assert!(blocks().iter().zip(&before).all(|(a, b)| a.1 != b.1));
        assert_eq!(real.read_bytes("/gross.bin").unwrap(), big);
        real.remove("/gross.bin").unwrap();
        assert_eq!(real.free_bytes().unwrap(), (r * pool::BLOCK) as u64);
        assert_eq!(blocks().len(), 6);
    }

    /// Zuordnen (Bild/Wort mit Ablenkern, Wort zu Ort), Melodie und Rhythmus
    #[test]
    fn match_melody_rhythm_stick() {
        let app = tauri::test::mock_app();
        let tmp = tempfile::tempdir().unwrap();
        let stick = tmp.path().join("stick");
        std::fs::create_dir_all(&stick).unwrap();
        let mut imgs = Vec::new();
        for i in 0..4 {
            let p = tmp.path().join(format!("b{i}.png"));
            make_image(&p, i * 50);
            imgs.push(p.display().to_string());
        }
        let img = |i: usize| MatchItem {
            image: Some(imgs[i].clone()),
            word: String::new(),
        };
        let word = |w: &str| MatchItem {
            image: None,
            word: w.into(),
        };
        let req = CreateReq {
            target: stick.display().to_string(),
            title: String::new(),
            intro_text: String::new(),
            video: None,
            videos: vec![],
            shuffle_images: false,
            fill_bytes: 0,
            optional: vec![],
            optional_miss: 0,
            two: None,
            password: "pw".into(),
            stations: vec![
                StationReq::Match {
                    text: "Wer gehört wohin?".into(),
                    left: vec![img(0), img(1), word("Oma")],
                    right: vec![word("Garten"), img(2), word("Küche"), word("Keller")],
                    map: None,
                    aspect: 1.0,
                    need: 2,
                    solution: vec![2, 0, 1],
                    points: vec![],
                    hint: String::new(),
                },
                StationReq::Match {
                    text: String::new(),
                    left: vec![word("Schule"), word("Kirche")],
                    right: vec![],
                    map: Some(imgs[3].clone()),
                    aspect: 0.75,
                    need: 2,
                    solution: vec![],
                    points: vec![
                        PlaceReq {
                            a: 0.3,
                            b: 0.3,
                            radius: 0.03,
                            label: String::new(),
                        },
                        PlaceReq {
                            a: 0.7,
                            b: 0.6,
                            radius: 0.03,
                            label: String::new(),
                        },
                    ],
                    hint: String::new(),
                },
                StationReq::Melody {
                    text: String::new(),
                    intervals: vec![2.0, 2.0, 1.0, 2.0, 0.0, 2.0, 0.0, 0.0, -2.0],
                    hint: String::new(),
                },
                StationReq::Rhythm {
                    text: String::new(),
                    iois: vec![200.0, 200.0, 400.0, 200.0, 200.0, 400.0, 600.0],
                    hint: String::new(),
                },
            ],
            attempts: None,
            levels: vec![],
            decoy: None,
        };
        assert!(check_stations(req.stations.clone())
            .iter()
            .all(|e| e.is_none()));
        create_stick_blocking(app.handle(), req).unwrap();
        // 3 Bilder links/rechts + Kartenbild
        assert_eq!(std::fs::read_dir(stick.join("assets")).unwrap().count(), 4);
        let h = Header::load(&level_dir(&stick, 0)).unwrap();
        let gp = public_of(&h).unwrap().gate.unwrap();
        let gk = gate::gate_key(&gp, "pw").unwrap();
        let m = gate::open_manifest(&gk, &std::fs::read(stick.join("intro/intro.bin")).unwrap())
            .unwrap();
        assert_eq!(m.match_words[0].left, vec!["", "", "Oma"]);
        assert_eq!(
            m.match_words[0].right,
            vec!["Garten", "", "Küche", "Keller"]
        );
        let header_txt = std::fs::read_to_string(level_dir(&stick, 0).join("header.json")).unwrap();
        assert!(!header_txt.contains("Oma") && !header_txt.contains("Küche"));
        let inputs = vec![
            Input::Match {
                pairs: vec![Some(2), Some(3), Some(1)],
                points: vec![],
            },
            Input::Match {
                pairs: vec![],
                points: vec![Some((0.31, 0.3)), Some((0.7, 0.61))],
            },
            Input::Melody(vec![1.6, 2.3, 1.2, 1.8, 0.3, 1.9, -0.2, 0.4, -1.7]),
            Input::Rhythm(vec![310.0, 290.0, 600.0, 300.0, 305.0, 590.0, 880.0]),
        ];
        let headers: Vec<Header> = (0..rv_riddle::hidden::SLOTS)
            .map(|k| Header::load(&level_dir(&stick, k)).unwrap())
            .collect();
        assert!(open_all(&headers, &inputs, &gk).is_some());
    }

    /// Ganzer Ablauf wie in der App: Stick schreiben, dann mit Rätsel und Notfall-Code öffnen.
    #[test]
    fn create_stick_end_to_end() {
        let app = tauri::test::mock_app();
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let stick = tmp.path().join("stick");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&stick).unwrap();
        let mut imgs = Vec::new();
        for i in 0..10 {
            let p = src.join(format!("bild{i}.png"));
            make_image(&p, i * 20);
            imgs.push(p.display().to_string());
        }
        std::fs::write(src.join("intro.mp4"), b"kein echtes video").unwrap();
        std::fs::write(src.join("teil2.webm"), b"zweites video").unwrap();
        let key = question_keys("Ostsee", AnswerMode::Exact, thesaurus())[0].clone();
        let req = CreateReq {
            target: stick.display().to_string(),
            title: "Test".into(),
            intro_text: "Hallo".into(),
            video: Some(src.join("intro.mp4").display().to_string()),
            videos: vec![src.join("teil2.webm").display().to_string()],
            shuffle_images: true,
            fill_bytes: 0,
            optional: vec![],
            optional_miss: 0,
            two: None,
            password: "Leuchtturm".into(),
            stations: vec![
                StationReq::ImageSequence {
                    text: String::new(),
                    images: imgs.clone(),
                    pick: 3,
                    ordered: true,
                    solution: vec![4, 1, 7],
                    hint: String::new(),
                },
                StationReq::Question {
                    text: "Wo?".into(),
                    mode: AnswerMode::Exact,
                    words: 1,
                    keys: vec![key],
                    hint: String::new(),
                    case: false,
                },
                StationReq::ImagePoint {
                    text: String::new(),
                    image: imgs[0].clone(),
                    cols: 12,
                    rows: 8,
                    x: 0.4,
                    y: 0.6,
                    hint: String::new(),
                },
                StationReq::GeoPoint {
                    lat: 54.0865,
                    lon: 12.1405,
                    radius: 200.0,
                    text: "Wo haben wir uns getroffen?".into(),
                    hint: String::new(),
                    view: None,
                },
                StationReq::Choice {
                    text: "Welche Farbe hatte das Boot?".into(),
                    options: vec!["Rot".into(), "Blau".into(), "Grün".into(), "Gelb".into()],
                    solution: vec![2],
                    hidden: true,
                    hint: String::new(),
                },
                StationReq::Places {
                    text: "Unsere Lieblingsorte".into(),
                    image: Some(imgs[1].clone()),
                    aspect: 0.75,
                    need: 2,
                    places: vec![
                        PlaceReq {
                            a: 0.2,
                            b: 0.3,
                            radius: 0.02,
                            label: "Eisdiele".into(),
                        },
                        PlaceReq {
                            a: 0.6,
                            b: 0.5,
                            radius: 0.03,
                            label: "Kino".into(),
                        },
                        PlaceReq {
                            a: 0.8,
                            b: 0.9,
                            radius: 0.02,
                            label: String::new(),
                        },
                    ],
                    view: None,
                    hint: String::new(),
                },
            ],
            attempts: None,
            levels: vec![2, 6],
            decoy: None,
        };
        let res = create_stick_blocking(app.handle(), req).unwrap();
        assert!(!res.launchers.is_empty());
        let intro_dir = stick.join("intro");
        assert!(intro_dir.join("intro.json").is_file());
        assert!(intro_dir.join("intro.bin").is_file());
        // intro.json, intro.bin (Manifest), zwei verschlüsselte Videos
        assert_eq!(std::fs::read_dir(&intro_dir).unwrap().count(), 4);
        assert_eq!(std::fs::read_dir(stick.join("assets")).unwrap().count(), 12);
        assert!(is_stick_root(&stick));
        // Öffentlich ist nur der Titel; Text, Video und Fragen sind nirgends im Klartext.
        let public_intro = std::fs::read_to_string(intro_dir.join("intro.json")).unwrap();
        assert!(!public_intro.contains("Hallo"));
        let header_txt = std::fs::read_to_string(level_dir(&stick, 0).join("header.json")).unwrap();
        assert!(!header_txt.contains("Wo?"));
        for e in std::fs::read_dir(&intro_dir).unwrap() {
            let b = std::fs::read(e.unwrap().path()).unwrap();
            assert!(!b.windows(17).any(|w| w == b"kein echtes video"));
        }

        // Bilder: verschlüsselt (kein JPEG), mit dem Passwort wieder JPEG ohne Metadaten
        let h0 = Header::load(&level_dir(&stick, 0)).unwrap();
        let gp = public_of(&h0).unwrap().gate.unwrap();
        let gk = gate::gate_key(&gp, "Leuchtturm").unwrap();
        let manifest = std::fs::read(intro_dir.join("intro.bin")).unwrap();
        let m = gate::open_manifest(&gk, &manifest).unwrap();
        assert_eq!(m.text, "Hallo");
        let vids = m.all_videos();
        assert_eq!(vids.len(), 2);
        assert_eq!(
            (vids[0].ext.as_str(), vids[1].ext.as_str()),
            ("mp4", "webm")
        );
        assert_eq!(m.questions[1], "Wo?");
        assert_eq!(
            m.maps,
            vec![
                None,
                None,
                None,
                Some(MapView::default()),
                None,
                Some(MapView::default())
            ]
        );
        assert_eq!(m.choices[4][2], "Grün");
        assert_eq!(m.place_labels[5], vec!["Eisdiele", "Kino", ""]);
        assert!(!header_txt.contains("Eisdiele") && !header_txt.contains("Lieblingsorte"));
        assert!(!header_txt.contains("Grün") && !header_txt.contains("Boot"));
        assert!(!header_txt.contains("54.08") && !header_txt.contains("getroffen"));
        assert!(gate::open_manifest(&gate::gate_key(&gp, "falsch").unwrap(), &manifest).is_err());
        for e in std::fs::read_dir(stick.join("assets")).unwrap() {
            let e = e.unwrap();
            let b = std::fs::read(e.path()).unwrap();
            assert_ne!(&b[..2], &[0xFF, 0xD8]);
            let name = e.file_name().to_string_lossy().to_string();
            let jpeg = gate::open_bytes(&gk, &name, &b).unwrap();
            assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        }

        // Immer gleich viele Tresor-Ordner, egal wie viele Ebenen
        let headers: Vec<Header> = (0..rv_riddle::hidden::SLOTS)
            .map(|k| Header::load(&level_dir(&stick, k)).unwrap())
            .collect();
        let inputs = vec![
            Input::ImageSequence(vec![4, 1, 7]),
            Input::Question("an der Ostsee war das".into()),
            Input::ImagePoint { x: 0.41, y: 0.59 },
            Input::GeoPoint {
                lat: 54.0870,
                lon: 12.1420,
            },
            Input::Choice(vec![2]),
            Input::Places(vec![(0.81, 0.9), (0.6, 0.51)]),
        ];
        let areas = open_all(&headers, &inputs, &gk).unwrap();
        assert_eq!(areas.len(), 2);
        let top = areas[0].slot;
        let data = level_dir(&stick, 0).join("data");
        let mut v = Vault::open_shared(
            &level_dir(&stick, top),
            &data,
            headers[top].clone(),
            areas.into_iter().next().unwrap().master,
        )
        .unwrap();
        assert_eq!(v.rank(), Some(2));
        v.write_bytes("/notiz.txt", b"geheim").unwrap();
        assert_eq!(v.collect_garbage().unwrap(), 0);

        let code = RecoveryCode::parse(&res.recovery_code).unwrap();
        let master = headers[top]
            .unlock(SlotKind::Recovery, code.secret())
            .unwrap();
        let v2 = Vault::open_shared(&level_dir(&stick, top), &data, headers[top].clone(), master)
            .unwrap();
        assert_eq!(v2.read_bytes("/notiz.txt").unwrap(), b"geheim");

        // Zweites Schreiben auf denselben Stick wird abgelehnt
        let again = CreateReq {
            target: stick.display().to_string(),
            title: String::new(),
            intro_text: String::new(),
            video: None,
            videos: vec![],
            shuffle_images: false,
            fill_bytes: 0,
            optional: vec![],
            optional_miss: 0,
            two: None,
            password: String::new(),
            stations: vec![StationReq::Question {
                text: "?".into(),
                mode: AnswerMode::Exact,
                words: 1,
                keys: vec!["stem:x".into()],
                hint: String::new(),
                case: false,
            }],
            attempts: None,
            levels: vec![],
            decoy: None,
        };
        assert!(create_stick_blocking(app.handle(), again.clone()).is_err());

        // Stick leeren: nur mit passender Dateizahl, danach ist Neu-Anlegen möglich
        let path = stick.display().to_string();
        let info = inspect_target(path.clone()).unwrap();
        assert!(info.has_vault && info.files > 10);
        assert!(clear_target(path.clone(), info.files + 1).is_err());
        assert_eq!(clear_target(path.clone(), info.files).unwrap(), info.files);
        assert_eq!(std::fs::read_dir(&stick).unwrap().count(), 0);
        // Auch fremde Daten (ohne Tresor) lassen sich leeren
        std::fs::write(stick.join("alt.txt"), b"x").unwrap();
        std::fs::create_dir(stick.join("Fotos")).unwrap();
        std::fs::write(stick.join("Fotos/a.jpg"), b"x").unwrap();
        let info = inspect_target(path.clone()).unwrap();
        assert!(!info.has_vault);
        assert_eq!(info.preview, vec!["Fotos/", "alt.txt"]);
        assert!(clear_target(path.clone(), 3).is_err());
        assert_eq!(clear_target(path.clone(), 2).unwrap(), 2);
        assert_eq!(std::fs::read_dir(&stick).unwrap().count(), 0);
        // Benutzerordner und Systemwurzel gelten als geschützt (nur Prüfung, nichts wird gelöscht)
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap();
        assert!(protected_dir(Path::new(&home)));
        assert!(!protected_dir(&stick));
        create_stick_blocking(app.handle(), again).unwrap();
    }
}
