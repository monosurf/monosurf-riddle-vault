//! Versuchszähler für das Rätsel.
//!
//! Der Zähler liegt unverschlüsselt in `vault/attempts.json`. Er schützt nur gegen
//! Gelegenheits-Rater: Wer den Stick vorher kopiert, umgeht ihn. Die Richtlinie selbst
//! steht in den öffentlichen Rätseldaten und ist damit an den Rätsel-Slot gebunden
//! (Ändern der Richtlinie macht das Rätsel unlösbar).

use crate::riddle::{public_of, AttemptPolicy, OnExhausted};
use rv_core::{Header, SlotKind};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const ATTEMPTS_FILE: &str = "attempts.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Counter {
    used: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AttemptState {
    /// Kein Limit.
    Unlimited,
    /// Noch `left` Versuche (inklusive des nächsten).
    Remaining { left: u32, max: u32 },
    /// Limit erreicht, Rätsel gesperrt (Notfall-Code nötig).
    Locked,
    /// Rätsel-Schlüssel wurde gelöscht.
    Wiped,
}

fn read(dir: &Path) -> Counter {
    std::fs::read(dir.join(ATTEMPTS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write(dir: &Path, c: &Counter) -> std::io::Result<()> {
    let tmp = dir.join(format!("{ATTEMPTS_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(c).unwrap_or_default())?;
    std::fs::rename(tmp, dir.join(ATTEMPTS_FILE))
}

fn policy(header: &Header) -> Option<AttemptPolicy> {
    public_of(header).ok().and_then(|p| p.attempts)
}

pub fn state(dir: &Path, header: &Header) -> AttemptState {
    if !header.has_slot(SlotKind::Riddle) {
        return AttemptState::Wiped;
    }
    match policy(header) {
        None => AttemptState::Unlimited,
        Some(p) => {
            let used = read(dir).used;
            if used >= p.max {
                AttemptState::Locked
            } else {
                AttemptState::Remaining {
                    left: p.max - used,
                    max: p.max,
                }
            }
        }
    }
}

/// Vor einem Versuch aufrufen: zählt den Versuch (auch wenn das Programm abstürzt).
/// Gibt `false` zurück, wenn kein Versuch mehr erlaubt ist.
pub fn begin(dir: &Path, header: &Header) -> std::io::Result<bool> {
    match state(dir, header) {
        AttemptState::Unlimited => Ok(true),
        AttemptState::Locked | AttemptState::Wiped => Ok(false),
        AttemptState::Remaining { .. } => {
            let mut c = read(dir);
            c.used += 1;
            write(dir, &c)?;
            Ok(true)
        }
    }
}

/// Nach einem Fehlversuch: bei erschöpftem Limit und Richtlinie `Wipe` den Rätsel-Slot löschen.
/// Gibt den neuen Zustand zurück.
pub fn after_failure(dir: &Path, header: &mut Header) -> rv_core::Result<AttemptState> {
    if let (Some(p), AttemptState::Locked) = (policy(header), state(dir, header)) {
        if p.on_exhausted == OnExhausted::Wipe {
            header.slots.retain(|s| s.kind != SlotKind::Riddle);
            header.save(dir)?;
            return Ok(AttemptState::Wiped);
        }
    }
    Ok(state(dir, header))
}

/// Nach Erfolg (Rätsel oder Notfall-Code): Zähler zurücksetzen.
pub fn reset(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(ATTEMPTS_FILE));
}
