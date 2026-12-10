//! Offline-Thesaurus (Format der OpenThesaurus-Textversion, LGPL).
//!
//! Jede Zeile ist eine Synonymgruppe: `Meer;See;Ozean (ugs.)`. Kommentare beginnen mit `#`.
//! Ein Wort kann in mehreren Gruppen stehen (Mehrdeutigkeit, z. B. "See").
//! Der Schlüssel einer Gruppe ist der alphabetisch kleinste kanonische Stamm ihrer Mitglieder,
//! damit er unabhängig von der Zeilennummer stabil bleibt.

use crate::normalize::{canonical_phrase, content_words};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Synset {
    pub key: String,
    /// Anzeigeformen der Mitglieder (für den Ersteller-Assistenten)
    pub members: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Thesaurus {
    synsets: Vec<Synset>,
    by_canonical: HashMap<String, Vec<usize>>,
}

fn strip_annotations(term: &str) -> String {
    // "(ugs.)", "[Fachsprache]" usw. entfernen
    let mut out = String::new();
    let mut depth = 0i32;
    for c in term.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Thesaurus {
    pub fn from_text(text: &str) -> Thesaurus {
        let mut t = Thesaurus::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut members = Vec::new();
            let mut canon = Vec::new();
            for term in line.split(';') {
                let term = strip_annotations(term);
                if term.is_empty() {
                    continue;
                }
                // Nur Begriffe mit höchstens zwei Inhaltswörtern sind als Antwort sinnvoll.
                let words = content_words(&term);
                if words.is_empty() || words.len() > 2 {
                    continue;
                }
                let c = canonical_phrase(&term);
                if !canon.contains(&c) {
                    canon.push(c);
                    members.push(term);
                }
            }
            if canon.len() < 2 {
                continue;
            }
            let key = format!("syn:{}", canon.iter().min().unwrap());
            let idx = t.synsets.len();
            for c in canon {
                let v = t.by_canonical.entry(c).or_default();
                if !v.contains(&idx) {
                    v.push(idx);
                }
            }
            t.synsets.push(Synset { key, members });
        }
        t
    }

    pub fn len(&self) -> usize {
        self.synsets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.synsets.is_empty()
    }

    /// Alle Synonymgruppen, in denen ein Begriff (beliebige Form) vorkommt.
    pub fn synsets_for(&self, term: &str) -> Vec<&Synset> {
        self.synsets_for_canonical(&canonical_phrase(term))
    }

    pub fn synsets_for_canonical(&self, canonical: &str) -> Vec<&Synset> {
        self.by_canonical
            .get(canonical)
            .map(|v| v.iter().map(|&i| &self.synsets[i]).collect())
            .unwrap_or_default()
    }

    /// Schlüssel aller Gruppen eines kanonischen Begriffs (ohne Duplikate).
    pub fn keys_for_canonical(&self, canonical: &str) -> Vec<String> {
        let mut keys: Vec<String> = self
            .synsets_for_canonical(canonical)
            .into_iter()
            .map(|s| s.key.clone())
            .collect();
        keys.dedup();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Test\nMeer;See;Ozean (gehoben)\nSee;Teich;Weiher\nAuto;Wagen;Pkw;Kraftfahrzeug\nOstsee;Baltisches Meer\n";

    #[test]
    fn lookup_and_ambiguity() {
        let t = Thesaurus::from_text(SAMPLE);
        assert_eq!(t.len(), 4);
        assert_eq!(t.synsets_for("Ozean").len(), 1);
        assert_eq!(t.synsets_for("See").len(), 2);
        assert_eq!(
            t.synsets_for("Ozeane").len(),
            1,
            "Pluralform findet dieselbe Gruppe"
        );
        assert_eq!(t.synsets_for("Pkw")[0].key, t.synsets_for("Autos")[0].key);
        assert_eq!(
            t.synsets_for("baltisches Meer")[0].key,
            t.synsets_for("Ostsee")[0].key
        );
    }
}
