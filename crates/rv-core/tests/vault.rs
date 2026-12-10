use rv_core::*;
use std::fs;

fn new_vault() -> (tempfile::TempDir, Vault, RecoveryCode) {
    let d = tempfile::tempdir().unwrap();
    let (v, c) = Vault::create_with_recovery(&d.path().join("vault"), KdfParams::TEST).unwrap();
    (d, v, c)
}

fn pseudo_random(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2654435761).to_le_bytes()[1] ^ seed)
        .collect()
}

#[test]
fn write_read_various_sizes() {
    let (_d, mut v, _) = new_vault();
    let cs = vault::CHUNK_SIZE;
    for (i, len) in [0, 1, 1000, cs - 1, cs, cs + 1, 2 * cs, 2 * cs + 7]
        .into_iter()
        .enumerate()
    {
        let data = pseudo_random(len, i as u8);
        let p = format!("/f{i}.bin");
        v.write_bytes(&p, &data).unwrap();
        assert_eq!(v.read_bytes(&p).unwrap(), data, "Länge {len}");
        assert_eq!(v.stat(&p).unwrap().size, len as u64);
    }
}

#[test]
fn reopen_with_recovery_code() {
    let (d, mut v, code) = new_vault();
    v.mkdir("/Fotos/2024").unwrap();
    v.write_bytes("/Fotos/2024/a.txt", b"Ostsee").unwrap();
    drop(v);
    let parsed = RecoveryCode::parse(&code.to_display()).unwrap();
    let v = Vault::open_with_recovery(&d.path().join("vault"), &parsed).unwrap();
    assert_eq!(v.read_bytes("/Fotos/2024/a.txt").unwrap(), b"Ostsee");
    assert!(Vault::open_with_recovery(&d.path().join("vault"), &RecoveryCode::generate()).is_err());
}

#[test]
fn no_plaintext_on_disk() {
    let (d, mut v, _) = new_vault();
    let secret = b"STRENG-GEHEIMER-INHALT-1234567890";
    v.mkdir("/Geheimer Ordner").unwrap();
    v.write_bytes("/Geheimer Ordner/tagebuch.txt", secret)
        .unwrap();
    for entry in walk(&d.path().join("vault")) {
        let bytes = fs::read(&entry).unwrap();
        for needle in [&secret[..], b"tagebuch", b"Geheimer"] {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle),
                "Klartext in {}",
                entry.display()
            );
        }
    }
}

fn walk(p: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(p).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

fn only_blob(d: &tempfile::TempDir) -> std::path::PathBuf {
    let blobs = walk(&d.path().join("vault").join("data"));
    assert_eq!(blobs.len(), 1);
    blobs[0].clone()
}

#[test]
fn blob_tampering_detected() {
    let (d, mut v, _) = new_vault();
    v.write_bytes("/x", &pseudo_random(10_000, 1)).unwrap();
    let b = only_blob(&d);
    let mut bytes = fs::read(&b).unwrap();
    bytes[100] ^= 0x01;
    fs::write(&b, &bytes).unwrap();
    assert!(v.read_bytes("/x").is_err());
}

#[test]
fn blob_truncation_detected() {
    let (d, mut v, _) = new_vault();
    let cs = vault::CHUNK_SIZE;
    v.write_bytes("/x", &pseudo_random(2 * cs + 10, 2)).unwrap();
    let b = only_blob(&d);
    let bytes = fs::read(&b).unwrap();
    // Letzten Block abschneiden: der vorletzte ist nicht als "letzter" markiert.
    let header = 4 + 19 + 4;
    fs::write(&b, &bytes[..header + 2 * (cs + 16)]).unwrap();
    assert!(v.read_bytes("/x").is_err());
}

#[test]
fn blob_swap_between_files_detected() {
    let (d, mut v, _) = new_vault();
    v.write_bytes("/a", b"AAAA").unwrap();
    v.write_bytes("/b", b"BBBB").unwrap();
    let data = d.path().join("vault").join("data");
    let ida = v.stat("/a").unwrap().blob.unwrap();
    let idb = v.stat("/b").unwrap().blob.unwrap();
    let a = fs::read(data.join(&ida)).unwrap();
    let b = fs::read(data.join(&idb)).unwrap();
    fs::write(data.join(&ida), b).unwrap();
    fs::write(data.join(&idb), a).unwrap();
    assert!(v.read_bytes("/a").is_err());
    assert!(v.read_bytes("/b").is_err());
}

#[test]
fn index_tampering_detected() {
    let (d, v, code) = new_vault();
    drop(v);
    let idx = d.path().join("vault").join("index.bin");
    let mut bytes = fs::read(&idx).unwrap();
    let n = bytes.len();
    bytes[n - 1] ^= 1;
    fs::write(&idx, bytes).unwrap();
    assert!(Vault::open_with_recovery(&d.path().join("vault"), &code).is_err());
}

#[test]
fn overwrite_replaces_blob() {
    let (d, mut v, _) = new_vault();
    v.write_bytes("/x", b"eins").unwrap();
    v.write_bytes("/x", b"zwei").unwrap();
    assert_eq!(v.read_bytes("/x").unwrap(), b"zwei");
    assert_eq!(walk(&d.path().join("vault").join("data")).len(), 1);
}

#[test]
fn dirs_list_rename_remove() {
    let (d, mut v, _) = new_vault();
    v.mkdir("/B-Ordner").unwrap();
    v.mkdir("/a-ordner/unter").unwrap();
    v.write_bytes("/a-ordner/unter/x.txt", b"x").unwrap();
    v.write_bytes("/z.txt", b"z").unwrap();
    v.write_bytes("/c.txt", b"c").unwrap();
    let names: Vec<_> = v.list("/").unwrap().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["a-ordner", "B-Ordner", "c.txt", "z.txt"]);

    assert!(
        v.write_bytes("/fehlt/x", b"").is_err(),
        "Elternordner muss existieren"
    );
    assert!(v.write_bytes("/../x", b"").is_err());

    v.rename("/a-ordner", "/B-Ordner/neu").unwrap();
    assert_eq!(v.read_bytes("/B-Ordner/neu/unter/x.txt").unwrap(), b"x");
    assert!(!v.exists("/a-ordner/unter/x.txt"));
    assert!(v.rename("/B-Ordner", "/B-Ordner/neu/innen").is_err());

    v.remove("/B-Ordner").unwrap();
    assert!(!v.exists("/B-Ordner/neu/unter/x.txt"));
    assert_eq!(walk(&d.path().join("vault").join("data")).len(), 2);
    assert_eq!(v.total_size(), 2);
}

#[test]
fn add_and_export_dir_tree() {
    let (d, mut v, _) = new_vault();
    let src = d.path().join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("eins.txt"), b"1").unwrap();
    fs::write(src.join("sub").join("zwei.bin"), pseudo_random(5000, 3)).unwrap();
    let mut last = 0;
    v.add_dir(&src, "/import", &mut |n| last = n).unwrap();
    assert_eq!(last, 5001);
    let out = d.path().join("out");
    v.export_dir("/import", &out, &mut |_| {}).unwrap();
    assert_eq!(fs::read(out.join("eins.txt")).unwrap(), b"1");
    assert_eq!(
        fs::read(out.join("sub").join("zwei.bin")).unwrap(),
        pseudo_random(5000, 3)
    );
}

#[test]
fn garbage_collection_removes_orphans() {
    let (d, mut v, _) = new_vault();
    v.write_bytes("/x", b"x").unwrap();
    fs::write(d.path().join("vault").join("data").join("verwaist"), b"?").unwrap();
    assert_eq!(v.collect_garbage().unwrap(), 1);
    assert_eq!(v.read_bytes("/x").unwrap(), b"x");
}

#[test]
fn riddle_slot_can_be_added_later() {
    let (d, mut v, code) = new_vault();
    v.write_bytes("/x", b"x").unwrap();
    v.update_header(|h, master| {
        h.riddle = serde_json::json!({"stations": []});
        h.set_slot(
            master,
            SlotKind::Riddle,
            b"raetsel-geheimnis",
            KdfParams::TEST,
        )
    })
    .unwrap();
    drop(v);
    let dir = d.path().join("vault");
    let h = Header::load(&dir).unwrap();
    let master = h.unlock(SlotKind::Riddle, b"raetsel-geheimnis").unwrap();
    let v = Vault::open(&dir, h, master).unwrap();
    assert_eq!(v.read_bytes("/x").unwrap(), b"x");
    assert!(Vault::open_with_recovery(&dir, &code).is_ok());
}

#[test]
fn create_refuses_existing_vault() {
    let (d, _v, _) = new_vault();
    assert!(Vault::create_with_recovery(&d.path().join("vault"), KdfParams::TEST).is_err());
}
