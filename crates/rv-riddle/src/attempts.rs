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

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Counter {
    pub used: u32,
}

impl Counter {
    /// Aus dem Inhalt von `attempts.json` (fehlend oder kaputt = 0).
    pub fn from_bytes(b: Option<&[u8]>) -> Counter {
        b.and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or_default()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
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
    state_of(&read(dir), header)
}

/// Zustand für einen bereits gelesenen Zähler (ohne Dateizugriff).
pub fn state_of(counter: &Counter, header: &Header) -> AttemptState {
    if !header.has_slot(SlotKind::Riddle) {
        return AttemptState::Wiped;
    }
    match policy(header) {
        None => AttemptState::Unlimited,
        Some(p) => {
            let used = counter.used;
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
    let (st, changed) = after_failure_of(&read(dir), header);
    if changed {
        header.save(dir)?;
    }
    Ok(st)
}

/// Wie [`after_failure`] ohne Dateizugriff. `true` = Header geändert, muss gespeichert werden.
pub fn after_failure_of(counter: &Counter, header: &mut Header) -> (AttemptState, bool) {
    if let (Some(p), AttemptState::Locked) = (policy(header), state_of(counter, header)) {
        if p.on_exhausted == OnExhausted::Wipe {
            header.slots.retain(|s| s.kind != SlotKind::Riddle);
            return (AttemptState::Wiped, true);
        }
    }
    (state_of(counter, header), false)
}

/// Nach Erfolg (Rätsel oder Notfall-Code): Zähler zurücksetzen.
pub fn reset(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(ATTEMPTS_FILE));
}
