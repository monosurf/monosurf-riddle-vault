//! Stick-Modus: Intro anzeigen, Rätsel lösen, Datei-Browser.

use crate::common::*;
use rv_core::crypto::SecretKey;
use rv_core::SlotKind;
use rv_core::{EntryKind, Header, RecoveryCode, Vault};
use rv_riddle::attempts::{self, AttemptState};
use rv_riddle::{combine, public_of, unlock_level, Input, LevelResult, StationKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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
    state.vaults.lock().unwrap().clear();
    state.known.lock().unwrap().clear();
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
        .map(|v| {
            root.join(INTRO_DIR)
                .join(Path::new(&v).file_name().unwrap_or_default())
        })
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string());
    Ok(IntroInfo {
        title: cfg.title,
        text: cfg.text,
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
    },
    ImagePoint {
        image: String,
        cols: u32,
        rows: u32,
        hint: String,
    },
    Question {
        text: String,
        words: u8,
        hint: String,
    },
}

/// Öffentliche Rätseldaten für die Oberfläche; Bilder als Data-URLs.
#[derive(Serialize)]
pub struct RiddleView {
    stations: Vec<StationView>,
    /// Ende (exklusiv) der Stationen je Ebene
    levels: Vec<usize>,
}

#[tauri::command]
pub async fn stick_riddle(state: State<'_, AppState>) -> CmdResult<RiddleView> {
    let root = state.root()?;
    tauri::async_runtime::spawn_blocking(move || {
        let header = Header::load(&root.join(VAULT_DIR)).map_err(err)?;
        let public = public_of(&header).map_err(err)?;
        let levels = public.level_ends();
        let img = |name: &str| -> CmdResult<String> {
            let file = Path::new(name).file_name().ok_or("Bildname ungültig")?;
            image_data_url(&root.join(RIDDLE_DIR).join(file), 1600)
        };
        public
            .stations
            .iter()
            .map(|s| {
                Ok(match &s.kind {
                    StationKind::ImageSequence {
                        images,
                        pick,
                        ordered,
                    } => StationView::ImageSequence {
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
                    StationKind::Question { text, words, .. } => StationView::Question {
                        text: text.clone(),
                        words: *words,
                        hint: s.hint.clone(),
                    },
                })
            })
            .collect::<CmdResult<Vec<_>>>()
            .map(|stations| RiddleView { stations, levels })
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

/// Öffnet alle Ebenen unterhalb von `level` mit den bekannten Stationsgeheimnissen.
fn open_lower_levels(
    root: &Path,
    state: &AppState,
    level: usize,
    secrets: &[SecretKey],
) -> CmdResult<()> {
    let header0 = Header::load(&root.join(VAULT_DIR)).map_err(err)?;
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
        let master = h.unlock(SlotKind::Riddle, &combine(&refs)).map_err(err)?;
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
) -> CmdResult<UnlockReply> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = state.root()?;
        let base = root.join(VAULT_DIR);
        let mut base_header = Header::load(&base).map_err(err)?;
        let dir = level_dir(&root, level);
        let header = Header::load(&dir).map_err(err)?;
        let inputs: Vec<Input> = inputs
            .into_iter()
            .map(|i| match i {
                InputReq::ImageSequence { selection } => Input::ImageSequence(selection),
                InputReq::ImagePoint { x, y } => Input::ImagePoint { x, y },
                InputReq::Question { text } => Input::Question(text),
            })
            .collect();
        if matches!(
            attempts::state(&base, &base_header),
            AttemptState::Locked | AttemptState::Wiped
        ) {
            return Ok(UnlockReply::NoAttemptsLeft {
                attempts: attempts::state(&base, &base_header),
            });
        }
        let known: Vec<SecretKey> = state.known.lock().unwrap().clone();
        let res = unlock_level(
            &header,
            level,
            &known,
            &inputs,
            thesaurus(),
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
                    Vault::open(&dir, header, master).map_err(err)?,
                );
                open_lower_levels(&root, &state, level, &secrets)?;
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
        let mut opened = Vec::new();
        for k in 0..n {
            match Vault::open_with_recovery(&level_dir(&root, k), &code) {
                Ok(v) => opened.push(v),
                Err(rv_core::Error::WrongKey) => return Ok(false),
                Err(e) => return Err(err(e)),
            }
        }
        attempts::reset(&root.join(VAULT_DIR));
        clear_vaults(&state);
        for (k, v) in opened.into_iter().enumerate() {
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
}

#[tauri::command]
pub fn fs_stats(state: State<AppState>, level: usize) -> CmdResult<VaultStats> {
    with_vault(&state, level, |v| {
        Ok(VaultStats {
            total_size: v.total_size(),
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
) -> CmdResult<()> {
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
        let tmp = {
            let mut g = state.temp_dir.lock().unwrap();
            if g.is_none() {
                let d = std::env::temp_dir().join(format!(
                    "riddle-vault-{}",
                    hex::encode(rv_core::crypto::random_array::<6>())
                ));
                std::fs::create_dir_all(&d).map_err(err)?;
                *g = Some(d);
            }
            g.clone().unwrap()
        };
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
    wipe_temp(&state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creator::{create_stick_blocking, CreateReq, StationReq};
    use rv_riddle::{question_keys, AnswerMode};

    /// Ebenen wie in der App: Ebene 1 lösen, dann Ebene 2; nach dem Sperren direkt Ebene 2.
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
        let req = CreateReq {
            target: stick.display().to_string(),
            title: "T".into(),
            intro_text: String::new(),
            video: None,
            stations: vec![
                StationReq::ImageSequence {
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
                },
                StationReq::ImagePoint {
                    image: imgs[0].clone(),
                    cols: 12,
                    rows: 8,
                    x: 0.5,
                    y: 0.5,
                    hint: String::new(),
                },
            ],
            attempts: None,
            levels: vec![2, 3],
        };
        create_stick_blocking(app.handle(), req).unwrap();
        let state = app.state::<AppState>();
        *state.root.lock().unwrap() = Some(stick.clone());
        let h = app.handle().clone();
        let unlock = |level: usize, inputs: Vec<InputReq>| {
            tauri::async_runtime::block_on(stick_unlock(h.clone(), level, inputs)).unwrap()
        };
        let lv = || stick_levels(app.state::<AppState>()).unwrap();
        let q = |t: &str| InputReq::Question { text: t.into() };
        let seq = || InputReq::ImageSequence {
            selection: vec![5, 2],
        };
        let pt = || InputReq::ImagePoint { x: 0.5, y: 0.5 };

        assert_eq!(lv(), vec![false, false]);
        assert!(matches!(
            unlock(0, vec![seq(), q("Nordsee")]),
            UnlockReply::Failed { .. }
        ));
        assert!(matches!(
            unlock(0, vec![seq(), q("Ostsee")]),
            UnlockReply::Unlocked
        ));
        assert_eq!(lv(), vec![true, false]);
        fs_mkdir(app.state::<AppState>(), 0, "/eins".into()).unwrap();
        assert!(fs_list(app.state::<AppState>(), 1, "/".into()).is_err());
        assert!(matches!(
            unlock(1, vec![InputReq::ImagePoint { x: 0.05, y: 0.05 }]),
            UnlockReply::Failed { .. }
        ));
        assert!(matches!(unlock(1, vec![pt()]), UnlockReply::Unlocked));
        assert_eq!(lv(), vec![true, true]);
        fs_mkdir(app.state::<AppState>(), 1, "/zwei".into()).unwrap();

        stick_lock(app.state::<AppState>());
        assert_eq!(lv(), vec![false, false]);
        // Direkt die oberste Ebene: alle Stationen auf einmal, öffnet auch Ebene 1.
        assert!(matches!(
            unlock(1, vec![seq(), q("an der Ostsee"), pt()]),
            UnlockReply::Unlocked
        ));
        assert_eq!(lv(), vec![true, true]);
        let names = |l| {
            fs_list(app.state::<AppState>(), l, "/".into())
                .unwrap()
                .into_iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(0), vec!["eins"]);
        assert_eq!(names(1), vec!["zwei"]);
    }
}
