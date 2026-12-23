//! Deutsche Text-Normalisierung: aus einem frei formulierten Satz die
//! inhaltstragenden Wörter in einer kanonischen Form gewinnen.
//!
//! "Ich glaube, wir waren damals an der Ostsee!" → ["glaub", "damal", "ostse"] usw.
//! Gleiche Wortstämme ergeben gleiche Schlüssel: "Hunde", "Hund", "Hundes" → "hund".

use rust_stemmers::{Algorithm, Stemmer};
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

fn stemmer() -> &'static Stemmer {
    static S: OnceLock<Stemmer> = OnceLock::new();
    S.get_or_init(|| Stemmer::create(Algorithm::German))
}

/// Häufige deutsche Füllwörter. Bewusst ohne Wörter, die selbst Antworten sein könnten
/// (z. B. Zahlen, Farben, "Meer").
const STOPWORDS: &[&str] = &[
    "aber",
    "alle",
    "allem",
    "allen",
    "aller",
    "alles",
    "also",
    "am",
    "an",
    "ander",
    "andere",
    "anderen",
    "als",
    "auch",
    "auf",
    "aus",
    "bei",
    "beim",
    "bin",
    "bis",
    "bist",
    "da",
    "dabei",
    "damals",
    "damit",
    "dann",
    "das",
    "dass",
    "dein",
    "deine",
    "deinem",
    "deinen",
    "deiner",
    "dem",
    "den",
    "denn",
    "der",
    "des",
    "dich",
    "die",
    "dies",
    "diese",
    "diesem",
    "diesen",
    "dieser",
    "dieses",
    "dir",
    "doch",
    "dort",
    "du",
    "durch",
    "ein",
    "eine",
    "einem",
    "einen",
    "einer",
    "eines",
    "einfach",
    "er",
    "es",
    "etwa",
    "etwas",
    "euch",
    "euer",
    "eure",
    "für",
    "gab",
    "gibt",
    "ganz",
    "gewesen",
    "glaub",
    "glaube",
    "glaubst",
    "hab",
    "habe",
    "haben",
    "hat",
    "hatte",
    "hatten",
    "heißt",
    "hieß",
    "hier",
    "hin",
    "ich",
    "ihm",
    "ihn",
    "ihnen",
    "ihr",
    "ihre",
    "ihrem",
    "ihren",
    "ihrer",
    "im",
    "immer",
    "in",
    "ins",
    "ist",
    "ja",
    "jetzt",
    "kann",
    "kein",
    "keine",
    "man",
    "mal",
    "mein",
    "meine",
    "meinem",
    "meinen",
    "meiner",
    "meines",
    "mich",
    "mir",
    "mit",
    "na",
    "nach",
    "nein",
    "nicht",
    "noch",
    "nun",
    "nur",
    "ob",
    "oder",
    "ohne",
    "sehr",
    "sein",
    "seine",
    "seinem",
    "seinen",
    "seiner",
    "sich",
    "sie",
    "sind",
    "so",
    "sowas",
    "über",
    "um",
    "und",
    "uns",
    "unser",
    "unsere",
    "unserem",
    "unseren",
    "unserer",
    "unter",
    "vielleicht",
    "vom",
    "von",
    "vor",
    "war",
    "waren",
    "warst",
    "was",
    "weil",
    "weiß",
    "wenn",
    "wer",
    "werden",
    "wie",
    "wieder",
    "wir",
    "wird",
    "wo",
    "wohl",
    "würde",
    "zu",
    "zum",
    "zur",
    "zwar",
    "genau",
    "eigentlich",
    "irgendwie",
    "irgendwo",
    "natürlich",
    "klar",
    "denke",
    "denk",
    "meinst",
    "meint",
    "heißen",
    "hießen",
    "genannt",
    "namens",
    "name",
    "lautet",
    "lautete",
];

/// Zahlwörter → Ziffern, damit "drei" und "3" gleich sind.
const NUMBERS: &[(&str, &str)] = &[
    ("null", "0"),
    ("eins", "1"),
    ("einen", "1"),
    ("zwei", "2"),
    ("drei", "3"),
    ("vier", "4"),
    ("fünf", "5"),
    ("sechs", "6"),
    ("sieben", "7"),
    ("acht", "8"),
    ("neun", "9"),
    ("zehn", "10"),
    ("elf", "11"),
    ("zwölf", "12"),
    ("zwanzig", "20"),
    ("dreißig", "30"),
    ("hundert", "100"),
    ("tausend", "1000"),
];

/// Kleinschreibung, Unicode-NFC, ß→ss; Umlaute bleiben vorerst erhalten (der Stemmer kennt sie).
fn fold(word: &str) -> String {
    word.nfc()
        .collect::<String>()
        .to_lowercase()
        .replace('ß', "ss")
}

/// Umlaute ersetzen (für Eingaben ohne Umlaut-Tastatur: "Muenchen" == "München").
fn ascii_umlauts(s: &str) -> String {
    s.replace("ae", "a")
        .replace("oe", "o")
        .replace("ue", "u")
        .replace('ä', "a")
        .replace('ö', "o")
        .replace('ü', "u")
}

fn is_stopword(w: &str) -> bool {
    let w2 = w.replace("ss", "ß");
    STOPWORDS.contains(&w) || STOPWORDS.contains(&w2.as_str())
}

/// Zerlegt Text in Wörter (Buchstaben/Ziffern), ohne Normalisierung.
pub fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_string())
        .collect()
}

/// Kanonische Form eines einzelnen Wortes: gefaltet, gestemmt, Umlaute vereinheitlicht.
pub fn canonical(word: &str) -> String {
    let f = fold(word);
    if let Some((_, d)) = NUMBERS.iter().find(|(w, _)| *w == f) {
        return d.to_string();
    }
    if f.chars().all(|c| c.is_ascii_digit()) {
        let t = f.trim_start_matches('0');
        return if t.is_empty() {
            "0".into()
        } else {
            t.to_string()
        };
    }
    let mut stem = ascii_umlauts(&stemmer().stem(&f));
    // Ergänzungen zum Snowball-Stemmer: Plural-s ("Autos") und "-seen" ("Seen").
    if stem.ends_with("een") || (stem.ends_with('s') && stem.chars().count() >= 4) {
        stem.pop();
    }
    stem
}

/// Kanonische Form eines Begriffs aus mehreren Wörtern ("Max Mustermann"):
/// Füllwörter weg, Stämme sortiert, mit Leerzeichen verbunden.
/// Besteht der Begriff nur aus Füllwörtern ("ja", "ich"), zählen diese.
pub fn canonical_phrase(phrase: &str) -> String {
    let mut parts: Vec<String> = content_words(phrase);
    parts.sort();
    parts.dedup();
    parts.join(" ")
}

/// Inhaltswörter eines Satzes in kanonischer Form, Reihenfolge wie im Satz, ohne Duplikate.
/// Enthält der Text nur Füllwörter (z. B. „ja“, „nein“, „ich“), werden diese genommen –
/// sonst könnte eine solche Antwort nie passen.
pub fn content_words(text: &str) -> Vec<String> {
    let w = content_words_filtered(text, true);
    if w.is_empty() {
        content_words_filtered(text, false)
    } else {
        w
    }
}

fn content_words_filtered(text: &str, skip_stopwords: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tokenize(text) {
        let f = fold(&t);
        if skip_stopwords && is_stopword(&f) {
            continue;
        }
        let c = canonical(&t);
        if c.is_empty() || out.contains(&c) {
            continue;
        }
        out.push(c);
    }
    out
}

/// Inhaltswörter in ihrer ursprünglichen Schreibweise (für die Anzeige als Chips).
/// Wie bei [`content_words`]: nur Füllwörter → die Füllwörter.
pub fn content_tokens(text: &str) -> Vec<String> {
    let w = content_tokens_filtered(text, true);
    if w.is_empty() {
        content_tokens_filtered(text, false)
    } else {
        w
    }
}

/// Inhaltswörter genau wie geschrieben (Groß-/Kleinschreibung zählt), ohne Duplikate.
/// Für Fragen mit „Groß-/Kleinschreibung beachten“.
pub fn case_words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in content_tokens(text) {
        let t: String = t.nfc().collect();
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Schlüssel-Form für Groß-/Kleinschreibung: Wörter wie geschrieben, sortiert.
pub fn case_phrase(phrase: &str) -> String {
    let mut parts = case_words(phrase);
    parts.sort();
    parts.join(" ")
}

fn content_tokens_filtered(text: &str, skip_stopwords: bool) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for t in tokenize(text) {
        if skip_stopwords && is_stopword(&fold(&t)) {
            continue;
        }
        let c = canonical(&t);
        if c.is_empty() || seen.contains(&c) {
            continue;
        }
        seen.push(c);
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_collapse() {
        assert_eq!(canonical("Hunde"), canonical("Hund"));
        assert_eq!(canonical("HUNDES"), canonical("hund"));
        assert_eq!(canonical("Straße"), canonical("Strasse"));
        assert_eq!(canonical("München"), canonical("Muenchen"));
        assert_eq!(canonical("drei"), canonical("3"));
        assert_eq!(canonical("Autos"), canonical("Auto"));
        assert_eq!(canonical("Seen"), canonical("See"));
        assert_eq!(canonical("Häuser"), canonical("Haus"));
        assert_eq!(canonical("007"), "7");
    }

    #[test]
    fn sentence_to_content_words() {
        let w = content_words("Ich glaube, wir waren damals an der Ostsee!");
        assert_eq!(w, vec![canonical("Ostsee")]);
        let w = content_words("Unser Hund hieß Bello.");
        assert_eq!(w, vec![canonical("Hund"), canonical("Bello")]);
    }

    #[test]
    fn phrase_order_free() {
        assert_eq!(
            canonical_phrase("Max Mustermann"),
            canonical_phrase("mustermann, max")
        );
    }
}
