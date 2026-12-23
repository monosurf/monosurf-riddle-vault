// Unter Windows im Release kein Konsolenfenster öffnen.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod common;
mod creator;
mod dialogs;
mod stick;

use stick::AppState;
use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .setup(|app| {
            // Thesaurus im Hintergrund laden (~1 s), damit die Oberfläche sofort erscheint.
            std::thread::spawn(|| {
                common::thesaurus();
            });
            // Liegt neben der Programmdatei ein Tresor, startet der Stick-Modus.
            let root = std::env::var("RV_STICK_ROOT")
                .ok()
                .map(std::path::PathBuf::from)
                .or_else(common::exe_dir)
                .filter(|d| common::is_stick_root(d));
            if let Some(r) = root {
                let state = app.state::<AppState>();
                stick::set_root(app.handle(), &state, r)?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            stick::app_info,
            stick::open_stick,
            stick::stick_gate,
            stick::stick_gate_open,
            stick::stick_intro,
            stick::stick_riddle,
            stick::stick_unlock,
            stick::stick_unlock_recovery,
            stick::stick_lock,
            stick::stick_attempts,
            stick::stick_levels,
            stick::stick_areas,
            stick::stick_noise,
            stick::stick_refresh,
            stick::task_cancel,
            stick::fs_list,
            stick::fs_stats,
            stick::fs_mkdir,
            stick::fs_rename,
            stick::fs_remove,
            stick::fs_add,
            stick::fs_export,
            stick::fs_open,
            creator::lookup_concept,
            creator::test_answer,
            creator::analyze_answer,
            creator::image_preview,
            creator::strength,
            creator::check_stations,
            creator::inspect_target,
            creator::clear_target,
            creator::create_stick,
            dialogs::pick_files,
            dialogs::pick_folder,
        ])
        .build(tauri::generate_context!())
        .expect("riddle-vault konnte nicht starten")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                stick::wipe_temp(&app.state::<AppState>());
            }
        });
}
