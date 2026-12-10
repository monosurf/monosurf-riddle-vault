use rv_core::crypto::SecretKey;
use rv_core::{Header, KdfParams, SlotKind, Vault};
use rv_riddle::*;

const THES: &str = "Meer;Ozean;See\nSee;Teich;Weiher\nAuto;Wagen;Pkw;Kraftfahrzeug\nOstsee;Baltisches Meer\nHund;Köter;Vierbeiner\n";

fn imgs(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("img{i:02}.jpg")).collect()
}

fn specs(t: &Thesaurus) -> Vec<StationSpec> {
    let syn = |c: &str| question_keys(c, AnswerMode::Synonyms, t)[0].clone();
    vec![
        StationSpec {
            kind: StationKind::ImageSequence { images: imgs(12), pick: 3, ordered: true },
            hint: "Unsere drei Urlaube, der Reihe nach".into(),
            solution: Solution::ImageSequence(vec![7, 2, 9]),
        },
        StationSpec {
            kind: StationKind::Question { text: "Wo waren wir 2019?".into(), mode: AnswerMode::Exact, words: 1 },
            hint: String::new(),
            solution: Solution::Question(question_keys("Ostsee", AnswerMode::Exact, t)[0].clone()),
        },
        StationSpec {
            kind: StationKind::Question { text: "Womit sind wir gefahren?".into(), mode: AnswerMode::Synonyms, words: 1 },
            hint: String::new(),
            solution: Solution::Question(syn("Auto")),
        },
        StationSpec {
            kind: StationKind::Question { text: "Wie hieß Opa?".into(), mode: AnswerMode::Exact, words: 2 },
            hint: String::new(),
            solution: Solution::Question(question_keys("Karl Weber", AnswerMode::Exact, t)[0].clone()),
        },
        StationSpec {
            kind: StationKind::ImagePoint { image: "karte.jpg".into(), cols: 12, rows: 8 },
            hint: "Wo stand das Zelt?".into(),
            solution: Solution::ImagePoint { x: 0.52, y: 0.31 },
        },
    ]
}

fn setup() -> (Header, SecretKey, Thesaurus) {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    build(&mut h, &master, &specs(&t), BuildOptions::for_tests()).unwrap();
    (h, master, t)
}

fn good_inputs() -> Vec<Input> {
    vec![
        Input::ImageSequence(vec![7, 2, 9]),
        Input::Question("Ich glaube, wir waren damals an der Ostsee!".into()),
        Input::Question("mit unserem alten Wagen".into()),
        Input::Question("Weber, Karl".into()),
        Input::ImagePoint { x: 0.53, y: 0.30 },
    ]
}

fn try_unlock(h: &Header, t: &Thesaurus, inputs: &[Input]) -> Option<SecretKey> {
    match unlock(h, inputs, t, &mut |_, _| {}).unwrap() {
        UnlockResult::Unlocked(k) => Some(k),
        _ => None,
    }
}

#[test]
fn correct_sentences_unlock() {
    let (h, master, t) = setup();
    let k = try_unlock(&h, &t, &good_inputs()).expect("sollte entsperren");
    assert_eq!(k.as_bytes(), master.as_bytes());
}

#[test]
fn variants_are_accepted() {
    let (h, master, t) = setup();
    let mut inp = good_inputs();
    inp[1] = Input::Question("OSTSEE".into());
    inp[2] = Input::Question("Mit dem PKW natürlich".into()); // Synonym
    inp[3] = Input::Question("Er hieß Karl Weber".into()); // Reihenfolge egal, Füllwörter weg
    inp[4] = Input::ImagePoint { x: 0.499, y: 0.33 }; // knapp neben dem Feld
    assert_eq!(try_unlock(&h, &t, &inp).unwrap().as_bytes(), master.as_bytes());
}

#[test]
fn wrong_answers_fail() {
    let (h, _, t) = setup();
    let cases: Vec<(usize, Input)> = vec![
        (0, Input::ImageSequence(vec![2, 7, 9])), // falsche Reihenfolge
        (1, Input::Question("an der Nordsee".into())),
        (2, Input::Question("mit dem Fahrrad".into())),
        (3, Input::Question("Karl Meier".into())),
        (4, Input::ImagePoint { x: 0.9, y: 0.9 }),
    ];
    for (i, wrong) in cases {
        let mut inp = good_inputs();
        inp[i] = wrong;
        assert!(try_unlock(&h, &t, &inp).is_none(), "Station {i} sollte scheitern");
    }
}

#[test]
fn unordered_image_selection() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    let spec = vec![StationSpec {
        kind: StationKind::ImageSequence { images: imgs(10), pick: 3, ordered: false },
        hint: String::new(),
        solution: Solution::ImageSequence(vec![1, 5, 8]),
    }];
    build(&mut h, &master, &spec, BuildOptions::for_tests()).unwrap();
    assert!(try_unlock(&h, &t, &[Input::ImageSequence(vec![8, 1, 5])]).is_some());
    assert!(try_unlock(&h, &t, &[Input::ImageSequence(vec![8, 1, 4])]).is_none());
}

#[test]
fn public_data_contains_no_answers() {
    let (h, _, _) = setup();
    let json = serde_json::to_string(&h).unwrap().to_lowercase();
    for secret in ["ostse", "auto", "weber", "karl", "\"7,2,9\"", "pt:6"] {
        assert!(!json.contains(secret), "{secret} steht im Header");
    }
}

#[test]
fn tampered_riddle_fails() {
    let (mut h, _, t) = setup();
    h.riddle["stations"][1]["text"] = serde_json::json!("Manipulierte Frage?");
    assert!(try_unlock(&h, &t, &good_inputs()).is_none());
}

#[test]
fn too_many_combinations_reported() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    let q = |c: &str| StationSpec {
        kind: StationKind::Question { text: "?".into(), mode: AnswerMode::Exact, words: 2 },
        hint: String::new(),
        solution: Solution::Question(question_keys(c, AnswerMode::Exact, &t)[0].clone()),
    };
    let opts = BuildOptions { tag_bits_question: 0, max_combinations: 50, ..BuildOptions::for_tests() };
    build(&mut h, &master, &[q("a b"), q("c d")], opts).unwrap();
    let long = Input::Question("eins zwei drei vier fünf sechs sieben acht".into());
    let r = unlock(&h, &[long.clone(), long], &t, &mut |_, _| {}).unwrap();
    assert!(matches!(r, UnlockResult::TooManyCombinations { .. }));
}

#[test]
fn full_vault_roundtrip_with_riddle_and_recovery() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("vault");
    let t = Thesaurus::from_text(THES);
    let (mut v, code) = Vault::create_with_recovery(&dir, KdfParams::TEST).unwrap();
    v.write_bytes("/brief.txt", b"Hallo aus dem Tresor").unwrap();
    v.update_header(|h, m| build(h, m, &specs(&t), BuildOptions::for_tests()).map_err(|e| match e {
        RiddleError::Crypto(e) => e,
        RiddleError::Invalid(s) => rv_core::Error::Format(s),
    }))
    .unwrap();
    drop(v);

    let h = Header::load(&dir).unwrap();
    assert!(h.has_slot(SlotKind::Riddle) && h.has_slot(SlotKind::Recovery));
    let master = try_unlock(&h, &t, &good_inputs()).unwrap();
    let v = Vault::open(&dir, h, master).unwrap();
    assert_eq!(v.read_bytes("/brief.txt").unwrap(), b"Hallo aus dem Tresor");
    assert!(Vault::open_with_recovery(&dir, &code).is_ok());
}

#[test]
fn strength_estimate_is_plausible() {
    let t = Thesaurus::from_text(THES);
    let kinds: Vec<StationKind> = specs(&t).into_iter().map(|s| s.kind).collect();
    let s = estimate_strength(&kinds, 14.0);
    // 12*11*10 ≈ 10.4 Bit, 14 + 12.5 + 28 Bit Fragen, 12*8 Felder ≈ 5.6 Bit
    assert!(s.total_bits > 65.0 && s.total_bits < 75.0, "{}", s.total_bits);
}

/// Realistische Parameter messen: `cargo test --release -p rv-riddle -- --ignored --nocapture`
#[test]
#[ignore]
fn timing_with_default_params() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    let start = std::time::Instant::now();
    build(&mut h, &master, &specs(&t), BuildOptions::default()).unwrap();
    eprintln!("Erstellen: {:.2?}", start.elapsed());
    let start = std::time::Instant::now();
    let mut combos = 0;
    let r = unlock(&h, &good_inputs(), &t, &mut |_, n| combos = n).unwrap();
    assert!(matches!(r, UnlockResult::Unlocked(_)));
    eprintln!("Entsperren: {:.2?} ({combos} Kombinationen)", start.elapsed());
}

#[test]
fn answer_test_helper() {
    let t = Thesaurus::from_text(THES);
    let kind = StationKind::Question { text: "?".into(), mode: AnswerMode::Synonyms, words: 1 };
    let key = question_keys("Auto", AnswerMode::Synonyms, &t)[0].clone();
    assert!(answer_would_match(&kind, &key, "mit dem Wagen", &t));
    assert!(!answer_would_match(&kind, &key, "mit dem Zug", &t));
}

/// Prüft den echten OpenThesaurus, falls vorhanden.
#[test]
fn real_thesaurus_if_present() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../rv-app/resources/thesaurus.txt");
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let start = std::time::Instant::now();
    let t = Thesaurus::from_text(&text);
    eprintln!("{} Gruppen in {:.0?}", t.len(), start.elapsed());
    let kind = StationKind::Question { text: "?".into(), mode: AnswerMode::Synonyms, words: 1 };
    let auto = t.synsets_for("Auto");
    assert!(!auto.is_empty());
    let key = &auto[0].key;
    assert!(answer_would_match(&kind, key, "mit dem Automobil", &t));
    assert!(answer_would_match(&kind, key, "mit dem Kraftwagen", &t));
    for w in ["Meer", "Hund", "Hochzeit", "Urlaub"] {
        eprintln!("{w}: {:?}", t.synsets_for(w).iter().map(|s| s.members.iter().take(5).cloned().collect::<Vec<_>>()).collect::<Vec<_>>());
    }
}
