//! Legt einen Demo-Stick an (für Tests der Oberfläche).
//! `cargo run -p rv-riddle --example demo_stick -- <ziel> <bild1.jpg> ...`
//! Lösung: Bilder 3,1,2 (in Reihenfolge), Frage "Ostsee", Bildpunkt Mitte.
//! Mit `RV_DEMO_LEVELS=1`: zwei Ebenen (Ebene 1 = Stationen 1–2, Ebene 2 = Station 3).
use rv_core::crypto::SecretKey;
use rv_core::{Header, KdfParams, SlotKind, Vault};
use rv_riddle::*;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(&args[0]);
    let imgs: Vec<PathBuf> = args[1..].iter().map(PathBuf::from).collect();
    std::fs::create_dir_all(root.join("riddle")).unwrap();
    std::fs::create_dir_all(root.join("intro")).unwrap();
    let mut names = vec![];
    for (i, p) in imgs.iter().enumerate() {
        let n = format!("b{i}.jpg");
        std::fs::copy(p, root.join("riddle").join(&n)).unwrap();
        names.push(n);
    }
    std::fs::write(root.join("intro/intro.json"), r#"{"title":"Für Lisa","text":"Wenn du das liest, hast du den Stick gefunden.\nLöse das Rätsel, dann gehört der Inhalt dir."}"#).unwrap();
    let t = Thesaurus::default();
    let specs = vec![
        StationSpec {
            kind: StationKind::ImageSequence {
                images: names.clone(),
                pick: 3,
                ordered: true,
            },
            hint: "Der Reihe nach".into(),
            solution: Solution::ImageSequence(vec![3, 1, 2]),
        },
        StationSpec {
            kind: StationKind::Question {
                text: "Wo waren wir 2019 im Urlaub?".into(),
                mode: AnswerMode::Exact,
                words: 1,
                sizes: vec![],
                case: false,
            },
            hint: String::new(),
            solution: Solution::Question(vec![
                question_keys("Ostsee", AnswerMode::Exact, &t)[0].clone()
            ]),
        },
        StationSpec {
            kind: StationKind::ImagePoint {
                image: names[0].clone(),
                cols: 12,
                rows: 8,
            },
            hint: "Wo stand das Zelt?".into(),
            solution: Solution::ImagePoint { x: 0.5, y: 0.5 },
        },
    ];
    let ends: Vec<usize> = if std::env::var("RV_DEMO_LEVELS").is_ok() {
        vec![2, 3]
    } else {
        vec![3]
    };
    let masters: Vec<SecretKey> = ends.iter().map(|_| SecretKey::random()).collect();
    let mut headers: Vec<Header> = masters
        .iter()
        .map(|m| {
            let mut h = Header::new();
            h.set_slot(m, SlotKind::Recovery, b"demo", KdfParams::TEST)
                .unwrap();
            h
        })
        .collect();
    let opts = BuildOptions {
        attempts: Some(AttemptPolicy {
            max: 2,
            on_exhausted: OnExhausted::Lock,
        }),
        ..BuildOptions::default()
    };
    build_levels(&mut headers, &masters, &specs, &ends, opts).unwrap();
    for (k, (h, m)) in headers.into_iter().zip(masters).enumerate() {
        let dir = if k == 0 {
            root.join("vault")
        } else {
            root.join(format!("vault-{}", k + 1))
        };
        let mut v = Vault::create(&dir, h, m).unwrap();
        if k == 0 {
            v.mkdir("/Fotos").unwrap();
            v.write_bytes("/Brief.txt", b"Hallo!").unwrap();
            v.write_bytes("/Fotos/strand.jpg", &std::fs::read(&imgs[0]).unwrap())
                .unwrap();
        } else {
            v.write_bytes(&format!("/Geheim-Ebene-{}.txt", k + 1), b"Nur fuer Ebene 2")
                .unwrap();
        }
    }
    println!("ok");
}
