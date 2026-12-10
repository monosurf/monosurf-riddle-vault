//! Stick-Modus: Intro anzeigen, Rätsel lösen, Datei-Browser.

use crate::common::*;
use rv_core::{EntryKind, Header, RecoveryCode, Vault};
use rv_riddle::attempts::{self, AttemptState};
use rv_riddle::{public_of, unlock_with, Input, StationKind, UnlockResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Default)]
pub struct AppState {
    pub root: Mutex<Option<PathBuf>>,
    pub vault: Mutex<Option<Vault>>,
    pub temp_dir: Mutex<Option<PathBuf>>,
}

impl AppState {
    fn root(&self) -> CmdResult<PathBuf> {
        self.root.lock().unwrap().clone().ok_or_else(|| "Kein Stick geöffnet".to_string())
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
    let _ = app.asset_protocol_scope().allow_directory(p.join(INTRO_DIR), false);
    *state.vault.lock().unwrap() = None;
    *state.root.lock().unwrap() = Some(p);
    Ok(())
}

#[derive(Serialize)]
pub struct IntroInfo {
    title: String,
    text: String,
    /// Absoluter Pfad – die Oberfläche lädt das Video über das Asset-Protokoll.
    video_path: Option<String>,
}

#[tauri::command]
pub fn stick_intro(state: State<AppState>) -> CmdResult<IntroInfo> {
    let root = state.root()?;
    let cfg: IntroConfig = std::fs::read(root.join(INTRO_DIR).join(INTRO_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let video_path = cfg
        .video
        .map(|v| root.join(INTRO_DIR).join(Path::new(&v).file_name().unwrap_or_default()))
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string());
    Ok(IntroInfo { title: cfg.title, text: cfg.text, video_path })
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StationView {
    ImageSequence { images: Vec<String>, pick: usize, ordered: bool, hint: String },
    ImagePoint { image: String, cols: u32, rows: u32, hint: String },
    Question { text: String, words: u8, hint: String },
}

/// Öffentliche Rätseldaten für die Oberfläche; Bilder als Data-URLs.
#[tauri::command]
pub async fn stick_riddle(state: State<'_, AppState>) -> CmdResult<Vec<StationView>> {
    let root = state.root()?;
    tauri::async_runtime::spawn_blocking(move || {
        let header = Header::load(&root.join(VAULT_DIR)).map_err(err)?;
        let public = public_of(&header).map_err(err)?;
        let img = |name: &str| -> CmdResult<String> {
            let file = Path::new(name).file_name().ok_or("Bildname ungültig")?;
            image_data_url(&root.join(RIDDLE_DIR).join(file), 1600)
        };
        public
            .stations
            .iter()
            .map(|s| {
                Ok(match &s.kind {
                    StationKind::ImageSequence { images, pick, ordered } => StationView::ImageSequence {
                        images: images.iter().map(|i| img(i)).collect::<CmdResult<_>>()?,
                        pick: *pick,
                        ordered: *ordered,
                        hint: s.hint.clone(),
                    },
                    StationKind::ImagePoint { image, cols, rows } => StationView::ImagePoint {
                        image: img(image)?,
                        cols: *cols,
                        rows: *rows,
                        hint: s.hint.clone(),
                    },
                    StationKind::Question { text, words, .. } => {
                        StationView::Question { text: text.clone(), words: *words, hint: s.hint.clone() }
                    }
                })
            })
            .collect()
    })
    .await
    .map_err(err)?
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputReq {
    ImageSequence { selection: Vec<usize> },
    ImagePoint { x: f32, y: f32 },
    Question { text: String },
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
    let dir = state.root()?.join(VAULT_DIR);
    let header = Header::load(&dir).map_err(err)?;
    Ok(attempts::state(&dir, &header))
}

#[derive(Serialize, Clone)]
struct UnlockProgress {
    done: usize,
    total: usize,
}

#[tauri::command]
pub async fn stick_unlock(app: AppHandle, inputs: Vec<InputReq>) -> CmdResult<UnlockReply> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let dir = state.root()?.join(VAULT_DIR);
        let mut header = Header::load(&dir).map_err(err)?;
        let inputs: Vec<Input> = inputs
            .into_iter()
            .map(|i| match i {
                InputReq::ImageSequence { selection } => Input::ImageSequence(selection),
                InputReq::ImagePoint { x, y } => Input::ImagePoint { x, y },
                InputReq::Question { text } => Input::Question(text),
            })
            .collect();
        if matches!(attempts::state(&dir, &header), AttemptState::Locked | AttemptState::Wiped) {
            return Ok(UnlockReply::NoAttemptsLeft { attempts: attempts::state(&dir, &header) });
        }
        let res = unlock_with(
            &header,
            &inputs,
            thesaurus(),
            &mut |done, total| {
                let _ = app.emit("unlock-progress", UnlockProgress { done, total });
            },
            // Der Versuch wird gezählt, bevor die harte Prüfung startet (auch bei Absturz).
            &mut || attempts::begin(&dir, &header).unwrap_or(false),
        )
        .map_err(err)?;
        Ok(match res {
            UnlockResult::Unlocked(master) => {
                attempts::reset(&dir);
                let v = Vault::open(&dir, header, master).map_err(err)?;
                *state.vault.lock().unwrap() = Some(v);
                UnlockReply::Unlocked
            }
            UnlockResult::Failed { .. } => {
                UnlockReply::Failed { attempts: attempts::after_failure(&dir, &mut header).map_err(err)? }
            }
            UnlockResult::TooManyCombinations { combinations } => UnlockReply::TooMany { combinations },
            UnlockResult::Refused => UnlockReply::NoAttemptsLeft { attempts: attempts::state(&dir, &header) },
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub async fn stick_unlock_recovery(app: AppHandle, code: String) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let dir = state.root()?.join(VAULT_DIR);
        let code = RecoveryCode::parse(&code).map_err(|_| "Der Notfall-Code ist ungültig (Tippfehler?).".to_string())?;
        match Vault::open_with_recovery(&dir, &code) {
            Ok(v) => {
                attempts::reset(&dir);
                *state.vault.lock().unwrap() = Some(v);
                Ok(true)
            }
            Err(rv_core::Error::WrongKey) => Ok(false),
            Err(e) => Err(err(e)),
        }
    })
    .await
    .map_err(err)?
}

// ---------------- Datei-Browser ----------------

fn with_vault<T>(state: &AppState, f: impl FnOnce(&mut Vault) -> rv_core::Result<T>) -> CmdResult<T> {
    let mut g = state.vault.lock().unwrap();
    let v = g.as_mut().ok_or("Tresor ist gesperrt")?;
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
    if dir == "/" || dir.is_empty() { format!("/{name}") } else { format!("{}/{name}", dir.trim_end_matches('/')) }
}

#[tauri::command]
pub fn fs_list(state: State<AppState>, dir: String) -> CmdResult<Vec<FileEntry>> {
    with_vault(&state, |v| {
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
}

#[tauri::command]
pub fn fs_stats(state: State<AppState>) -> CmdResult<VaultStats> {
    with_vault(&state, |v| Ok(VaultStats { total_size: v.total_size() }))
}

#[tauri::command]
pub fn fs_mkdir(state: State<AppState>, path: String) -> CmdResult<()> {
    with_vault(&state, |v| v.mkdir(&path))
}

#[tauri::command]
pub fn fs_rename(state: State<AppState>, from: String, to: String) -> CmdResult<()> {
    with_vault(&state, |v| v.rename(&from, &to))
}

#[tauri::command]
pub fn fs_remove(state: State<AppState>, paths: Vec<String>) -> CmdResult<()> {
    with_vault(&state, |v| {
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
        std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| disk_size(&e.path())).sum()).unwrap_or(0)
    } else {
        std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
    }
}

/// Dateien/Ordner vom PC in den Tresor kopieren.
#[tauri::command]
pub async fn fs_add(app: AppHandle, sources: Vec<String>, dest_dir: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let total: u64 = sources.iter().map(|s| disk_size(Path::new(s))).sum();
        let mut base = 0u64;
        for s in &sources {
            let src = PathBuf::from(s);
            let name = src.file_name().ok_or("ungültiger Pfad")?.to_string_lossy().to_string();
            let dest = join(&dest_dir, &name);
            let label = format!("Verschlüssele {name}");
            let mut last = 0u64;
            let b = base;
            let mut prog = |n: u64| {
                last = n;
                let _ = app.emit("fs-progress", FsProgress { label: label.clone(), done: b + n, total });
            };
            with_vault(&state, |v| {
                if v.exists(&dest) {
                    return Err(rv_core::Error::AlreadyExists(dest.clone()));
                }
                if src.is_dir() { v.add_dir(&src, &dest, &mut prog) } else { v.add_file(&src, &dest, &mut prog) }
            })?;
            base += last;
        }
        let _ = app.emit("fs-progress", FsProgress { label: "Fertig".into(), done: total, total });
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Dateien/Ordner aus dem Tresor auf den PC exportieren.
#[tauri::command]
pub async fn fs_export(app: AppHandle, paths: Vec<String>, dest_dir: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let dest_dir = PathBuf::from(dest_dir);
        for p in &paths {
            let name = p.rsplit('/').next().unwrap_or("datei").to_string();
            let target = dest_dir.join(&name);
            if target.exists() {
                return Err(format!("{} existiert bereits im Zielordner", name));
            }
            let label = format!("Entschlüssele {name}");
            let mut prog = |n: u64| {
                let _ = app.emit("fs-progress", FsProgress { label: label.clone(), done: n, total: 0 });
            };
            with_vault(&state, |v| {
                if v.stat(p)?.kind == EntryKind::Dir {
                    v.export_dir(p, &target, &mut prog)
                } else {
                    v.export_file(p, &target, &mut prog)
                }
            })?;
        }
        let _ = app.emit("fs-progress", FsProgress { label: "Fertig".into(), done: 1, total: 1 });
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Öffnet eine Datei mit dem Standardprogramm. Dafür entsteht eine temporäre
/// Klartext-Kopie, die beim Sperren/Beenden gelöscht wird.
#[tauri::command]
pub async fn fs_open(app: AppHandle, path: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let tmp = {
            let mut g = state.temp_dir.lock().unwrap();
            if g.is_none() {
                let d = std::env::temp_dir().join(format!("riddle-vault-{}", hex::encode(rv_core::crypto::random_array::<6>())));
                std::fs::create_dir_all(&d).map_err(err)?;
                *g = Some(d);
            }
            g.clone().unwrap()
        };
        let name = path.rsplit('/').next().unwrap_or("datei").to_string();
        let sub = tmp.join(hex::encode(rv_core::crypto::random_array::<4>()));
        std::fs::create_dir_all(&sub).map_err(err)?;
        let target = sub.join(&name);
        with_vault(&state, |v| v.export_file(&path, &target, &mut |_| {}))?;
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_path(target.display().to_string(), None::<&str>).map_err(err)?;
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
    *state.vault.lock().unwrap() = None;
    wipe_temp(&state);
}
