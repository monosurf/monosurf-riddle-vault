//! Köder-ZIP für den Scheintresor: AES-256 (WinZip-Format), öffnen z. B. mit 7-Zip.
//! Das Passwort wird nur zum Verschlüsseln benutzt und nirgends gespeichert.

use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

/// Namen eindeutig machen ("a.txt" → "a (2).txt").
pub fn unique_name(name: &str, used: &mut Vec<String>) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = match clean.trim() {
        "" | "." | ".." => "Datei".to_string(),
        s => s.to_string(),
    };
    let (stem, ext) = match clean.rfind('.') {
        Some(i) if i > 0 => clean.split_at(i),
        _ => (clean.as_str(), ""),
    };
    let mut out = clean.clone();
    let mut n = 2;
    while used.iter().any(|u| u.eq_ignore_ascii_case(&out)) {
        out = format!("{stem} ({n}){ext}");
        n += 1;
    }
    used.push(out.clone());
    out
}

pub fn make_zip(files: &[(String, Vec<u8>)], password: &str) -> Result<Vec<u8>, String> {
    if password.is_empty() {
        return Err("Für die ZIP-Datei fehlt das Passwort.".into());
    }
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    let mut used = Vec::new();
    for (name, data) in files {
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(data.len() as u64 >= u32::MAX as u64)
            .with_aes_encryption(AesMode::Aes256, password);
        z.start_file(unique_name(name, &mut used), opts)
            .map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// Inhalt der ZIP: eigenes Dokument (falls Text vorhanden) und weitere Dateien.
/// `None`, wenn nichts hineinkommt.
pub fn pack(
    doc_name: &str,
    doc_text: &str,
    mut extra: Vec<(String, Vec<u8>)>,
    password: &str,
) -> Result<Option<Vec<u8>>, String> {
    if !doc_text.trim().is_empty() {
        let name = if doc_name.trim().is_empty() {
            "Zugangsdaten.txt"
        } else {
            doc_name.trim()
        };
        // Windows-Zeilenenden, damit auch der alte Editor sie richtig zeigt
        let text = doc_text.replace("\r\n", "\n").replace('\n', "\r\n");
        extra.insert(0, (name.to_string(), text.into_bytes()));
    }
    if extra.is_empty() {
        return Ok(None);
    }
    make_zip(&extra, password).map(Some)
}

/// Dateiname der ZIP im Scheintresor.
pub fn zip_file_name(name: &str) -> String {
    let n = unique_name(name, &mut Vec::new());
    let n = if name.trim().is_empty() {
        "Privat".to_string()
    } else {
        n
    };
    if n.to_ascii_lowercase().ends_with(".zip") {
        n
    } else {
        format!("{n}.zip")
    }
}
