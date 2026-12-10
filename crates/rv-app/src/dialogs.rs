//! Datei-Dialoge auf Rust-Seite (kein JS-Plugin nötig).

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub async fn pick_files(app: AppHandle, kind: String, multiple: bool) -> Vec<String> {
    let mut d = app.dialog().file();
    d = match kind.as_str() {
        "image" => d.add_filter("Bilder", &["jpg", "jpeg", "png", "webp", "gif", "bmp"]),
        "video" => d.add_filter("Videos", &["mp4", "webm", "m4v", "ogv"]),
        _ => d,
    };
    let to_strings = |v: Vec<tauri_plugin_dialog::FilePath>| -> Vec<String> {
        v.into_iter()
            .filter_map(|p| p.into_path().ok())
            .map(|p| p.display().to_string())
            .collect()
    };
    if multiple {
        d.blocking_pick_files().map(to_strings).unwrap_or_default()
    } else {
        d.blocking_pick_file()
            .map(|p| to_strings(vec![p]))
            .unwrap_or_default()
    }
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}
