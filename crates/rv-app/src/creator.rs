//! Ersteller-Assistent: Stick vorbereiten, Rätsel bauen, Tresor anlegen.

use crate::common::*;
use rv_core::crypto::{random_array, SecretKey};
use rv_core::{Header, KdfParams, RecoveryCode, SlotKind, Vault};
use rv_riddle::{
    answer_would_match, build_levels, estimate_levels, estimate_strength, question_keys,
    AnswerMode, BuildOptions, Solution, StationKind, StationSpec,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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
        exact_key,
        synsets,
    }
}

/// Prüft, ob ein Beispielsatz akzeptiert würde.
#[tauri::command]
pub fn test_answer(mode: AnswerMode, words: u8, keys: Vec<String>, text: String) -> bool {
    let kind = StationKind::Question {
        text: String::new(),
        mode,
        words,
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
    },
    ImagePoint {
        image: String,
        cols: u32,
        rows: u32,
        x: f32,
        y: f32,
        hint: String,
    },
    Question {
        text: String,
        mode: AnswerMode,
        words: u8,
        keys: Vec<String>,
        hint: String,
    },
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
            StationReq::Question {
                text, mode, words, ..
            } => StationKind::Question {
                text: text.clone(),
                mode: *mode,
                words: *words,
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
}

#[tauri::command]
pub fn strength(stations: Vec<StationReq>, levels: Option<Vec<usize>>) -> StrengthInfo {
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
    let la = estimate_levels(&kinds, &answers, &ends, 14.0);
    let lb = estimate_levels(&kinds, &answers, &ends, 7.0);
    let levels = la
        .into_iter()
        .zip(lb)
        .map(|(x, y)| LevelStrength {
            strangers_bits: x.total_bits,
            strangers_rating: x.rating,
            acquaintances_bits: y.total_bits,
            acquaintances_rating: y.rating,
        })
        .collect();
    StrengthInfo {
        levels,
        strangers_bits: a.total_bits,
        strangers_rating: a.rating,
        acquaintances_bits: b.total_bits,
        acquaintances_rating: b.rating,
        per_station: a.per_station,
    }
}

#[derive(Deserialize)]
pub struct CreateReq {
    pub target: String,
    pub title: String,
    pub intro_text: String,
    pub video: Option<String>,
    pub stations: Vec<StationReq>,
    #[serde(default)]
    pub attempts: Option<rv_riddle::AttemptPolicy>,
    /// Ebenen: Ende (exklusiv) der Stationen je Ebene. Leer = eine Ebene.
    #[serde(default)]
    pub levels: Vec<usize>,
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
                if name.starts_with("riddle-vault")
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

fn build_specs<R: Runtime>(
    stations: &[StationReq],
    riddle_dir: &Path,
    app: &AppHandle<R>,
) -> CmdResult<Vec<StationSpec>> {
    let total_images: usize = stations
        .iter()
        .map(|s| match s {
            StationReq::ImageSequence { images, .. } => images.len(),
            StationReq::ImagePoint { .. } => 1,
            _ => 0,
        })
        .sum::<usize>()
        .max(1);
    let mut done = 0usize;
    let mut store = |src: &str| -> CmdResult<String> {
        let name = format!("{}.jpg", hex::encode(random_array::<8>()));
        reencode_image(Path::new(src), &riddle_dir.join(&name))?;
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
        specs.push(match s {
            StationReq::ImageSequence {
                images,
                pick,
                ordered,
                solution,
                hint,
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
                    hint: hint.clone(),
                    solution: Solution::ImageSequence(solution.clone()),
                }
            }
            StationReq::ImagePoint {
                image,
                cols,
                rows,
                x,
                y,
                hint,
            } => StationSpec {
                kind: StationKind::ImagePoint {
                    image: store(image)?,
                    cols: *cols,
                    rows: *rows,
                },
                hint: hint.clone(),
                solution: Solution::ImagePoint { x: *x, y: *y },
            },
            StationReq::Question {
                text,
                mode,
                words,
                keys,
                hint,
            } => StationSpec {
                kind: StationKind::Question {
                    text: text.clone(),
                    mode: *mode,
                    words: *words,
                },
                hint: hint.clone(),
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
    let riddle_dir = target.join(RIDDLE_DIR);
    let intro_dir = target.join(INTRO_DIR);
    std::fs::create_dir_all(&riddle_dir).map_err(err)?;
    std::fs::create_dir_all(&intro_dir).map_err(err)?;

    let specs = build_specs(&req.stations, &riddle_dir, app)?;

    // Intro
    let mut intro = IntroConfig {
        title: req.title.clone(),
        text: req.intro_text.clone(),
        video: None,
    };
    if let Some(v) = req.video.as_ref().filter(|v| !v.is_empty()) {
        let src = PathBuf::from(v);
        let name = format!("intro.{}", ext_of(&src));
        copy_with_progress(
            &src,
            &intro_dir.join(&name),
            app,
            "Intro-Video kopieren",
            0.2,
            0.6,
        )?;
        intro.video = Some(name);
    }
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
    let masters: Vec<SecretKey> = ends.iter().map(|_| SecretKey::random()).collect();
    let mut headers: Vec<Header> = Vec::new();
    for m in &masters {
        let mut h = Header::new();
        h.set_slot(m, SlotKind::Recovery, code.secret(), KdfParams::RECOVERY)
            .map_err(err)?;
        headers.push(h);
    }
    if let Some(a) = req.attempts {
        if a.max == 0 || a.max > 999 {
            return Err("Versuchsanzahl muss zwischen 1 und 999 liegen.".into());
        }
    }
    let opts = BuildOptions {
        attempts: req.attempts,
        ..BuildOptions::default()
    };
    build_levels(&mut headers, &masters, &specs, &ends, opts).map_err(err)?;
    emit(app, "Tresor anlegen", 0.85);
    for (k, (h, m)) in headers.into_iter().zip(masters).enumerate() {
        let dir = level_dir(&target, k);
        Vault::create(&dir, h, m).map_err(err)?;
        hide(&dir);
    }
    hide(&riddle_dir);
    let launchers = copy_launchers(&target, app)?;
    std::fs::write(target.join("LIESMICH.txt"), readme_text(&intro.title)).map_err(err)?;
    emit(app, "Fertig", 1.0);
    Ok(CreateResult {
        recovery_code: code.to_display(),
        launchers,
    })
}

fn readme_text(title: &str) -> String {
    format!(
        "{title}\r\n\r\nDieser Stick ist mit riddle-vault verschlüsselt.\r\n\r\n\
         Windows: Start.exe doppelt anklicken.\r\n\
         Ohne Installation: Start.html im Browser (Edge/Chrome) öffnen.\r\n\
         Linux:   Start-Linux.AppImage ausführen (ggf. vorher ausführbar machen).\r\n\r\n\
         Ordner cache/ und assets/ (evtl. versteckt) bitte nicht verändern.\r\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rv_core::Header;
    use rv_riddle::{unlock, Input, UnlockResult};

    fn make_image(path: &Path, shade: u8) {
        let img = image::RgbImage::from_fn(64, 48, |x, y| {
            image::Rgb([shade, (x * 4) as u8, (y * 5) as u8])
        });
        img.save(path).unwrap();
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
        let key = question_keys("Ostsee", AnswerMode::Exact, thesaurus())[0].clone();
        let req = CreateReq {
            target: stick.display().to_string(),
            title: "Test".into(),
            intro_text: "Hallo".into(),
            video: Some(src.join("intro.mp4").display().to_string()),
            stations: vec![
                StationReq::ImageSequence {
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
                },
                StationReq::ImagePoint {
                    image: imgs[0].clone(),
                    cols: 12,
                    rows: 8,
                    x: 0.4,
                    y: 0.6,
                    hint: String::new(),
                },
            ],
            attempts: None,
            levels: vec![2, 3],
        };
        let res = create_stick_blocking(app.handle(), req).unwrap();
        assert!(!res.launchers.is_empty());
        assert!(stick.join("intro").join("intro.json").is_file());
        assert!(stick.join("intro").join("intro.mp4").is_file());
        assert_eq!(std::fs::read_dir(stick.join("assets")).unwrap().count(), 11);
        assert!(is_stick_root(&stick));

        // Metadaten der Bilder: neu kodiert als JPEG
        for e in std::fs::read_dir(stick.join("assets")).unwrap() {
            let b = std::fs::read(e.unwrap().path()).unwrap();
            assert_eq!(&b[..2], &[0xFF, 0xD8]);
        }

        assert!(level_dir(&stick, 1).join("header.json").is_file());
        let vault_dir = level_dir(&stick, 1);
        let h = Header::load(&vault_dir).unwrap();
        let inputs = vec![
            Input::ImageSequence(vec![4, 1, 7]),
            Input::Question("an der Ostsee war das".into()),
            Input::ImagePoint { x: 0.41, y: 0.59 },
        ];
        let r = unlock(&h, &inputs, thesaurus(), &mut |_, _| {}).unwrap();
        let UnlockResult::Unlocked(master) = r else {
            panic!("Rätsel sollte aufgehen")
        };
        let mut v = Vault::open(&vault_dir, h, master).unwrap();
        v.write_bytes("/notiz.txt", b"geheim").unwrap();

        let code = RecoveryCode::parse(&res.recovery_code).unwrap();
        let v2 = Vault::open_with_recovery(&vault_dir, &code).unwrap();
        assert_eq!(v2.read_bytes("/notiz.txt").unwrap(), b"geheim");
        assert!(Vault::open_with_recovery(&level_dir(&stick, 0), &code).is_ok());

        // Zweites Schreiben auf denselben Stick wird abgelehnt
        let again = CreateReq {
            target: stick.display().to_string(),
            title: String::new(),
            intro_text: String::new(),
            video: None,
            stations: vec![StationReq::Question {
                text: "?".into(),
                mode: AnswerMode::Exact,
                words: 1,
                keys: vec!["stem:x".into()],
                hint: String::new(),
            }],
            attempts: None,
            levels: vec![],
        };
        assert!(create_stick_blocking(app.handle(), again).is_err());
    }
}
