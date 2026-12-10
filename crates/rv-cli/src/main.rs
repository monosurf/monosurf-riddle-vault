//! `rv` – Entwickler-Kommandozeile für riddle-vault (Meilenstein 1).
//! Die eigentliche Anwendung bekommt später eine grafische Oberfläche.
//!
//! Der Notfall-Code wird aus der Umgebungsvariable `RV_CODE` gelesen.

use anyhow::{Context, Result, bail};
use rv_core::{EntryKind, KdfParams, RecoveryCode, Vault};
use std::path::{Path, PathBuf};
use std::time::Instant;

const USAGE: &str = "\
rv – riddle-vault Kommandozeile

  rv init  <tresor>                     neuen Tresor anlegen, Notfall-Code ausgeben
  rv ls    <tresor> [pfad]              Inhalt auflisten
  rv add   <tresor> <quelle> [ziel]     Datei/Ordner vom PC hinzufügen
  rv get   <tresor> <pfad> <ziel>       Datei/Ordner auf den PC exportieren
  rv mkdir <tresor> <pfad>              Ordner anlegen
  rv mv    <tresor> <von> <nach>        umbenennen/verschieben
  rv rm    <tresor> <pfad>              löschen
  rv bench [MiB] [t] [p]                Dauer einer Argon2id-Berechnung messen

Für alle Befehle außer init/bench muss RV_CODE den Notfall-Code enthalten.";

fn main() {
    if let Err(e) = run() {
        eprintln!("Fehler: {e:#}");
        std::process::exit(1);
    }
}

fn open(dir: &Path) -> Result<Vault> {
    let code = std::env::var("RV_CODE").context("RV_CODE ist nicht gesetzt")?;
    let code = RecoveryCode::parse(&code).context("Notfall-Code ungültig")?;
    Vault::open_with_recovery(dir, &code).context("Tresor konnte nicht geöffnet werden")
}

fn human(n: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", units[u])
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = |i: usize| -> Result<&str> {
        args.get(i)
            .map(|s| s.as_str())
            .with_context(|| format!("Argument fehlt\n\n{USAGE}"))
    };
    match args.first().map(|s| s.as_str()) {
        Some("init") => {
            let dir = PathBuf::from(a(1)?);
            let (_v, code) = Vault::create_with_recovery(&dir, KdfParams::RECOVERY)?;
            println!("Tresor angelegt: {}", dir.display());
            println!(
                "Notfall-Code (aufschreiben, wird nicht gespeichert):\n\n    {}\n",
                code.to_display()
            );
        }
        Some("ls") => {
            let v = open(Path::new(a(1)?))?;
            let p = args.get(2).map(|s| s.as_str()).unwrap_or("/");
            for (name, e) in v.list(p)? {
                match e.kind {
                    EntryKind::Dir => println!("{:>10}  {name}/", "<DIR>"),
                    EntryKind::File => println!("{:>10}  {name}", human(e.size)),
                }
            }
            println!("Gesamt: {}", human(v.total_size()));
        }
        Some("add") => {
            let mut v = open(Path::new(a(1)?))?;
            let src = PathBuf::from(a(2)?);
            let name = src
                .file_name()
                .context("Quelle ohne Namen")?
                .to_string_lossy()
                .to_string();
            let dest = args.get(3).cloned().unwrap_or(format!("/{name}"));
            let t = Instant::now();
            let mut last = 0;
            if src.is_dir() {
                v.add_dir(&src, &dest, &mut |n| last = n)?;
            } else {
                v.add_file(&src, &dest, &mut |n| last = n)?;
            }
            println!(
                "{} hinzugefügt nach {dest} ({:.1?})",
                human(last),
                t.elapsed()
            );
        }
        Some("get") => {
            let v = open(Path::new(a(1)?))?;
            let p = a(2)?;
            let dest = PathBuf::from(a(3)?);
            if v.stat(p)?.kind == EntryKind::Dir {
                v.export_dir(p, &dest, &mut |_| {})?;
            } else {
                v.export_file(p, &dest, &mut |_| {})?;
            }
            println!("exportiert nach {}", dest.display());
        }
        Some("mkdir") => open(Path::new(a(1)?))?.mkdir(a(2)?)?,
        Some("mv") => open(Path::new(a(1)?))?.rename(a(2)?, a(3)?)?,
        Some("rm") => open(Path::new(a(1)?))?.remove(a(2)?)?,
        Some("bench") => {
            let mib: u32 = args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(256);
            let t: u32 = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(3);
            let p: u32 = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(4);
            let start = Instant::now();
            rv_core::crypto::argon2id(b"bench", b"0123456789abcdef", mib * 1024, t, p)?;
            println!("Argon2id m={mib} MiB t={t} p={p}: {:.2?}", start.elapsed());
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}
