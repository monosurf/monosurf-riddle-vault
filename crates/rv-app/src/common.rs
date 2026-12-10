//! Gemeinsame Hilfen: Fehler, Thesaurus, Bilder, Pfade.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rv_riddle::Thesaurus;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const INTRO_DIR: &str = "intro";
pub const INTRO_FILE: &str = "intro.json";
pub const RIDDLE_DIR: &str = "riddle";
pub const VAULT_DIR: &str = "vault";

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

/// Speichert ein Bild neu als JPEG (max. 1600 px). Dabei gehen alle Metadaten
/// (EXIF, GPS-Ort, Kamera) verloren – gewollt, denn die Rätselbilder liegen unverschlüsselt.
pub fn reencode_image(src: &Path, dest: &Path) -> CmdResult<()> {
    let img = image::open(src)
        .map_err(|e| format!("Bild {} kann nicht gelesen werden: {e}", src.display()))?;
    let img = if img.width() > 1600 || img.height() > 1600 {
        img.thumbnail(1600, 1600)
    } else {
        img
    };
    let file = std::fs::File::create(dest).map_err(err)?;
    let mut w = std::io::BufWriter::new(file);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, 88);
    img.to_rgb8().write_with_encoder(enc).map_err(err)?;
    Ok(())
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

/// Ordner des Tresors einer Ebene: Ebene 0 = `vault`, Ebene k = `vault-{k+1}`.
pub fn level_dir(root: &Path, level: usize) -> PathBuf {
    if level == 0 {
        root.join(VAULT_DIR)
    } else {
        root.join(format!("{VAULT_DIR}-{}", level + 1))
    }
}

pub fn is_stick_root(dir: &Path) -> bool {
    dir.join(VAULT_DIR)
        .join(rv_core::header::HEADER_FILE)
        .is_file()
}
