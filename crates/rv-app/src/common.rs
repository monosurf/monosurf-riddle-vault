//! Gemeinsame Hilfen: Fehler, Thesaurus, Bilder, Pfade.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rv_riddle::Thesaurus;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const INTRO_DIR: &str = "intro";
pub const INTRO_FILE: &str = "intro.json";
/// Unauffällige Ordnernamen (neue Sticks). Alte Sticks heißen `riddle` und `vault`.
pub const RIDDLE_DIR: &str = "assets";
pub const VAULT_DIR: &str = "cache";
const LEGACY_RIDDLE_DIR: &str = "riddle";
const LEGACY_VAULT_DIR: &str = "vault";

/// Name des Basis-Tresors auf diesem Stick (alt oder neu).
pub fn vault_name(root: &Path) -> &'static str {
    if root
        .join(LEGACY_VAULT_DIR)
        .join(rv_core::header::HEADER_FILE)
        .is_file()
    {
        LEGACY_VAULT_DIR
    } else {
        VAULT_DIR
    }
}

pub fn vault_base(root: &Path) -> PathBuf {
    root.join(vault_name(root))
}

pub fn riddle_dir(root: &Path) -> PathBuf {
    if !root.join(RIDDLE_DIR).is_dir() && root.join(LEGACY_RIDDLE_DIR).is_dir() {
        root.join(LEGACY_RIDDLE_DIR)
    } else {
        root.join(RIDDLE_DIR)
    }
}

/// Setzt unter Windows das Versteckt-Attribut (sonst nichts). Fehler sind egal.
pub fn hide(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("attrib")
            .arg("+h")
            .arg(path)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Fehler als Text für die Oberfläche.
pub type CmdResult<T> = Result<T, String>;

pub fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub fn thesaurus() -> &'static Thesaurus {
    static T: OnceLock<Thesaurus> = OnceLock::new();
    T.get_or_init(|| Thesaurus::from_text(include_str!("../resources/thesaurus.txt")))
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct IntroConfig {
    pub title: String,
    pub text: String,
    /// Dateiname im Ordner `intro/`
    #[serde(default)]
    pub video: Option<String>,
    /// Neue Sticks: Text, Video, Fragen und Bilder liegen verschlüsselt (Start-Passwort).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sealed: bool,
}

/// Liest ein Bild, verkleinert es und gibt es als JPEG-Data-URL zurück.
pub fn image_data_url(path: &Path, max: u32) -> CmdResult<String> {
    let img = image::open(path)
        .map_err(|e| format!("Bild {} kann nicht gelesen werden: {e}", path.display()))?;
    let img = if img.width() > max || img.height() > max {
        img.thumbnail(max, max)
    } else {
        img
    };
    let mut buf = std::io::Cursor::new(Vec::new());
    img.to_rgb8()
        .write_to(&mut buf, image::ImageFormat::Jpeg)
        .map_err(err)?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        B64.encode(buf.into_inner())
    ))
}

/// Kodiert ein Bild neu als JPEG (max. 1600 px). Dabei gehen alle Metadaten
/// (EXIF, GPS-Ort, Kamera) verloren – gewollt.
pub fn reencode_image_bytes(src: &Path) -> CmdResult<Vec<u8>> {
    let img = image::open(src)
        .map_err(|e| format!("Bild {} kann nicht gelesen werden: {e}", src.display()))?;
    let img = if img.width() > 1600 || img.height() > 1600 {
        img.thumbnail(1600, 1600)
    } else {
        img
    };
    let mut buf = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 88);
    img.to_rgb8().write_with_encoder(enc).map_err(err)?;
    Ok(buf)
}

/// JPEG-Bytes als Data-URL.
pub fn jpeg_data_url(bytes: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", B64.encode(bytes))
}

/// Ordner, in dem die laufende Programmdatei liegt (bei AppImage: Ordner der AppImage-Datei).
pub fn exe_dir() -> Option<PathBuf> {
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        return PathBuf::from(appimage).parent().map(|p| p.to_path_buf());
    }
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|p| p.to_path_buf())
}

/// Ordner des Tresors einer Ebene: Ebene 0 = Basisname, Ebene k = `{Basisname}-{k+1}`.
pub fn level_dir(root: &Path, level: usize) -> PathBuf {
    let name = vault_name(root);
    if level == 0 {
        root.join(name)
    } else {
        root.join(format!("{name}-{}", level + 1))
    }
}

pub fn is_stick_root(dir: &Path) -> bool {
    vault_base(dir).join(rv_core::header::HEADER_FILE).is_file()
}

/// Abbruch-Wunsch für lange Aufgaben (Auffüllen, Auffrischen).
pub static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn cancelled() -> bool {
    CANCEL.load(std::sync::atomic::Ordering::SeqCst)
}
