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
            kind: StationKind::ImageSequence {
                images: imgs(12),
                pick: 3,
                ordered: true,
            },
            hint: "Unsere drei Urlaube, der Reihe nach".into(),
            solution: Solution::ImageSequence(vec![7, 2, 9]),
        },
        StationSpec {
            kind: StationKind::Question {
                text: "Wo waren wir 2019?".into(),
                mode: AnswerMode::Exact,
                words: 1,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![
                question_keys("Ostsee", AnswerMode::Exact, t)[0].clone()
            ]),
        },
        StationSpec {
            kind: StationKind::Question {
                text: "Womit sind wir gefahren?".into(),
                mode: AnswerMode::Synonyms,
                words: 1,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![syn("Auto")]),
        },
        StationSpec {
            kind: StationKind::Question {
                text: "Wie hieß Opa?".into(),
                mode: AnswerMode::Exact,
                words: 2,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![question_keys("Karl Weber", AnswerMode::Exact, t)
                [0]
            .clone()]),
        },
        StationSpec {
            kind: StationKind::ImagePoint {
                image: "karte.jpg".into(),
                cols: 12,
                rows: 8,
            },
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
    assert_eq!(
        try_unlock(&h, &t, &inp).unwrap().as_bytes(),
        master.as_bytes()
    );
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
        assert!(
            try_unlock(&h, &t, &inp).is_none(),
            "Station {i} sollte scheitern"
        );
    }
}

#[test]
fn unordered_image_selection() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    let spec = vec![StationSpec {
        kind: StationKind::ImageSequence {
            images: imgs(10),
            pick: 3,
            ordered: false,
        },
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
        kind: StationKind::Question {
            text: "?".into(),
            mode: AnswerMode::Exact,
            words: 2,
            sizes: vec![],
            case: false,
        },
        hint: String::new(),
        solution: Solution::Question(vec![question_keys(c, AnswerMode::Exact, &t)[0].clone()]),
    };
    let opts = BuildOptions {
        tag_bits_question: 0,
        max_combinations: 50,
        ..BuildOptions::for_tests()
    };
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
    v.write_bytes("/brief.txt", b"Hallo aus dem Tresor")
        .unwrap();
    v.update_header(|h, m| {
        build(h, m, &specs(&t), BuildOptions::for_tests()).map_err(|e| match e {
            RiddleError::Crypto(e) => e,
            RiddleError::Invalid(s) => rv_core::Error::Format(s),
        })
    })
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
    let s = estimate_strength(&kinds, &[1; 5], 14.0);
    // 12*11*10 ≈ 10.4 Bit, 14 + 12.5 + 28 Bit Fragen, 12*8 Felder ≈ 5.6 Bit
    assert!(
        s.total_bits > 65.0 && s.total_bits < 75.0,
        "{}",
        s.total_bits
    );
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
    eprintln!(
        "Entsperren: {:.2?} ({combos} Kombinationen)",
        start.elapsed()
    );
}

#[test]
fn answer_test_helper() {
    let t = Thesaurus::from_text(THES);
    let kind = StationKind::Question {
        text: "?".into(),
        mode: AnswerMode::Synonyms,
        words: 1,
        sizes: vec![],
        case: false,
    };
    let key = question_keys("Auto", AnswerMode::Synonyms, &t)[0].clone();
    assert!(answer_would_match(
        &kind,
        &[key.clone()],
        "mit dem Wagen",
        &t
    ));
    assert!(!answer_would_match(&kind, &[key], "mit dem Zug", &t));
}

/// Prüft den echten OpenThesaurus, falls vorhanden.
#[test]
fn real_thesaurus_if_present() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rv-app/resources/thesaurus.txt"
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let start = std::time::Instant::now();
    let t = Thesaurus::from_text(&text);
    eprintln!("{} Gruppen in {:.0?}", t.len(), start.elapsed());
    let kind = StationKind::Question {
        text: "?".into(),
        mode: AnswerMode::Synonyms,
        words: 1,
        sizes: vec![],
        case: false,
    };
    let auto = t.synsets_for("Auto");
    assert!(!auto.is_empty());
    let key = &auto[0].key;
    assert!(answer_would_match(
        &kind,
        &[key.clone()],
        "mit dem Automobil",
        &t
    ));
    assert!(answer_would_match(
        &kind,
        &[key.clone()],
        "mit dem Kraftwagen",
        &t
    ));
    for w in ["Meer", "Hund", "Hochzeit", "Urlaub"] {
        eprintln!(
            "{w}: {:?}",
            t.synsets_for(w)
                .iter()
                .map(|s| s.members.iter().take(5).cloned().collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn multiple_answers_and_three_words() {
    let t = Thesaurus::from_text(THES);
    let ex = |c: &str| question_keys(c, AnswerMode::Exact, &t)[0].clone();
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![
        StationSpec {
            kind: StationKind::Question {
                text: "Wo waren wir?".into(),
                mode: AnswerMode::Exact,
                words: 1,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![ex("Ostsee"), ex("Rügen"), ex("Binz")]),
        },
        StationSpec {
            kind: StationKind::Question {
                text: "Wer war dabei?".into(),
                mode: AnswerMode::Exact,
                words: 3,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![ex("Anna Karl Weber")]),
        },
    ];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    for ans in ["auf Rügen", "in Binz natürlich", "Ostsee"] {
        let inp = [
            Input::Question(ans.into()),
            Input::Question("Karl, Anna und Weber".into()),
        ];
        assert!(try_unlock(&h, &t, &inp).is_some(), "{ans}");
    }
    let inp = [
        Input::Question("Sylt".into()),
        Input::Question("Karl, Anna und Weber".into()),
    ];
    assert!(try_unlock(&h, &t, &inp).is_none());
    let inp = [
        Input::Question("Binz".into()),
        Input::Question("Karl und Anna".into()),
    ];
    assert!(try_unlock(&h, &t, &inp).is_none());

    let kinds: Vec<StationKind> = specs.iter().map(|s| s.kind.clone()).collect();
    let st = estimate_strength(&kinds, &[3, 1], 14.0);
    assert_eq!(st.per_station[0], 1.0);
}

fn limited(
    on: OnExhausted,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    Thesaurus,
    RecoveryCode,
) {
    let t = Thesaurus::from_text(THES);
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("vault");
    let (mut v, code) = Vault::create_with_recovery(&dir, KdfParams::TEST).unwrap();
    let opts = BuildOptions {
        attempts: Some(AttemptPolicy {
            max: 2,
            on_exhausted: on,
        }),
        ..BuildOptions::for_tests()
    };
    v.update_header(|h, m| {
        build(h, m, &specs(&t), opts).map_err(|e| rv_core::Error::Format(e.to_string()))
    })
    .unwrap();
    (d, dir, t, code)
}

fn wrong_inputs() -> Vec<Input> {
    let mut i = good_inputs();
    i[1] = Input::Question("Nordsee".into());
    i
}

use rv_core::RecoveryCode;
use rv_riddle::attempts::{self, AttemptState};

#[test]
fn attempt_limit_wipe() {
    let (_d, dir, t, code) = limited(OnExhausted::Wipe);
    for expected_left in [2, 1] {
        let mut h = Header::load(&dir).unwrap();
        assert_eq!(
            attempts::state(&dir, &h),
            AttemptState::Remaining {
                left: expected_left,
                max: 2
            }
        );
        assert!(attempts::begin(&dir, &h).unwrap());
        assert!(try_unlock(&h, &t, &wrong_inputs()).is_none());
        attempts::after_failure(&dir, &mut h).unwrap();
    }
    let h = Header::load(&dir).unwrap();
    assert_eq!(attempts::state(&dir, &h), AttemptState::Wiped);
    assert!(!h.has_slot(SlotKind::Riddle));
    assert!(!attempts::begin(&dir, &h).unwrap());
    // Auch die richtige Lösung hilft jetzt nicht mehr – nur der Notfall-Code.
    assert!(
        unlock(&h, &good_inputs(), &t, &mut |_, _| {}).is_err()
            || try_unlock(&h, &t, &good_inputs()).is_none()
    );
    assert!(Vault::open_with_recovery(&dir, &code).is_ok());
}

#[test]
fn attempt_limit_lock_and_reset() {
    let (_d, dir, t, _code) = limited(OnExhausted::Lock);
    let mut h = Header::load(&dir).unwrap();
    for _ in 0..2 {
        assert!(attempts::begin(&dir, &h).unwrap());
        attempts::after_failure(&dir, &mut h).unwrap();
    }
    assert_eq!(attempts::state(&dir, &h), AttemptState::Locked);
    assert!(!attempts::begin(&dir, &h).unwrap());
    attempts::reset(&dir);
    assert!(attempts::begin(&dir, &h).unwrap());
    assert!(try_unlock(&h, &t, &good_inputs()).is_some());
}

#[test]
fn success_resets_counter() {
    let (_d, dir, t, _c) = limited(OnExhausted::Lock);
    let mut h = Header::load(&dir).unwrap();
    attempts::begin(&dir, &h).unwrap();
    attempts::after_failure(&dir, &mut h).unwrap();
    attempts::begin(&dir, &h).unwrap();
    assert!(try_unlock(&h, &t, &good_inputs()).is_some());
    attempts::reset(&dir);
    assert_eq!(
        attempts::state(&dir, &h),
        AttemptState::Remaining { left: 2, max: 2 }
    );
}

#[test]
fn levels_unlock_step_by_step() {
    let t = Thesaurus::from_text(THES);
    let all = specs(&t); // 5 Stationen
    let ends = [2usize, 4, 5];
    let masters: Vec<SecretKey> = (0..3).map(|_| SecretKey::random()).collect();
    let mut headers: Vec<Header> = (0..3).map(|_| Header::new()).collect();
    build_levels(
        &mut headers,
        &masters,
        &all,
        &ends,
        BuildOptions::for_tests(),
    )
    .unwrap();
    let good = good_inputs();
    let noop = &mut |_: usize, _: usize| {};

    // Ebene 1 mit Stationen 0..2
    let r = unlock_level(&headers[0], 0, &[], &good[0..2], &t, noop, &mut || true).unwrap();
    let LevelResult::Unlocked { master, secrets } = r else {
        panic!("Ebene 1")
    };
    assert_eq!(master.as_bytes(), masters[0].as_bytes());
    assert_eq!(secrets.len(), 2);

    // Ebene 2 nur mit den neuen Eingaben
    let r = unlock_level(&headers[1], 1, &secrets, &good[2..4], &t, noop, &mut || {
        true
    })
    .unwrap();
    let LevelResult::Unlocked { master, secrets } = r else {
        panic!("Ebene 2")
    };
    assert_eq!(master.as_bytes(), masters[1].as_bytes());

    // Falsche Eingabe für Ebene 3
    let wrong = [Input::ImagePoint { x: 0.95, y: 0.95 }];
    assert!(matches!(
        unlock_level(&headers[2], 2, &secrets, &wrong, &t, noop, &mut || true).unwrap(),
        LevelResult::Failed { .. }
    ));
    let r = unlock_level(&headers[2], 2, &secrets, &good[4..5], &t, noop, &mut || {
        true
    })
    .unwrap();
    assert!(matches!(r, LevelResult::Unlocked { .. }));

    // Ebene 2 lässt sich nicht ohne Ebene-1-Stationen öffnen
    let fake: Vec<SecretKey> = (0..2).map(|_| SecretKey::random()).collect();
    assert!(matches!(
        unlock_level(&headers[1], 1, &fake, &good[2..4], &t, noop, &mut || true).unwrap(),
        LevelResult::Failed { .. }
    ));

    // Alles auf einmal (oberste Ebene) geht auch
    assert!(try_unlock(&headers[2], &t, &good).is_some());

    // Stärke je Ebene
    let kinds: Vec<StationKind> = all.iter().map(|s| s.kind.clone()).collect();
    let lv = estimate_levels(&kinds, &[1; 5], &ends, 14.0);
    assert_eq!(lv.len(), 3);
    assert_eq!(lv[2].per_station.len(), 1);
}

#[test]
fn invalid_levels_rejected() {
    let t = Thesaurus::from_text(THES);
    let all = specs(&t);
    let masters: Vec<SecretKey> = (0..2).map(|_| SecretKey::random()).collect();
    let mut headers: Vec<Header> = (0..2).map(|_| Header::new()).collect();
    for ends in [[3usize, 3], [0, 5], [2, 4], [4, 2]] {
        assert!(
            build_levels(
                &mut headers,
                &masters,
                &all,
                &ends,
                BuildOptions::for_tests()
            )
            .is_err(),
            "{ends:?}"
        );
    }
}

/// Eigene Synonyme im Synonym-Modus: Wörter ohne Thesaurus-Eintrag (UI legt `stem:`-Schlüssel an)
/// und mehrteilige Thesaurus-Synonyme ("Baltisches Meer" für "Ostsee") müssen passen.
#[test]
fn own_synonyms_in_synonym_mode() {
    let t = Thesaurus::from_text(THES);
    let kind = StationKind::Question {
        text: "?".into(),
        mode: AnswerMode::Synonyms,
        words: 1,
        sizes: vec![],
        case: false,
    };
    let syn = question_keys("Auto", AnswerMode::Synonyms, &t)[0].clone();
    let own = question_keys("Trabbi", AnswerMode::Exact, &t)[0].clone();
    let keys = [syn, own];
    assert!(answer_would_match(&kind, &keys, "mit dem Wagen", &t));
    assert!(answer_would_match(&kind, &keys, "Mit unserem Trabbi", &t));
    assert!(!answer_would_match(&kind, &keys, "mit dem Zug", &t));

    let ost = question_keys("Ostsee", AnswerMode::Synonyms, &t)[0].clone();
    assert!(answer_would_match(
        &kind,
        &[ost.clone()],
        "an der Ostsee",
        &t
    ));
    assert!(answer_would_match(&kind, &[ost], "am Baltischen Meer", &t));
}

/// Gleiches mit echtem Entsperren (Krypto), damit Ersteller-Test und Stick übereinstimmen.
#[test]
fn own_synonym_unlocks_vault() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::Question {
            text: "Womit?".into(),
            mode: AnswerMode::Synonyms,
            words: 1,
            sizes: vec![],
            case: false,
        },
        hint: String::new(),
        solution: Solution::Question(vec![
            question_keys("Auto", AnswerMode::Synonyms, &t)[0].clone(),
            question_keys("Trabbi", AnswerMode::Exact, &t)[0].clone(),
        ]),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    for (txt, ok) in [("unser Trabbi", true), ("Pkw", true), ("Fahrrad", false)] {
        let got = try_unlock(&h, &t, &[Input::Question(txt.into())]).is_some();
        assert_eq!(got, ok, "{txt}");
    }
}

/// Antworten mit mehr als 3 Schlüsselwörtern: alle Wörter nötig, Reihenfolge und Füllwörter egal.
#[test]
fn long_answers_with_many_keywords() {
    let t = Thesaurus::from_text(THES);
    let key = question_keys(
        "Rügen Kap Arkona Leuchtturm Sonnenaufgang",
        AnswerMode::Exact,
        &t,
    )[0]
    .clone();
    assert_eq!(key_words(&key), 5);
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::Question {
            text: "Wo und wann?".into(),
            mode: AnswerMode::Exact,
            words: 5,
            sizes: vec![],
            case: false,
        },
        hint: String::new(),
        solution: Solution::Question(vec![key]),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    let ok = "Beim Sonnenaufgang am Leuchtturm vom Kap Arkona auf Rügen";
    assert!(try_unlock(&h, &t, &[Input::Question(ok.into())]).is_some());
    // Ein Wort fehlt → falsch
    let missing = "Sonnenaufgang am Leuchtturm auf Rügen";
    assert!(try_unlock(&h, &t, &[Input::Question(missing.into())]).is_none());
    // Viel zu lang → kürzer fassen
    let long: String = (0..30).map(|i| format!("wort{i} ")).collect();
    let r = unlock(&h, &[Input::Question(long)], &t, &mut |_, _| {}).unwrap();
    assert!(matches!(r, UnlockResult::TooManyCombinations { .. }));
    // Mehr als 8 Schlüsselwörter werden beim Erstellen abgelehnt
    let nine = question_keys("a1 b2 c3 d4 e5 f6 g7 h8 i9", AnswerMode::Exact, &t)[0].clone();
    let bad = vec![StationSpec {
        kind: StationKind::Question {
            text: "?".into(),
            mode: AnswerMode::Exact,
            words: 9,
            sizes: vec![],
            case: false,
        },
        hint: String::new(),
        solution: Solution::Question(vec![nine]),
    }];
    assert!(build(&mut Header::new(), &master, &bad, BuildOptions::for_tests()).is_err());
}

/// Bild-Stationen: 2 bis 25 Bilder.
#[test]
fn image_count_limits() {
    let master = SecretKey::random();
    for (n, ok) in [(1, false), (2, true), (25, true), (26, false)] {
        let specs = vec![StationSpec {
            kind: StationKind::ImageSequence {
                images: imgs(n),
                pick: 1,
                ordered: false,
            },
            hint: String::new(),
            solution: Solution::ImageSequence(vec![0]),
        }];
        let r = build(
            &mut Header::new(),
            &master,
            &specs,
            BuildOptions::for_tests(),
        );
        assert_eq!(r.is_ok(), ok, "{n} Bilder");
    }
}

/// Start-Passwort: ohne bzw. mit falschem Tor-Schlüssel kein Entsperren, auch mit richtigen Antworten.
#[test]
fn gate_password_required() {
    let t = Thesaurus::from_text(THES);
    let master = SecretKey::random();
    let (gp, gk) = gate::new_gate_with("Leuchtturm", KdfParams::TEST).unwrap();
    let mut h = Header::new();
    let ends = [specs(&t).len()];
    build_levels_gated(
        std::slice::from_mut(&mut h),
        std::slice::from_ref(&master),
        &specs(&t),
        &ends,
        BuildOptions::for_tests(),
        Some((&gp, &gk)),
    )
    .unwrap();
    let pubr = public_of(&h).unwrap();
    assert_eq!(pubr.gate.as_ref(), Some(&gp));
    let run = |g: Option<&SecretKey>| {
        unlock_level_gated(
            &h,
            0,
            &[],
            &good_inputs(),
            &t,
            g,
            &mut |_, _| {},
            &mut || true,
        )
    };
    assert!(run(None).is_err());
    let wrong = gate::gate_key(&gp, "Leuchtturn").unwrap();
    assert!(matches!(
        run(Some(&wrong)).unwrap(),
        LevelResult::Failed { .. }
    ));
    let right = gate::gate_key(&gp, "Leuchtturm").unwrap();
    match run(Some(&right)).unwrap() {
        LevelResult::Unlocked { master: m, .. } => assert_eq!(m.as_bytes(), master.as_bytes()),
        _ => panic!("sollte entsperren"),
    }
}

/// Antworten, die nur aus Füllwörtern bestehen („ja“, „ich“), müssen funktionieren.
#[test]
fn filler_word_answers() {
    let t = Thesaurus::from_text(THES);
    for (ans, ok, bad) in [
        ("ja", "Ja!", "nein"),
        ("ich", "ich", "du"),
        (
            "richtige Antwort",
            "die richtige Antwort",
            "falsche Antwort",
        ),
    ] {
        let keys = question_keys(ans, AnswerMode::Exact, &t);
        assert_eq!(keys.len(), 1, "{ans}");
        let kind = StationKind::Question {
            text: "?".into(),
            mode: AnswerMode::Exact,
            words: key_words(&keys[0]) as u8,
            sizes: vec![],
            case: false,
        };
        assert!(answer_would_match(&kind, &keys, ok, &t), "{ans} / {ok}");
        assert!(!answer_would_match(&kind, &keys, bad, &t), "{ans} / {bad}");
    }
}

/// Groß-/Kleinschreibung beachten: „Hans Meier“ passt, „hans meier“ nicht.
#[test]
fn case_sensitive_answers() {
    let t = Thesaurus::from_text(THES);
    let key = question_key_case("Hans Meier").unwrap();
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::Question {
            text: "Wer?".into(),
            mode: AnswerMode::Exact,
            words: 2,
            sizes: vec![],
            case: true,
        },
        hint: String::new(),
        solution: Solution::Question(vec![key]),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    for (txt, ok) in [
        ("Das war Meier, Hans", true),
        ("hans meier", false),
        ("Hans Meyer", false),
    ] {
        assert_eq!(
            try_unlock(&h, &t, &[Input::Question(txt.into())]).is_some(),
            ok,
            "{txt}"
        );
    }
}

/// Ort auf der Karte: Klicks innerhalb des Radius öffnen, weit daneben nicht.
#[test]
fn geo_point_radius() {
    let t = Thesaurus::from_text(THES);
    let (lat, lon) = (53.8718, 8.7046);
    for radius in [50.0, 300.0, 5000.0] {
        let cell = geo_cell_for(radius, lat);
        let master = SecretKey::random();
        let mut h = Header::new();
        let specs = vec![StationSpec {
            kind: StationKind::GeoPoint { cell },
            hint: String::new(),
            solution: Solution::GeoPoint { lat, lon },
        }];
        build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
        let json = serde_json::to_string(&public_of(&h).unwrap()).unwrap();
        assert!(!json.contains("53.87") && !json.contains("8.70"));
        let off = |dn: f64, de: f64| Input::GeoPoint {
            lat: lat + dn / 111_320.0,
            lon: lon + de / (111_320.0 * lat.to_radians().cos()),
        };
        let r = radius * 0.95;
        let d = r / std::f64::consts::SQRT_2;
        for inp in [
            off(0.0, 0.0),
            off(r, 0.0),
            off(-r, 0.0),
            off(0.0, r),
            off(0.0, -r),
            off(d, d),
            off(-d, -d),
        ] {
            let k = try_unlock(&h, &t, &[inp.clone()]);
            assert_eq!(
                k.map(|k| *k.as_bytes()),
                Some(*master.as_bytes()),
                "r={radius} {inp:?}"
            );
        }
        assert!(try_unlock(&h, &t, &[off(radius * 3.5, 0.0)]).is_none());
        assert!(try_unlock(&h, &t, &[off(0.0, -radius * 3.5)]).is_none());
    }
    // Ungültige Orte werden abgelehnt.
    let bad = vec![StationSpec {
        kind: StationKind::GeoPoint { cell: 64.0 },
        hint: String::new(),
        solution: Solution::GeoPoint {
            lat: 89.0,
            lon: 0.0,
        },
    }];
    assert!(build(
        &mut Header::new(),
        &SecretKey::random(),
        &bad,
        BuildOptions::for_tests()
    )
    .is_err());
}

/// Auswahlfrage: richtige Antworten in beliebiger Reihenfolge; Anzahl optional verborgen.
#[test]
fn choice_station() {
    let t = Thesaurus::from_text(THES);
    for hidden in [false, true] {
        let master = SecretKey::random();
        let mut h = Header::new();
        let specs = vec![StationSpec {
            kind: StationKind::Choice {
                count: 8,
                pick: 2,
                options: vec![],
                hidden,
            },
            hint: String::new(),
            solution: Solution::Choice(vec![5, 1]),
        }];
        build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
        let pubr = public_of(&h).unwrap();
        let StationKind::Choice { pick, .. } = &pubr.stations[0].kind else {
            panic!()
        };
        assert_eq!(*pick, if hidden { 0 } else { 2 });
        assert!(try_unlock(&h, &t, &[Input::Choice(vec![1, 5])]).is_some());
        assert!(try_unlock(&h, &t, &[Input::Choice(vec![5, 1])]).is_some());
        assert!(try_unlock(&h, &t, &[Input::Choice(vec![1, 4])]).is_none());
        assert!(try_unlock(&h, &t, &[Input::Choice(vec![1, 5, 6])]).is_none());
        assert!(try_unlock(&h, &t, &[Input::Choice(vec![1])]).is_none());
    }
    let s = |pick, hidden| {
        estimate_strength(
            &[StationKind::Choice {
                count: 10,
                pick,
                options: vec![],
                hidden,
            }],
            &[1],
            14.0,
        )
    };
    let one = estimate_strength(
        &[StationKind::Choice {
            count: 4,
            pick: 1,
            options: vec![],
            hidden: false,
        }],
        &[1],
        14.0,
    );
    assert!(one.total_bits < s(3, false).total_bits);
    assert!(s(3, false).total_bits < s(3, true).total_bits);
    // Nur richtige oder nur falsche Antworten sind ungültig.
    for sel in [vec![], vec![0, 1, 2, 3]] {
        let bad = vec![StationSpec {
            kind: StationKind::Choice {
                count: 4,
                pick: sel.len(),
                options: vec![],
                hidden: false,
            },
            hint: String::new(),
            solution: Solution::Choice(sel),
        }];
        assert!(build(
            &mut Header::new(),
            &SecretKey::random(),
            &bad,
            BuildOptions::for_tests()
        )
        .is_err());
    }
}

/// Ort im eigenen Kartenbild (offline): Klicks innerhalb des Radius öffnen.
#[test]
fn image_radius_station() {
    let t = Thesaurus::from_text(THES);
    let (x, y, aspect, r) = (0.62f32, 0.35f32, 0.75f32, 0.03f32);
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::ImageRadius {
            image: "a.bin".into(),
            cell: r,
            aspect,
        },
        hint: String::new(),
        solution: Solution::ImagePoint { x, y },
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    // Versatz in Bildbreiten; y-Anteil in Bildhöhe umrechnen
    let off = |dx: f32, dy: f32| Input::ImagePoint {
        x: x + dx,
        y: y + dy / aspect,
    };
    let d = r * 0.95;
    let q = d / std::f32::consts::SQRT_2;
    for inp in [
        off(0.0, 0.0),
        off(d, 0.0),
        off(-d, 0.0),
        off(0.0, d),
        off(0.0, -d),
        off(q, -q),
    ] {
        assert!(try_unlock(&h, &t, &[inp.clone()]).is_some(), "{inp:?}");
    }
    assert!(try_unlock(&h, &t, &[off(r * 3.5, 0.0)]).is_none());
    assert!(try_unlock(&h, &t, &[off(0.0, r * 3.5)]).is_none());
}

/// Fehler aus dem Test von Andre: Ein Thesaurus-Schlüssel kann eine Mehrwort-Phrase sein
/// („syn:baltisch meer“), steht aber für ein Wort der Antwort.
#[test]
fn synonym_key_with_phrase_counts_as_one_word() {
    let t = Thesaurus::from_text(THES);
    let keys = question_keys("Ostsee", AnswerMode::Synonyms, &t);
    assert!(keys.iter().any(|k| k.contains(' ')), "{keys:?}");
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::Question {
            text: "Wo?".into(),
            mode: AnswerMode::Synonyms,
            words: 1,
            sizes: vec![],
            case: false,
        },
        hint: String::new(),
        solution: Solution::Question(keys),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    assert!(try_unlock(&h, &t, &[Input::Question("baltisches Meer".into())]).is_some());
    assert!(try_unlock(&h, &t, &[Input::Question("an der Ostsee".into())]).is_some());
}

/// Ortsrätsel mit mehreren Orten: k von n treffen, Markierungen ohne Zuordnung.
#[test]
fn places_k_of_n() {
    let t = Thesaurus::from_text(THES);
    // Kartenbild: 3 Orte mit eigenem Radius, 2 müssen stimmen
    let pts = vec![(0.2, 0.3), (0.7, 0.6), (0.5, 0.1)];
    let cells = [0.02, 0.03, 0.01];
    let kind = |need| StationKind::Places {
        image: Some("k.bin".into()),
        aspect: 0.6,
        need,
        places: cells
            .iter()
            .map(|&c| places::PlacePub {
                cell: c,
                share: String::new(),
                tag: 0,
            })
            .collect(),
        kdf: KdfParams::TEST,
    };
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: kind(2),
        hint: String::new(),
        solution: Solution::Places(pts.clone()),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    let json = serde_json::to_string(&public_of(&h).unwrap()).unwrap();
    assert!(!json.contains("0.7") && !json.contains("0.2,"));
    let ok = |m: Vec<(f64, f64)>| try_unlock(&h, &t, &[Input::Places(m)]).is_some();
    // zwei richtige (leicht daneben, in beliebiger Reihenfolge)
    assert!(ok(vec![(0.71, 0.61), (0.21, 0.3)]));
    // zwei richtige + eine falsche Markierung
    assert!(ok(vec![(0.9, 0.9), (0.5, 0.1), (0.2, 0.31)]));
    // alle drei
    assert!(ok(vec![(0.5, 0.1), (0.7, 0.6), (0.2, 0.3)]));
    // nur eine richtig
    assert!(!ok(vec![(0.2, 0.3), (0.9, 0.9)]));
    // ganz daneben
    assert!(!ok(vec![(0.4, 0.4), (0.9, 0.2)]));
    // 1 von 1 auf der Online-Karte
    let master = SecretKey::random();
    let mut h = Header::new();
    let specs = vec![StationSpec {
        kind: StationKind::Places {
            image: None,
            aspect: 1.0,
            need: 1,
            places: vec![places::PlacePub {
                cell: geo_cell_for(150.0, 54.0),
                share: String::new(),
                tag: 0,
            }],
            kdf: KdfParams::TEST,
        },
        hint: String::new(),
        solution: Solution::Places(vec![(54.0865, 12.1405)]),
    }];
    build(&mut h, &master, &specs, BuildOptions::for_tests()).unwrap();
    assert!(try_unlock(&h, &t, &[Input::Places(vec![(54.0870, 12.1410)])]).is_some());
    assert!(try_unlock(&h, &t, &[Input::Places(vec![(54.10, 12.1405)])]).is_none());
    // ungültig: need > n
    let bad = vec![StationSpec {
        kind: kind(4),
        hint: String::new(),
        solution: Solution::Places(pts),
    }];
    assert!(build(
        &mut Header::new(),
        &SecretKey::random(),
        &bad,
        BuildOptions::for_tests()
    )
    .is_err());
    // Stärke: 2 von 3 schwächer als 3 von 3
    let s = |need| estimate_strength(&[kind(need)], &[1], 14.0).total_bits;
    assert!(s(1) < s(2) && s(2) < s(3), "{} {} {}", s(1), s(2), s(3));
}

fn one(spec: StationSpec) -> Header {
    let master = SecretKey::random();
    let mut h = Header::new();
    build(&mut h, &master, &[spec], BuildOptions::for_tests()).unwrap();
    h
}

fn match_kind(left: usize, right: usize, need: usize, map: Option<MatchMap>) -> StationKind {
    StationKind::Match {
        left: vec![String::new(); left],
        right: vec![String::new(); right],
        map,
        need,
        shares: vec![],
        slot_bits: 0,
        kdf: KdfParams::TEST,
    }
}

#[test]
fn match_pairs_with_distractors() {
    let t = Thesaurus::from_text(THES);
    // 4 links, 7 rechts (3 Ablenker), 3 von 4 müssen stimmen
    let pairs = vec![5, 0, 3, 6];
    let h = one(StationSpec {
        kind: match_kind(4, 7, 3, None),
        hint: String::new(),
        solution: Solution::Match {
            pairs: pairs.clone(),
            points: vec![],
        },
    });
    let json = serde_json::to_string(&public_of(&h).unwrap()).unwrap();
    assert!(!json.contains("mt:"));
    let ok = |p: Vec<Option<usize>>| {
        try_unlock(
            &h,
            &t,
            &[Input::Match {
                pairs: p,
                points: vec![],
            }],
        )
        .is_some()
    };
    assert!(ok(vec![Some(5), Some(0), Some(3), Some(6)]));
    assert!(ok(vec![Some(5), Some(1), Some(3), Some(6)]));
    assert!(ok(vec![None, Some(0), Some(3), Some(6)]));
    assert!(!ok(vec![Some(5), Some(1), Some(2), Some(6)]));
    assert!(!ok(vec![Some(0), Some(5), Some(6), Some(3)]));
    // validieren: rechts zu wenig
    assert!(check_station(&StationSpec {
        kind: match_kind(4, 1, 4, None),
        hint: String::new(),
        solution: Solution::Match {
            pairs: vec![0, 0, 0, 0],
            points: vec![]
        },
    })
    .is_err());
}

#[test]
fn match_to_map_places() {
    let t = Thesaurus::from_text(THES);
    let map = MatchMap {
        image: "m.bin".into(),
        aspect: 0.7,
        cells: vec![0.03, 0.03, 0.05],
    };
    let pts = vec![(0.1, 0.2), (0.8, 0.5), (0.4, 0.9)];
    let h = one(StationSpec {
        kind: match_kind(3, 0, 3, Some(map)),
        hint: String::new(),
        solution: Solution::Match {
            pairs: vec![],
            points: pts.clone(),
        },
    });
    let ok = |p: Vec<(f64, f64)>| {
        try_unlock(
            &h,
            &t,
            &[Input::Match {
                pairs: vec![],
                points: p.into_iter().map(Some).collect(),
            }],
        )
        .is_some()
    };
    assert!(ok(vec![(0.11, 0.2), (0.8, 0.51), (0.41, 0.88)]));
    // vertauscht: zählt nicht (Zuordnung ist Teil der Lösung)
    assert!(!ok(vec![(0.8, 0.5), (0.1, 0.2), (0.4, 0.9)]));
}

#[test]
fn melody_contour_with_tolerance() {
    let t = Thesaurus::from_text(THES);
    // Alle meine Entchen (Anfang): c d e f g g a a a a g
    let semis = [0.0f32, 2.0, 4.0, 5.0, 7.0, 7.0, 9.0, 9.0, 9.0, 9.0, 7.0];
    let iv: Vec<f32> = semis.windows(2).map(|w| w[1] - w[0]).collect();
    let classes = melody_classes(&iv);
    assert_eq!(classes, vec![1, 1, 1, 1, 0, 1, 0, 0, 0, -1]);
    let h = one(StationSpec {
        kind: StationKind::Melody { notes: semis.len() },
        hint: String::new(),
        solution: Solution::Melody(classes),
    });
    let ok = |iv: Vec<f32>| try_unlock(&h, &t, &[Input::Melody(iv)]).is_some();
    assert!(ok(iv.clone()));
    // schief gesungen: Abweichungen bis ~0,6 Halbton
    let mut sloppy = iv.clone();
    sloppy[0] = 2.6; // nahe Grenze 2,5 -> Toleranz
    sloppy[3] = 1.4;
    sloppy[4] = 0.5;
    assert!(ok(sloppy));
    // falsche Melodie
    let mut wrong = iv.clone();
    wrong[2] = -3.0;
    wrong[6] = 4.0;
    assert!(!ok(wrong));
    // falsche Länge
    assert!(!ok(iv[..9].to_vec()));
}

#[test]
fn rhythm_tempo_invariant() {
    let t = Thesaurus::from_text(THES);
    // kurz kurz lang kurz kurz lang lang kurz kurz (ms)
    let iois = [
        250.0f32, 250.0, 500.0, 250.0, 250.0, 500.0, 750.0, 250.0, 250.0,
    ];
    let classes = rhythm_classes(&iois);
    assert_eq!(classes, vec![1, 1, 2, 1, 1, 2, 3, 1, 1]);
    let h = one(StationSpec {
        kind: StationKind::Rhythm {
            taps: iois.len() + 1,
        },
        hint: String::new(),
        solution: Solution::Rhythm(classes),
    });
    let ok = |iv: Vec<f32>| try_unlock(&h, &t, &[Input::Rhythm(iv)]).is_some();
    // doppelt so schnell und etwas unsauber
    assert!(ok(vec![
        130.0, 120.0, 270.0, 125.0, 118.0, 240.0, 390.0, 122.0, 131.0
    ]));
    // anderer Rhythmus
    assert!(!ok(vec![
        250.0, 500.0, 250.0, 250.0, 500.0, 250.0, 750.0, 250.0, 250.0
    ]));
}

#[test]
fn hidden_levels_and_decoy() {
    use rv_riddle::hidden::*;
    let t = Thesaurus::from_text(THES);
    let q = |key: &str| StationSpec {
        kind: StationKind::Choice {
            count: 8,
            pick: 1,
            options: vec![],
            hidden: false,
        },
        hint: String::new(),
        solution: Solution::Choice(vec![key.parse().unwrap()]),
    };
    let specs = vec![q("1"), q("2"), q("3")];
    let built = build_hidden(
        &specs,
        &[1, 3],
        true,
        b"notfall",
        BuildOptions::for_tests(),
        None,
    )
    .unwrap();
    assert_eq!(built.len(), SLOTS);
    let headers: Vec<Header> = built.iter().map(|b| b.header.clone()).collect();
    // Alle Plätze sehen gleich aus
    for h in &headers {
        assert_eq!(h.riddle, headers[0].riddle);
        assert_eq!(h.slots.len(), 2);
        assert_eq!(h.slots[0].salt, headers[0].slots[0].salt);
    }
    let json = serde_json::to_string(&headers[0].riddle).unwrap();
    assert!(!json.contains("\"levels\"") && !json.contains("decoy"));
    let run = |a: usize, b: usize, c: usize, exhausted: bool| {
        let inputs: Vec<Input> = [a, b, c].iter().map(|&x| Input::Choice(vec![x])).collect();
        let mut steps = 0;
        let r = unlock_hidden(
            &headers,
            &inputs,
            &t,
            None,
            exhausted,
            &mut |_, _| steps += 1,
            &mut || true,
        )
        .unwrap();
        let HiddenResult::Opened { areas, real } = r else {
            panic!("es muss etwas aufgehen")
        };
        let ranks: Vec<u8> = areas
            .iter()
            .map(|o| {
                assert_eq!(o.master.as_bytes(), built[o.slot].master.as_bytes());
                built[o.slot].rank.unwrap()
            })
            .collect();
        (ranks, real)
    };
    assert_eq!(run(1, 2, 3, false), (vec![2, 1], true));
    assert_eq!(run(1, 2, 0, false), (vec![1], true));
    assert_eq!(run(1, 0, 3, false), (vec![1], true));
    assert_eq!(run(0, 2, 3, false), (vec![0], false));
    // Limit verbraucht: auch die richtige Lösung öffnet nur den Scheintresor
    assert_eq!(run(1, 2, 3, true), (vec![0], false));
    // Notfall-Code: alle belegten Plätze, Füllplätze nicht
    let recovered = headers
        .iter()
        .filter(|h| h.unlock(SlotKind::Recovery, b"notfall").is_ok())
        .count();
    assert_eq!(recovered, 3);

    // Ohne Scheintresor: falsche Antworten öffnen nichts
    let built = build_hidden(
        &specs,
        &[3],
        false,
        b"notfall",
        BuildOptions::for_tests(),
        None,
    )
    .unwrap();
    let headers: Vec<Header> = built.iter().map(|b| b.header.clone()).collect();
    let inputs = vec![Input::Choice(vec![0]); 3];
    let r = unlock_hidden(
        &headers,
        &inputs,
        &t,
        None,
        false,
        &mut |_, _| {},
        &mut || true,
    )
    .unwrap();
    assert!(matches!(r, HiddenResult::Failed));
    assert!(open_decoy(&headers, None).unwrap().is_none());
}

#[test]
fn decoy_zip_needs_password() {
    let z = rv_riddle::decoy::make_zip(
        &[
            ("Zugang.txt".into(), b"streng geheim".to_vec()),
            ("zugang.txt".into(), b"zwei".to_vec()),
        ],
        "hallo123",
    )
    .unwrap();
    assert!(!z.windows(13).any(|w| w == b"streng geheim"));
    assert!(rv_riddle::decoy::make_zip(&[], "").is_err());
}

#[test]
fn optional_stations_need_k_of_n() {
    use rv_riddle::hidden::*;
    let t = Thesaurus::from_text(THES);
    let q = |right: usize| StationSpec {
        kind: StationKind::Choice {
            count: 8,
            pick: 1,
            options: vec![],
            hidden: false,
        },
        hint: String::new(),
        solution: Solution::Choice(vec![right]),
    };
    let specs = vec![q(1), q(2), q(3), q(4)];
    // Station 1 ist Pflicht, von 2–4 darf eine falsch sein.
    let build = |levels: &[usize]| {
        build_hidden_optional(
            &specs,
            levels,
            &[1, 2, 3],
            1,
            true,
            b"notfall",
            BuildOptions::for_tests(),
            None,
        )
    };
    let built = build(&[2, 4]).unwrap();
    let headers: Vec<Header> = built.iter().map(|b| b.header.clone()).collect();
    let run = |answers: [Option<usize>; 4]| {
        let inputs: Vec<Input> = answers
            .iter()
            .map(|a| match a {
                Some(x) => Input::Choice(vec![*x]),
                // Übersprungen
                None => Input::Question(String::new()),
            })
            .collect();
        let r = unlock_hidden(
            &headers,
            &inputs,
            &t,
            None,
            false,
            &mut |_, _| {},
            &mut || true,
        )
        .unwrap();
        let HiddenResult::Opened { areas, .. } = r else {
            panic!("es muss etwas aufgehen")
        };
        areas
            .iter()
            .map(|o| built[o.slot].rank.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(run([Some(1), Some(2), Some(3), Some(4)]), vec![2, 1]);
    assert_eq!(run([Some(1), Some(0), Some(3), Some(4)]), vec![2, 1]);
    assert_eq!(run([Some(1), Some(2), None, Some(4)]), vec![2, 1]);
    // Welche Stationen Kann sind, steht nicht in den Stick-Daten; die Einträge sind immer gleich viele.
    let public = serde_json::to_value(&headers[0].riddle).unwrap();
    let opt = &public["hidden"]["optional"];
    assert_eq!(opt.as_object().unwrap().len(), 2);
    assert_eq!(opt["wraps"].as_array().unwrap().len(), 128);
    assert_eq!(run([Some(1), Some(2), Some(0), Some(0)]), vec![1]);
    assert_eq!(run([Some(1), None, None, None]), vec![1]);
    // Pflicht-Station falsch: nichts hilft
    assert_eq!(run([Some(0), Some(2), Some(3), Some(4)]), vec![0]);
    // Eine Ebene nur aus Kann-Stationen, die alle fehlen dürfen, wird abgelehnt
    assert!(build_hidden_optional(
        &specs,
        &[1, 4],
        &[0, 1],
        1,
        true,
        b"x",
        BuildOptions::for_tests(),
        None
    )
    .is_err());
}

#[test]
fn stage_field_has_fixed_length() {
    use rv_riddle::decoy::{read_stage, stage_field, Stage, StageStation};
    let mut s = Stage {
        name: "Elsa".into(),
        text: "Weiter mit \"Elsa\".".into(),
        stations: vec![
            StageStation::Question {
                text: "Wie hieß ihr Hund?".into(),
            },
            StageStation::Choice {
                text: "Was gab es sonntags?".into(),
                options: vec!["Suppe".into(), "Braten".into()],
                pick: 1,
            },
        ],
    };
    let full = stage_field(Some(&s)).unwrap();
    let none = stage_field(None).unwrap();
    // Gleich lang, sonst verriete die Größe von index.bin den Scheintresor.
    assert_eq!(full.len(), none.len());
    assert_eq!(read_stage(Some(&full)), Some(s.clone()));
    assert_eq!(read_stage(Some(&none)), None);
    // Ältere Sticks haben das Feld nicht.
    assert_eq!(read_stage(None), None);
    s.text = "x".repeat(7000);
    assert!(stage_field(Some(&s)).is_err());
    s.text.clear();
    s.stations.clear();
    assert!(stage_field(Some(&s)).is_err());
}
