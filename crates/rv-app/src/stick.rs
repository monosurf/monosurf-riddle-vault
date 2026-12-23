//! Stick-Modus: Intro anzeigen, Rätsel lösen, Datei-Browser.

use crate::common::*;
use rv_core::crypto::SecretKey;
use rv_core::pool;
use rv_core::SlotKind;
use rv_core::{EntryKind, Header, RecoveryCode, Vault};
use rv_riddle::attempts::{self, AttemptState};
use rv_riddle::gate::{self, Manifest, MapView};
use rv_riddle::{combine_gated, public_of, unlock_level_gated, Input, LevelResult, StationKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Default)]
pub struct AppState {
    pub root: Mutex<Option<PathBuf>>,
    /// Geöffnete Tresore je Ebene.
    pub vaults: Mutex<Vec<Option<Vault>>>,
    /// Stationsgeheimnisse der bereits gelösten Stationen (für die nächste Ebene).
    pub known: Mutex<Vec<SecretKey>>,
    pub temp_dir: Mutex<Option<PathBuf>>,
    /// Pool-Schlüssel aus dem Notfall-Code, falls ohne Start-Passwort geöffnet.
    pub rescue: Mutex<Option<(SecretKey, u32)>>,
    /// Tor-Schlüssel aus dem Start-Passwort und das damit geöffnete Manifest.
    pub gate: Mutex<Option<(SecretKey, Manifest)>>,
}

/// Anzahl der Ebenen auf dem Stick (Ordner vault, vault-2, …).
fn level_count(root: &Path) -> usize {
    let mut n = 1;
    while level_dir(root, n)
        .join(rv_core::header::HEADER_FILE)
        .is_file()
    {
        n += 1;
    }
    n
}

fn clear_vaults(state: &AppState) {
    *state.rescue.lock().unwrap() = None;
    state.vaults.lock().unwrap().clear();
    state.known.lock().unwrap().clear();
}

fn intro_config(root: &Path) -> IntroConfig {
    std::fs::read(root.join(INTRO_DIR).join(INTRO_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn gate_key(state: &AppState) -> Option<SecretKey> {
    state.gate.lock().unwrap().as_ref().map(|(k, _)| k.clone())
}

/// Manifest (verschlüsselte Texte), falls der Stick ein Start-Passwort hat.
/// Fehler, wenn das Passwort noch nicht eingegeben wurde.
fn manifest(state: &AppState, root: &Path) -> CmdResult<Option<Manifest>> {
    if !intro_config(root).sealed {
        return Ok(None);
    }
    state
        .gate
        .lock()
        .unwrap()
        .as_ref()
        .map(|(_, m)| Some(m.clone()))
        .ok_or_else(|| "Bitte zuerst das Passwort eingeben.".to_string())
}

/// Ordner für temporäre Klartext-Kopien (wird beim Sperren/Beenden gelöscht).
fn temp_dir(state: &AppState) -> CmdResult<PathBuf> {
    let mut g = state.temp_dir.lock().unwrap();
    if g.is_none() {
        let d = std::env::temp_dir().join(format!(
            "riddle-vault-{}",
            hex::encode(rv_core::crypto::random_array::<6>())
        ));
        std::fs::create_dir_all(&d).map_err(err)?;
        *g = Some(d);
    }
    Ok(g.clone().unwrap())
}

fn store_vault(state: &AppState, level: usize, v: Vault) {
    let mut g = state.vaults.lock().unwrap();
    if g.len() <= level {
        g.resize_with(level + 1, || None);
    }
    g[level] = Some(v);
}

impl AppState {
    fn root(&self) -> CmdResult<PathBuf> {
        self.root
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "Kein Stick geöffnet".to_string())
    }
}

#[derive(Serialize)]
pub struct AppInfo {
    mode: &'static str,
    root: Option<String>,
    version: &'static str,
    thesaurus_groups: usize,
}

#[tauri::command]
pub fn app_info(state: State<AppState>) -> AppInfo {
    let root = state.root.lock().unwrap().clone();
    AppInfo {
        mode: if root.is_some() { "stick" } else { "creator" },
        root: root.map(|r| r.display().to_string()),
        version: env!("CARGO_PKG_VERSION"),
        thesaurus_groups: thesaurus().len(),
    }
}

/// Öffnet einen Stick (Ordner) manuell, z. B. aus dem Ersteller heraus zum Testen.
#[tauri::command]
pub fn open_stick(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<()> {
    let p = PathBuf::from(path);
    if !is_stick_root(&p) {
        return Err("In diesem Ordner liegt kein riddle-vault-Tresor.".into());
    }
    set_root(&app, &state, p)
}

pub fn set_root(app: &AppHandle, state: &AppState, p: PathBuf) -> CmdResult<()> {
    let _ = app
        .asset_protocol_scope()
        .allow_directory(p.join(INTRO_DIR), false);
    clear_vaults(state);
    *state.gate.lock().unwrap() = None;
    *state.root.lock().unwrap() = Some(p);
    Ok(())
}

#[derive(Serialize)]
pub struct GateInfo {
    title: String,
    /// Stick hat ein Start-Passwort (neue Sticks immer).
    sealed: bool,
    /// Passwort wurde in dieser Sitzung schon eingegeben.
    open: bool,
}

#[tauri::command]
pub fn stick_gate(state: State<AppState>) -> CmdResult<GateInfo> {
    let root = state.root()?;
    let cfg = intro_config(&root);
    Ok(GateInfo {
        title: cfg.title,
        sealed: cfg.sealed,
        open: state.gate.lock().unwrap().is_some(),
    })
}

/// Prüft das Start-Passwort. `false` = falsch.
#[tauri::command]
pub async fn stick_gate_open<R: tauri::Runtime>(
    app: AppHandle<R>,
    password: String,
) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = state.root()?;
        let header = Header::load(&vault_base(&root)).map_err(err)?;
        let public = public_of(&header).map_err(err)?;
        let gp = public.gate.ok_or("Dieser Stick hat kein Start-Passwort.")?;
        let key = gate::gate_key(&gp, &password).map_err(err)?;
        let data = std::fs::read(root.join(INTRO_DIR).join(gate::MANIFEST_FILE)).map_err(err)?;
        match gate::open_manifest(&key, &data) {
            Ok(m) => {
                *state.gate.lock().unwrap() = Some((key, m));
                Ok(true)
            }
            Err(rv_core::Error::WrongKey) => Ok(false),
            Err(e) => Err(err(e)),
        }
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
pub struct IntroInfo {
    title: String,
    text: String,
    /// Absoluter Pfad – die Oberfläche lädt das Video über das Asset-Protokoll.
    video_path: Option<String>,
    /// Alle Intro-Videos in Abspielreihenfolge (erstes = `video_path`).
    video_paths: Vec<String>,
}

#[tauri::command]
pub async fn stick_intro(app: AppHandle) -> CmdResult<IntroInfo> {
    tauri::async_runtime::spawn_blocking(move || stick_intro_blocking(&app))
        .await
        .map_err(err)?
}

fn stick_intro_blocking(app: &AppHandle) -> CmdResult<IntroInfo> {
    let state = app.state::<AppState>();
    let root = state.root()?;
    let cfg = intro_config(&root);
    if let Some(m) = manifest(&state, &root)? {
        // Videos in temporäre Dateien entschlüsseln (nur bis zum Sperren/Beenden).
        let mut video_paths = Vec::new();
        if let Some(key) = gate_key(&state) {
            for (i, v) in m.all_videos().iter().enumerate() {
                let src = root.join(INTRO_DIR).join(gate::asset_name(&v.file));
                if !src.is_file() {
                    continue;
                }
                let dir = temp_dir(&state)?;
                let ext: String = v
                    .ext
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect();
                let dest = dir.join(format!("intro-{}.{ext}", i + 1));
                if !dest.is_file() {
                    decrypt_file(&key, &src, &dest)?;
                }
                let _ = app.asset_protocol_scope().allow_directory(&dir, false);
                video_paths.push(dest.display().to_string());
            }
        }
        return Ok(IntroInfo {
            title: cfg.title,
            text: m.text,
            video_path: video_paths.first().cloned(),
            video_paths,
        });
    }
    let video_path = cfg
        .video
        .map(|v| {
            root.join(INTRO_DIR)
                .join(Path::new(&v).file_name().unwrap_or_default())
        })
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string());
    Ok(IntroInfo {
        title: cfg.title,
        text: cfg.text,
        video_paths: video_path.iter().cloned().collect(),
        video_path,
    })
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationView {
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
    /// Ort auf der Karte; `view`: Start-Ausschnitt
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
    /// Zuordnen: Elemente als Bild (Data-URL) oder Wort; `map` = Kartenbild statt rechter Seite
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
pub struct ItemView {
    image: Option<String>,
    word: String,
}

/// Öffentliche Rätseldaten für die Oberfläche; Bilder als Data-URLs.
#[derive(Serialize)]
pub struct RiddleView {
    stations: Vec<StationView>,
    /// Ende (exklusiv) der Stationen je Ebene
    levels: Vec<usize>,
    /// Bilder in zufälliger Reihenfolge anzeigen
    shuffle: bool,
    /// Verborgene Ebenen: keine Ebenen-Anzeige
    hidden: bool,
    /// Zu zweit öffnen
    two: Option<gate::TwoPerson>,
}

/// Entschlüsselt eine mit dem Tor-Schlüssel verschlüsselte Datei blockweise.
fn decrypt_file(key: &SecretKey, src: &Path, dest: &Path) -> CmdResult<()> {
    use std::io::{Read, Write};
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    let mut o = gate::asset_opener(key, &name);
    let total = std::fs::metadata(src).map_err(err)?.len();
    let mut r = std::io::BufReader::new(std::fs::File::open(src).map_err(err)?);
    let mut hdr = vec![0u8; rv_core::vault::BlobOpener::HEADER_LEN];
    r.read_exact(&mut hdr).map_err(err)?;
    let ctl = o.read_header(&hdr).map_err(err)?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(dest).map_err(err)?);
    let mut left = total - hdr.len() as u64;
    let mut buf = vec![0u8; ctl];
    let mut n = 0u32;
    loop {
        let len = (ctl as u64).min(left) as usize;
        r.read_exact(&mut buf[..len]).map_err(err)?;
        left -= len as u64;
        let last = left == 0;
        w.write_all(&o.open_chunk(&buf[..len], n, last).map_err(err)?)
            .map_err(err)?;
        if last {
            break;
        }
        n += 1;
    }
    w.flush().map_err(err)
}

#[tauri::command]
pub async fn stick_riddle(state: State<'_, AppState>) -> CmdResult<RiddleView> {
    let root = state.root()?;
    let m = manifest(&state, &root)?;
    let key = gate_key(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let header = Header::load(&vault_base(&root)).map_err(err)?;
        let public = public_of(&header).map_err(err)?;
        let levels = public.level_ends();
        let hidden = public.hidden.is_some();
        let img = |name: &str| -> CmdResult<String> {
            let file = Path::new(name).file_name().ok_or("Bildname ungültig")?;
            let path = riddle_dir(&root).join(file);
            match (&m, &key) {
                (Some(_), Some(k)) => {
                    let data = std::fs::read(&path).map_err(err)?;
                    let jpeg = gate::open_bytes(k, &file.to_string_lossy(), &data)
                        .map_err(|_| "Ein Rätselbild ist beschädigt.".to_string())?;
                    Ok(jpeg_data_url(&jpeg))
                }
                _ => image_data_url(&path, 1600),
            }
        };
        // Texte: bei Sticks mit Passwort aus dem Manifest
        let text_of = |i: usize, public_text: &str| -> String {
            m.as_ref()
                .and_then(|m| m.questions.get(i).cloned())
                .unwrap_or_else(|| public_text.to_string())
        };
        let hint_of = |i: usize, public_hint: &str| -> String {
            m.as_ref()
                .and_then(|m| m.hints.get(i).cloned())
                .unwrap_or_else(|| public_hint.to_string())
        };
        public
            .stations
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Ok(match &s.kind {
                    StationKind::ImageSequence {
                        images,
                        pick,
                        ordered,
                    } => StationView::ImageSequence {
                        images: images.iter().map(|i| img(i)).collect::<CmdResult<_>>()?,
                        pick: *pick,
                        ordered: *ordered,
                        hint: hint_of(i, &s.hint),
                        text: text_of(i, ""),
                    },
                    StationKind::ImagePoint { image, cols, rows } => StationView::ImagePoint {
                        image: img(image)?,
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
                        image: img(image)?,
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
                            Some(i) => Some(img(i)?),
                            None => None,
                        },
                        labels: m
                            .as_ref()
                            .and_then(|m| m.place_labels.get(i).cloned())
                            .unwrap_or_default(),
                        count: places.len(),
                        need: *need,
                        view: m
                            .as_ref()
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
                            .as_ref()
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
                        let words = m.as_ref().and_then(|m| m.match_words.get(i).cloned());
                        let items =
                            |v: &[String], w: Option<&Vec<String>>| -> CmdResult<Vec<ItemView>> {
                                v.iter()
                                    .enumerate()
                                    .map(|(k, name)| {
                                        Ok(if name.is_empty() {
                                            ItemView {
                                                image: None,
                                                word: w
                                                    .and_then(|w| w.get(k).cloned())
                                                    .unwrap_or_else(|| format!("{}", k + 1)),
                                            }
                                        } else {
                                            ItemView {
                                                image: Some(img(name)?),
                                                word: String::new(),
                                            }
                                        })
                                    })
                                    .collect()
                            };
                        StationView::Match {
                            text: text_of(i, ""),
                            left: items(left, words.as_ref().map(|w| &w.left))?,
                            right: items(right, words.as_ref().map(|w| &w.right))?,
                            map: match map {
                                Some(mm) => Some(img(&mm.image)?),
                                None => None,
                            },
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
                            .as_ref()
                            .and_then(|m| m.maps.get(i).copied().flatten())
                            .unwrap_or_default(),
                    },
                })
            })
            .collect::<CmdResult<Vec<_>>>()
            .map(|stations| RiddleView {
                stations,
                levels,
                hidden,
                shuffle: m.as_ref().is_some_and(|m| m.shuffle_images),
                two: m.as_ref().and_then(|m| m.two.clone()),
            })
    })
    .await
    .map_err(err)?
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputReq {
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
pub enum UnlockReply {
    Unlocked,
    Failed { attempts: AttemptState },
    TooMany { combinations: usize },
    NoAttemptsLeft { attempts: AttemptState },
}

#[tauri::command]
pub fn stick_attempts(state: State<AppState>) -> CmdResult<AttemptState> {
    let dir = vault_base(&state.root()?);
    let header = Header::load(&dir).map_err(err)?;
    // Verborgene Ebenen: den Zähler nicht anzeigen (verriete, ob etwas gezählt hat).
    if public_of(&header).map_err(err)?.hidden.is_some() {
        return Ok(AttemptState::Unlimited);
    }
    Ok(attempts::state(&dir, &header))
}

/// Blob-Ordner: bei verborgenen Ebenen für alle Tresore derselbe.
fn data_dir(root: &Path, level: usize) -> PathBuf {
    let hidden = Header::load(&vault_base(root))
        .ok()
        .and_then(|h| public_of(&h).ok())
        .is_some_and(|p| p.hidden.is_some());
    level_dir(root, if hidden { 0 } else { level }).join(rv_core::vault::DATA_DIR)
}

/// Pool-Schlüssel und Blockzahl eines aufgefüllten Sticks.
fn pool_of(state: &AppState) -> Option<(SecretKey, u32)> {
    state
        .gate
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(_, m)| m.pool > 0)
        .map(|(k, m)| (pool::key_from_gate(k), m.pool))
        .or_else(|| state.rescue.lock().unwrap().clone())
}

fn open_area(
    state: &AppState,
    root: &Path,
    level: usize,
    header: Header,
    master: SecretKey,
) -> CmdResult<Vault> {
    Vault::open_pooled(
        &level_dir(root, level),
        &data_dir(root, level),
        header,
        master,
        pool_of(state).map(|(k, _)| k),
    )
    .map_err(err)
}

/// Schreibt die Blöcke `picks` neu (Rauschen, Auffrischen) und dazu alle Verzeichnisse.
/// Eigene freie Blöcke bekommen neues Füllmaterial, alle anderen nur eine neue äußere
/// Verschlüsselung – damit kann nichts von anderen Bereichen verloren gehen.
fn renew(
    state: &AppState,
    root: &Path,
    picks: &[u32],
    key: &SecretKey,
    progress: &mut dyn FnMut(usize),
) -> CmdResult<()> {
    let free: std::collections::HashSet<u32> = state
        .vaults
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .flat_map(|v| v.free_slots())
        .collect();
    let data = data_dir(root, 0);
    for (i, &n) in picks.iter().enumerate() {
        if cancelled() {
            break;
        }
        let path = data.join(pool::slot_name(key, n));
        let new = if free.contains(&n) {
            Some(pool::filler(key, n))
        } else {
            // Beschädigte Blöcke nicht anfassen.
            match std::fs::read(&path) {
                Ok(d) => pool::rewrap(key, n, &d).ok(),
                Err(_) => None,
            }
        };
        if let Some(new) = new {
            rv_core::vault::write_slot(&path, &new).map_err(err)?;
        }
        progress(i + 1);
    }
    for k in 0..level_count(root) {
        let path = level_dir(root, k).join(rv_core::vault::INDEX_FILE);
        let data = std::fs::read(&path).map_err(err)?;
        if let Ok(pt) = pool::unwrap_index(key, &data) {
            rv_core::vault::write_slot(&path, &pool::wrap_index(key, &pt)).map_err(err)?;
        }
    }
    Ok(())
}

/// Rauschen vor dem Sperren: einige Blöcke neu schreiben.
#[tauri::command]
pub async fn stick_noise<R: tauri::Runtime>(app: AppHandle<R>) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let Some((key, total)) = pool_of(&state) else {
            return Ok(());
        };
        CANCEL.store(false, Ordering::SeqCst);
        renew(
            &state,
            &state.root()?,
            &pool::noise_picks(total),
            &key,
            &mut |_| {},
        )
    })
    .await
    .map_err(err)?
}

/// Alle Blöcke neu verschlüsseln. Jederzeit abbrechbar.
#[tauri::command]
pub async fn stick_refresh<R: tauri::Runtime>(app: AppHandle<R>) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (key, total) = pool_of(&state).ok_or("Dieser Stick ist nicht aufgefüllt.")?;
        CANCEL.store(false, Ordering::SeqCst);
        let picks: Vec<u32> = (0..total).collect();
        renew(&state, &state.root()?, &picks, &key, &mut |done| {
            let _ = app.emit(
                "refresh-progress",
                UnlockProgress {
                    done,
                    total: total as usize,
                },
            );
        })?;
        Ok(!cancelled())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn task_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

#[derive(Serialize)]
pub struct Areas {
    /// Geöffnete Tresore, höchste Ebene zuerst
    areas: Vec<usize>,
    /// Scheintresor, falls zusätzlich zu echten Ebenen offen (Notfall-Code)
    decoy: Option<usize>,
    hidden: bool,
    /// Schein-Rätsel, das vor dem Scheintresor kommt (nur wenn sonst nichts offen ist)
    stage: Option<rv_riddle::decoy::Stage>,
}

#[tauri::command]
pub fn stick_areas(state: State<AppState>) -> Areas {
    let g = state.vaults.lock().unwrap();
    let mut open: Vec<(u8, usize)> = g
        .iter()
        .enumerate()
        .filter_map(|(k, v)| v.as_ref().map(|v| (v.rank().unwrap_or(0), k)))
        .collect();
    open.sort_by(|a, b| b.cmp(a));
    let real = open.iter().any(|(r, _)| *r > 0);
    let hidden = state
        .root()
        .ok()
        .and_then(|r| Header::load(&vault_base(&r)).ok())
        .and_then(|h| public_of(&h).ok())
        .is_some_and(|p| p.hidden.is_some());
    Areas {
        hidden,
        areas: open
            .iter()
            .filter(|(r, _)| !real || *r > 0)
            .map(|(_, k)| *k)
            .collect(),
        decoy: open.iter().find(|(r, _)| real && *r == 0).map(|(_, k)| *k),
        stage: open
            .iter()
            .find(|(r, _)| !real && *r == 0)
            .and_then(|(_, k)| g[*k].as_ref())
            .and_then(|v| rv_riddle::decoy::read_stage(v.extra())),
    }
}

/// Entsperren bei verborgenen Ebenen: alle Stationen auf einmal.
fn unlock_hidden_stick<R: tauri::Runtime>(
    app: &AppHandle<R>,
    state: &AppState,
    root: &Path,
    inputs: &[Input],
    gate: Option<&SecretKey>,
) -> CmdResult<UnlockReply> {
    let base = vault_base(root);
    let base_header = Header::load(&base).map_err(err)?;
    let mut headers = Vec::new();
    for k in 0..level_count(root) {
        headers.push(Header::load(&level_dir(root, k)).map_err(err)?);
    }
    let exhausted = matches!(
        attempts::state(&base, &base_header),
        AttemptState::Locked | AttemptState::Wiped
    );
    let res = rv_riddle::hidden::unlock_hidden(
        &headers,
        inputs,
        thesaurus(),
        gate,
        exhausted,
        &mut |done, total| {
            let _ = app.emit("unlock-progress", UnlockProgress { done, total });
        },
        // Der Versuch wird gezählt, bevor die harte Prüfung startet (auch bei Absturz).
        &mut || {
            if !exhausted {
                let _ = attempts::begin(&base, &base_header);
            }
            true
        },
    )
    .map_err(err)?;
    use rv_riddle::hidden::HiddenResult;
    Ok(match res {
        HiddenResult::Opened { areas, real } => {
            if real {
                attempts::reset(&base);
            }
            clear_vaults(state);
            for o in areas {
                let v = open_area(state, root, o.slot, headers[o.slot].clone(), o.master)?;
                store_vault(state, o.slot, v);
            }
            UnlockReply::Unlocked
        }
        HiddenResult::Failed if exhausted => UnlockReply::NoAttemptsLeft {
            attempts: AttemptState::Locked,
        },
        HiddenResult::Failed => UnlockReply::Failed {
            attempts: match attempts::state(&base, &base_header) {
                AttemptState::Locked => AttemptState::Locked,
                _ => AttemptState::Unlimited,
            },
        },
        HiddenResult::TooManyCombinations { combinations } => UnlockReply::TooMany { combinations },
        HiddenResult::Refused => UnlockReply::NoAttemptsLeft {
            attempts: AttemptState::Locked,
        },
    })
}

#[derive(Serialize, Clone)]
struct UnlockProgress {
    done: usize,
    total: usize,
}

/// Öffnet alle Ebenen unterhalb von `level` mit den bekannten Stationsgeheimnissen.
fn open_lower_levels(
    root: &Path,
    state: &AppState,
    level: usize,
    secrets: &[SecretKey],
    gate: Option<&SecretKey>,
) -> CmdResult<()> {
    let header0 = Header::load(&vault_base(&root)).map_err(err)?;
    let ends = public_of(&header0).map_err(err)?.level_ends();
    for (j, &end) in ends.iter().enumerate().take(level) {
        if state
            .vaults
            .lock()
            .unwrap()
            .get(j)
            .is_some_and(|v| v.is_some())
        {
            continue;
        }
        let dir = level_dir(root, j);
        let h = Header::load(&dir).map_err(err)?;
        let refs: Vec<&SecretKey> = secrets[..end].iter().collect();
        let master = h
            .unlock(SlotKind::Riddle, &combine_gated(gate, &refs))
            .map_err(err)?;
        store_vault(state, j, Vault::open(&dir, h, master).map_err(err)?);
    }
    Ok(())
}

/// Entsperrt die Ebene `level`. `inputs` sind die Eingaben der Stationen dieser Ebene
/// (bzw. aller noch nicht gelösten Stationen bis zu ihrem Ende).
#[tauri::command]
pub async fn stick_unlock<R: tauri::Runtime>(
    app: AppHandle<R>,
    level: usize,
    inputs: Vec<InputReq>,
    second: Option<Vec<u8>>,
) -> CmdResult<UnlockReply> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = state.root()?;
        let base = vault_base(&root);
        let mut base_header = Header::load(&base).map_err(err)?;
        let dir = level_dir(&root, level);
        let header = Header::load(&dir).map_err(err)?;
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
        let public = public_of(&base_header).map_err(err)?;
        let gate = if public.gate.is_some() {
            Some(gate_key(&state).ok_or("Bitte zuerst das Passwort eingeben.")?)
        } else {
            None
        };
        if public.hidden.is_some() {
            // Zu zweit mit zwei Sticks: die Schlüsseldatei gehört zum Rätsel-Schlüssel.
            let two = state
                .gate
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|(_, m)| m.two.clone());
            let gate = match (two, gate) {
                (Some(t), Some(g)) => Some(t.riddle_gate(&g, second.as_deref())?),
                (_, g) => g,
            };
            return unlock_hidden_stick(&app, &state, &root, &inputs, gate.as_ref());
        }
        if matches!(
            attempts::state(&base, &base_header),
            AttemptState::Locked | AttemptState::Wiped
        ) {
            return Ok(UnlockReply::NoAttemptsLeft {
                attempts: attempts::state(&base, &base_header),
            });
        }
        let known: Vec<SecretKey> = state.known.lock().unwrap().clone();
        let res = unlock_level_gated(
            &header,
            level,
            &known,
            &inputs,
            thesaurus(),
            gate.as_ref(),
            &mut |done, total| {
                let _ = app.emit("unlock-progress", UnlockProgress { done, total });
            },
            // Der Versuch wird gezählt, bevor die harte Prüfung startet (auch bei Absturz).
            &mut || attempts::begin(&base, &base_header).unwrap_or(false),
        )
        .map_err(err)?;
        Ok(match res {
            LevelResult::Unlocked { master, secrets } => {
                attempts::reset(&base);
                store_vault(
                    &state,
                    level,
                    open_area(&state, &root, level, header, master)?,
                );
                open_lower_levels(&root, &state, level, &secrets, gate.as_ref())?;
                *state.known.lock().unwrap() = secrets;
                UnlockReply::Unlocked
            }
            LevelResult::Failed { .. } => UnlockReply::Failed {
                attempts: attempts::after_failure(&base, &mut base_header).map_err(err)?,
            },
            LevelResult::TooManyCombinations { combinations } => {
                UnlockReply::TooMany { combinations }
            }
            LevelResult::Refused => UnlockReply::NoAttemptsLeft {
                attempts: attempts::state(&base, &base_header),
            },
        })
    })
    .await
    .map_err(err)?
}

/// Welche Ebenen sind geöffnet?
#[tauri::command]
pub fn stick_levels(state: State<AppState>) -> CmdResult<Vec<bool>> {
    let root = state.root()?;
    let n = level_count(&root);
    let g = state.vaults.lock().unwrap();
    Ok((0..n)
        .map(|k| g.get(k).is_some_and(|v| v.is_some()))
        .collect())
}

#[tauri::command]
pub async fn stick_unlock_recovery(app: AppHandle, code: String) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = state.root()?;
        let code = RecoveryCode::parse(&code)
            .map_err(|_| "Der Notfall-Code ist ungültig (Tippfehler?).".to_string())?;
        let n = level_count(&root);
        let hidden = public_of(&Header::load(&vault_base(&root)).map_err(err)?)
            .map_err(err)?
            .hidden
            .is_some();
        let mut opened = Vec::new();
        let rescue = std::fs::read(root.join(INTRO_DIR).join(pool::RESCUE_FILE))
            .ok()
            .and_then(|d| pool::open_rescue(code.secret(), &d));
        *state.rescue.lock().unwrap() = rescue;
        for k in 0..n {
            let header = Header::load(&level_dir(&root, k)).map_err(err)?;
            match header.unlock(SlotKind::Recovery, code.secret()) {
                Ok(master) => opened.push((k, open_area(&state, &root, k, header, master)?)),
                // Verborgene Ebenen: Füllplätze lassen sich mit keinem Code öffnen.
                Err(rv_core::Error::WrongKey) if hidden => {}
                Err(rv_core::Error::WrongKey) => return Ok(false),
                Err(e) => return Err(err(e)),
            }
        }
        if opened.is_empty() {
            return Ok(false);
        }
        attempts::reset(&vault_base(&root));
        let rescue = state.rescue.lock().unwrap().clone();
        clear_vaults(&state);
        *state.rescue.lock().unwrap() = rescue;
        for (k, v) in opened {
            store_vault(&state, k, v);
        }
        Ok(true)
    })
    .await
    .map_err(err)?
}

// ---------------- Datei-Browser ----------------

fn with_vault<T>(
    state: &AppState,
    level: usize,
    f: impl FnOnce(&mut Vault) -> rv_core::Result<T>,
) -> CmdResult<T> {
    let mut g = state.vaults.lock().unwrap();
    let v = g
        .get_mut(level)
        .and_then(|v| v.as_mut())
        .ok_or("Diese Ebene ist gesperrt")?;
    f(v).map_err(err)
}

#[derive(Serialize)]
pub struct FileEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    modified: u64,
}

fn join(dir: &str, name: &str) -> String {
    if dir == "/" || dir.is_empty() {
        format!("/{name}")
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

#[tauri::command]
pub fn fs_list(state: State<AppState>, level: usize, dir: String) -> CmdResult<Vec<FileEntry>> {
    with_vault(&state, level, |v| {
        Ok(v.list(&dir)?
            .into_iter()
            .map(|(name, e)| FileEntry {
                path: join(&dir, &name),
                name,
                is_dir: e.kind == EntryKind::Dir,
                size: e.size,
                modified: e.modified,
            })
            .collect())
    })
}

#[derive(Serialize)]
pub struct VaultStats {
    total_size: u64,
    /// Freies Kontingent (nur aufgefüllte Sticks)
    free_bytes: Option<u64>,
}

#[tauri::command]
pub fn fs_stats(state: State<AppState>, level: usize) -> CmdResult<VaultStats> {
    with_vault(&state, level, |v| {
        Ok(VaultStats {
            total_size: v.total_size(),
            free_bytes: v.free_bytes(),
        })
    })
}

#[tauri::command]
pub fn fs_mkdir(state: State<AppState>, level: usize, path: String) -> CmdResult<()> {
    with_vault(&state, level, |v| v.mkdir(&path))
}

#[tauri::command]
pub fn fs_rename(state: State<AppState>, level: usize, from: String, to: String) -> CmdResult<()> {
    with_vault(&state, level, |v| v.rename(&from, &to))
}

#[tauri::command]
pub fn fs_remove(state: State<AppState>, level: usize, paths: Vec<String>) -> CmdResult<()> {
    with_vault(&state, level, |v| {
        for p in &paths {
            v.remove(p)?;
        }
        Ok(())
    })
}

#[derive(Serialize, Clone)]
struct FsProgress {
    label: String,
    done: u64,
    total: u64,
}

fn disk_size(p: &Path) -> u64 {
    if p.is_dir() {
        std::fs::read_dir(p)
            .map(|rd| rd.flatten().map(|e| disk_size(&e.path())).sum())
            .unwrap_or(0)
    } else {
        std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
    }
}

/// Dateien/Ordner vom PC in den Tresor kopieren.
#[tauri::command]
pub async fn fs_add(
    app: AppHandle,
    level: usize,
    sources: Vec<String>,
    dest_dir: String,
) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let total: u64 = sources.iter().map(|s| disk_size(Path::new(s))).sum();
        let mut base = 0u64;
        for s in &sources {
            let src = PathBuf::from(s);
            let name = src
                .file_name()
                .ok_or("ungültiger Pfad")?
                .to_string_lossy()
                .to_string();
            let dest = join(&dest_dir, &name);
            let label = format!("Verschlüssele {name}");
            let mut last = 0u64;
            let b = base;
            let mut prog = |n: u64| {
                last = n;
                let _ = app.emit(
                    "fs-progress",
                    FsProgress {
                        label: label.clone(),
                        done: b + n,
                        total,
                    },
                );
            };
            with_vault(&state, level, |v| {
                if v.exists(&dest) {
                    return Err(rv_core::Error::AlreadyExists(dest.clone()));
                }
                if src.is_dir() {
                    v.add_dir(&src, &dest, &mut prog)
                } else {
                    v.add_file(&src, &dest, &mut prog)
                }
            })?;
            base += last;
        }
        let _ = app.emit(
            "fs-progress",
            FsProgress {
                label: "Fertig".into(),
                done: total,
                total,
            },
        );
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Dateien/Ordner aus dem Tresor auf den PC exportieren.
#[tauri::command]
pub async fn fs_export(
    app: AppHandle,
    level: usize,
    paths: Vec<String>,
    dest_dir: String,
    // Ordner, die es schon gibt, ergänzen (verborgene Ebenen: ein Ordner aus mehreren Tresoren)
    merge: Option<bool>,
) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let dest_dir = PathBuf::from(dest_dir);
        for p in &paths {
            let name = p.rsplit('/').next().unwrap_or("datei").to_string();
            let target = dest_dir.join(&name);
            let is_dir = with_vault(&state, level, |v| Ok(v.stat(p)?.kind == EntryKind::Dir))?;
            if target.exists() && !(merge == Some(true) && is_dir && target.is_dir()) {
                return Err(format!("{} existiert bereits im Zielordner", name));
            }
            let label = format!("Entschlüssele {name}");
            let mut prog = |n: u64| {
                let _ = app.emit(
                    "fs-progress",
                    FsProgress {
                        label: label.clone(),
                        done: n,
                        total: 0,
                    },
                );
            };
            with_vault(&state, level, |v| {
                if v.stat(p)?.kind == EntryKind::Dir {
                    v.export_dir(p, &target, &mut prog)
                } else {
                    v.export_file(p, &target, &mut prog)
                }
            })?;
        }
        let _ = app.emit(
            "fs-progress",
            FsProgress {
                label: "Fertig".into(),
                done: 1,
                total: 1,
            },
        );
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Öffnet eine Datei mit dem Standardprogramm. Dafür entsteht eine temporäre
/// Klartext-Kopie, die beim Sperren/Beenden gelöscht wird.
#[tauri::command]
pub async fn fs_open(app: AppHandle, level: usize, path: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let tmp = temp_dir(&state)?;
        let name = path.rsplit('/').next().unwrap_or("datei").to_string();
        let sub = tmp.join(hex::encode(rv_core::crypto::random_array::<4>()));
        std::fs::create_dir_all(&sub).map_err(err)?;
        let target = sub.join(&name);
        with_vault(&state, level, |v| {
            v.export_file(&path, &target, &mut |_| {})
        })?;
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_path(target.display().to_string(), None::<&str>)
            .map_err(err)?;
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Löscht temporäre Klartext-Kopien (best effort: vorher mit Nullen überschreiben).
pub fn wipe_temp(state: &AppState) {
    if let Some(d) = state.temp_dir.lock().unwrap().take() {
        wipe_dir(&d);
        let _ = std::fs::remove_dir_all(&d);
    }
}

fn wipe_dir(d: &Path) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                wipe_dir(&p);
            } else if let Ok(m) = std::fs::metadata(&p) {
                if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&p) {
                    use std::io::Write;
                    let zeros = vec![0u8; 1 << 16];
                    let mut left = m.len();
                    while left > 0 {
                        let n = left.min(zeros.len() as u64) as usize;
                        if f.write_all(&zeros[..n]).is_err() {
                            break;
                        }
                        left -= n as u64;
                    }
                    let _ = f.sync_all();
                }
            }
        }
    }
}

#[tauri::command]
pub fn stick_lock(state: State<AppState>) {
    clear_vaults(&state);
    // Auch das Start-Passwort vergessen: danach erscheint wieder die Passwortabfrage.
    *state.gate.lock().unwrap() = None;
    wipe_temp(&state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creator::DecoyReq;
    use crate::creator::{create_stick_blocking, CreateReq, StationReq};
    use rv_riddle::{question_keys, AnswerMode};

    /// Verborgene Ebenen wie in der App: alle Stationen auf einmal, Scheintresor, Versuchslimit.
    #[test]
    fn stick_levels_flow() {
        let app = tauri::test::mock_app();
        app.manage(AppState::default());
        let tmp = tempfile::tempdir().unwrap();
        let stick = tmp.path().join("stick");
        std::fs::create_dir_all(&stick).unwrap();
        let mut imgs = Vec::new();
        for i in 0..8u8 {
            let p = tmp.path().join(format!("b{i}.png"));
            image::RgbImage::from_fn(32, 24, |x, _| image::Rgb([i * 30, x as u8, 0]))
                .save(&p)
                .unwrap();
            imgs.push(p.display().to_string());
        }
        let key = question_keys("Ostsee", AnswerMode::Exact, thesaurus())[0].clone();
        let stage = rv_riddle::decoy::Stage {
            name: "Elsa".into(),
            text: String::new(),
            stations: vec![rv_riddle::decoy::StageStation::Question {
                text: "Welcher Hund?".into(),
            }],
        };
        let req = CreateReq {
            target: stick.display().to_string(),
            title: "T".into(),
            intro_text: String::new(),
            video: None,
            videos: vec![],
            shuffle_images: false,
            fill_bytes: 0,
            optional: vec![],
            optional_miss: 0,
            two: None,
            password: String::new(),
            stations: vec![
                StationReq::ImageSequence {
                    text: String::new(),
                    images: imgs.clone(),
                    pick: 2,
                    ordered: true,
                    solution: vec![5, 2],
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
                    x: 0.5,
                    y: 0.5,
                    hint: String::new(),
                },
            ],
            attempts: Some(rv_riddle::AttemptPolicy {
                max: 2,
                on_exhausted: rv_riddle::OnExhausted::Lock,
            }),
            levels: vec![2, 3],
            decoy: Some(DecoyReq {
                zip_password: "koeder".into(),
                zip_name: "Privat".into(),
                doc_name: "Konten.txt".into(),
                doc_text: "PIN 4711".into(),
                zip_files: vec![imgs[1].clone()],
                files: vec![imgs[2].clone()],
                stage: Some(stage.clone()),
            }),
        };
        create_stick_blocking(app.handle(), req).unwrap();
        let state = app.state::<AppState>();
        *state.root.lock().unwrap() = Some(stick.clone());
        let h = app.handle().clone();
        // Leeres Start-Passwort: ohne Eingabe kein Entsperren, falsches Passwort abgelehnt.
        assert!(tauri::async_runtime::block_on(stick_unlock(h.clone(), 0, vec![], None)).is_err());
        assert!(!tauri::async_runtime::block_on(stick_gate_open(h.clone(), "x".into())).unwrap());
        assert!(tauri::async_runtime::block_on(stick_gate_open(h.clone(), "".into())).unwrap());
        let gate_again = || {
            assert!(tauri::async_runtime::block_on(stick_gate_open(h.clone(), " ".into())).unwrap())
        };
        let unlock = |inputs: Vec<InputReq>| {
            tauri::async_runtime::block_on(stick_unlock(h.clone(), 0, inputs, None)).unwrap()
        };
        let areas = || stick_areas(app.state::<AppState>());
        let q = |t: &str| InputReq::Question { text: t.into() };
        let seq = || InputReq::ImageSequence {
            selection: vec![5, 2],
        };
        let pt = |x: f32| InputReq::ImagePoint { x, y: x };
        let names = |l| {
            fs_list(app.state::<AppState>(), l, "/".into())
                .unwrap()
                .into_iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
        };
        let relock = || {
            stick_lock(app.state::<AppState>());
            gate_again();
        };

        // Alles falsch: es geht trotzdem etwas auf, nämlich der Scheintresor
        assert!(matches!(
            unlock(vec![seq(), q("Nordsee"), pt(0.5)]),
            UnlockReply::Unlocked
        ));
        let a = areas();
        assert_eq!((a.areas.len(), a.decoy), (1, None));
        assert_eq!(names(a.areas[0]), vec!["b2.png", "Privat.zip"]);
        assert_eq!(a.stage, Some(stage));
        relock();
        // Nur Ebene 1 richtig
        assert!(matches!(
            unlock(vec![seq(), q("Ostsee"), pt(0.05)]),
            UnlockReply::Unlocked
        ));
        let a = areas();
        assert_eq!(a.areas.len(), 1);
        assert!(names(a.areas[0]).is_empty());
        assert_eq!(a.stage, None);
        fs_mkdir(app.state::<AppState>(), a.areas[0], "/eins".into()).unwrap();
        relock();
        // Alles richtig: beide Ebenen, höchste zuerst
        assert!(matches!(
            unlock(vec![seq(), q("an der Ostsee"), pt(0.5)]),
            UnlockReply::Unlocked
        ));
        let a = areas();
        assert_eq!((a.areas.len(), a.decoy), (2, None));
        assert_eq!(names(a.areas[1]), vec!["eins"]);
        assert_eq!(
            stick_attempts(app.state::<AppState>()).unwrap(),
            AttemptState::Unlimited
        );
        relock();
        // Limit: nach 2 Fehlversuchen öffnet auch die richtige Lösung nur den Scheintresor
        for _ in 0..2 {
            unlock(vec![seq(), q("Nordsee"), pt(0.5)]);
            relock();
        }
        assert!(matches!(
            unlock(vec![seq(), q("Ostsee"), pt(0.5)]),
            UnlockReply::Unlocked
        ));
        assert_eq!(names(areas().areas[0]), vec!["b2.png", "Privat.zip"]);
    }
}
