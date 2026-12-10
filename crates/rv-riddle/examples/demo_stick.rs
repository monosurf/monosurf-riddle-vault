//! Legt einen Demo-Stick an (für Tests der Oberfläche).
//! `cargo run -p rv-riddle --example demo_stick -- <ziel> <bild1.jpg> ...`
//! Lösung: Bilder 3,1,2 (in Reihenfolge), Frage "Ostsee", Bildpunkt Mitte.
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
        StationSpec { kind: StationKind::ImageSequence { images: names.clone(), pick: 3, ordered: true }, hint: "Der Reihe nach".into(), solution: Solution::ImageSequence(vec![3, 1, 2]) },
        StationSpec { kind: StationKind::Question { text: "Wo waren wir 2019 im Urlaub?".into(), mode: AnswerMode::Exact, words: 1 }, hint: String::new(), solution: Solution::Question(vec![question_keys("Ostsee", AnswerMode::Exact, &t)[0].clone()]) },
        StationSpec { kind: StationKind::ImagePoint { image: names[0].clone(), cols: 12, rows: 8 }, hint: "Wo stand das Zelt?".into(), solution: Solution::ImagePoint { x: 0.5, y: 0.5 } },
    ];
    let master = SecretKey::random();
    let mut h = Header::new();
    h.set_slot(&master, SlotKind::Recovery, b"demo", KdfParams::TEST).unwrap();
    let opts = BuildOptions { attempts: Some(AttemptPolicy { max: 2, on_exhausted: OnExhausted::Lock }), ..BuildOptions::default() };
    build(&mut h, &master, &specs, opts).unwrap();
    let mut v = Vault::create(&root.join("vault"), h, master).unwrap();
    v.mkdir("/Fotos").unwrap();
    v.write_bytes("/Brief.txt", b"Hallo!").unwrap();
    v.write_bytes("/Fotos/strand.jpg", &std::fs::read(&imgs[0]).unwrap()).unwrap();
    println!("ok");
}
