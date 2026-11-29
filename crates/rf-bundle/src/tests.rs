use super::*;

fn sample() -> Vec<(String, Vec<u8>)> {
    let big: Vec<u8> = (0..20_000u32)
        .flat_map(|i| format!(".c{} {{ color: red; }}\n", i % 50).into_bytes())
        .collect();
    vec![
        ("b/small.css".to_string(), b"a { }".to_vec()),
        ("a.rfml".to_string(), big),
        ("empty.txt".to_string(), Vec::new()),
    ]
}

fn sorted(mut v: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    v.sort();
    v
}

#[test]
fn rfb_round_trip() {
    let files = sample();
    for compress in [true, false] {
        let bytes = write_rfb(&files, compress);
        assert_eq!(read_rfb(&bytes).unwrap(), sorted(files.clone()));
        let b = Bundle::from_rfb(bytes.clone()).unwrap();
        assert_eq!(
            b.paths().collect::<Vec<_>>(),
            ["a.rfml", "b/small.css", "empty.txt"]
        );
        assert_eq!(b.raw_size(), files.iter().map(|f| f.1.len()).sum::<usize>());
        assert_eq!(compress, b.stored_size() < b.raw_size() / 5);
        // Small files are stored and borrowed.
        assert!(matches!(
            b.get("b/small.css"),
            Some(Cow::Borrowed(b"a { }"))
        ));
        assert_eq!(b.get("a.rfml").unwrap(), files[1].1.as_slice());
        assert!(b.contains("empty.txt"));
        assert!(!b.contains("b"));
        assert!(b.get("missing").is_none());
    }
}

#[test]
fn static_rfb() {
    let bytes: &'static [u8] = write_rfb(&sample(), true).leak();
    let b = Bundle::from_static_rfb(bytes).unwrap();
    assert_eq!(b.len(), 3);
    assert_eq!(b.get("a.rfml").unwrap(), sample()[1].1.as_slice());
}

#[test]
fn empty_archive() {
    let bytes = write_rfb(&[], true);
    assert_eq!(bytes, b"RFB1\0\0\0\0");
    let b = Bundle::from_rfb(bytes).unwrap();
    assert!(b.is_empty());
}

/// Hand-written archive with the given index records and data.
fn archive(recs: &[(&str, u8, u32, u32)], data: &[u8]) -> Vec<u8> {
    let mut out = b"RFB1".to_vec();
    out.extend_from_slice(&(recs.len() as u32).to_le_bytes());
    for &(p, m, raw, stored) in recs {
        out.extend_from_slice(&(p.len() as u16).to_le_bytes());
        out.extend_from_slice(p.as_bytes());
        out.push(m);
        out.extend_from_slice(&raw.to_le_bytes());
        out.extend_from_slice(&stored.to_le_bytes());
    }
    out.extend_from_slice(data);
    out
}

fn err(bytes: Vec<u8>) -> String {
    let e = Bundle::from_rfb(bytes.clone()).err().expect("should fail");
    assert_eq!(read_rfb(&bytes).err().as_deref(), Some(e.as_str()));
    e
}

#[test]
fn corrupt_archives() {
    let good = write_rfb(&sample(), true);
    // Every cut is rejected.
    for n in 0..good.len() {
        assert!(Bundle::from_rfb(good[..n].to_vec()).is_err(), "cut at {n}");
    }
    assert!(err(b"RFB2\0\0\0\0".to_vec()).contains("magic"));
    assert!(err(archive(&[("a", 0, 3, 3)], b"ab")).contains("truncated"));
    assert!(err(archive(&[("a", 0, 3, 3)], b"abcd")).contains("unexpected bytes"));
    assert!(err(archive(&[("a", 0, 3, 2)], b"ab")).contains("raw length"));
    assert!(err(archive(&[("a", 7, 2, 2)], b"ab")).contains("unknown method"));
    assert!(err(archive(&[("a", 0, 1, 1), ("a", 0, 1, 1)], b"xy")).contains("duplicate"));
    assert!(
        err(archive(
            &[("b", 0, 1, 1), ("a", 0, 1, 1), ("b", 0, 1, 1)],
            b"xyz"
        ))
        .contains("duplicate")
    );
    for bad in ["../x", "a/../x", "/abs", "a\\b", "a//b", "./a", "", "a/"] {
        assert!(
            err(archive(&[(bad, 0, 1, 1)], b"x")).contains("path"),
            "{bad:?}"
        );
    }
    let mut huge = b"RFB1".to_vec();
    huge.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(err(huge).contains("file count"));
    let mut not_utf8 = archive(&[("ab", 0, 1, 1)], b"x");
    not_utf8[10] = 0xFF;
    assert!(err(not_utf8).contains("UTF-8"));
    // Broken deflate data: the index is fine, reading fails.
    let bytes = archive(&[("a", DEFLATE, 100, 3)], b"\xFF\xFF\xFF");
    assert!(Bundle::from_rfb(bytes.clone()).unwrap().get("a").is_none());
    assert!(read_rfb(&bytes).is_err());
}

#[test]
fn unsorted_archive_is_sorted() {
    let b = Bundle::from_rfb(archive(&[("b", 0, 1, 1), ("a", 0, 1, 1)], b"BA")).unwrap();
    assert_eq!(b.paths().collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(b.get("a").unwrap(), b"A".as_slice());
}

#[test]
fn write_c_output() {
    let files = sample();
    let n = write_rfb(&files, true).len();
    let c = write_c(&files, "my_assets", true);
    assert!(c.contains("const unsigned char my_assets[] = {"));
    assert!(c.contains(&format!("const unsigned long my_assets_size = {n};")));
    assert_eq!(c.matches("0x").count(), n);
    assert!(c.contains("0x52,0x46,0x42,0x31,")); // "RFB1"
}

#[test]
fn bundle_from_table() {
    static TEXT: &[u8] = b"hello hello hello hello hello hello hello hello hello hello";
    static PACKED: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let packed: &'static [u8] = PACKED.get_or_init(|| deflate::compress(TEXT));
    let table: &'static [Entry] = vec![
        ("z.txt", STORED, 2, b"zz".as_slice()),
        ("m/text.txt", DEFLATE, TEXT.len() as u32, packed),
        ("a.txt", STORED, 1, b"a".as_slice()),
        ("a.txt", STORED, 1, b"b".as_slice()),
    ]
    .leak();
    let b = Bundle::new(table);
    assert_eq!(
        b.paths().collect::<Vec<_>>(),
        ["a.txt", "m/text.txt", "z.txt"]
    );
    assert_eq!(b.get("a.txt").unwrap(), b"a".as_slice());
    assert!(matches!(b.get("m/text.txt"), Some(Cow::Owned(v)) if v == TEXT));
    assert!(matches!(b.get("z.txt"), Some(Cow::Borrowed(b"zz"))));
    assert_eq!(b.raw_size(), 3 + TEXT.len());
    assert_eq!(b.stored_size(), 3 + packed.len());

    // A sorted table is used in place.
    static SORTED: &[Entry] = &[("a", STORED, 1, b"1"), ("b", STORED, 1, b"2")];
    let b = Bundle::new(SORTED);
    assert!(matches!(&b.index, Index::Table(Cow::Borrowed(_))));
    assert_eq!(b.get("b").unwrap(), b"2".as_slice());
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rf-bundle-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn collect_walks_folders() {
    let d = temp_dir("collect");
    std::fs::create_dir_all(d.join("fonts/sub")).unwrap();
    std::fs::create_dir_all(d.join(".git")).unwrap();
    std::fs::write(d.join("app.css"), "x").unwrap();
    std::fs::write(d.join("fonts/sub/a.ttf"), "y").unwrap();
    std::fs::write(d.join(".hidden"), "h").unwrap();
    std::fs::write(d.join(".git/config"), "h").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&d, d.join("fonts/loop")).unwrap();
    let files = collect(&d).unwrap();
    let paths: Vec<_> = files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(paths, ["app.css", "fonts/sub/a.ttf"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn embed_writes_table() {
    let d = temp_dir("embed");
    let src = d.join("ui");
    let out = d.join("out");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(src.join("small.css"), "a {}").unwrap();
    std::fs::write(src.join("sub/big \"q\".txt"), "abc".repeat(5000)).unwrap();
    // SAFETY: no other test reads or writes OUT_DIR.
    unsafe { std::env::set_var("OUT_DIR", &out) };
    Embed::new(&src).symbol("UI").write("ui.rs").unwrap();
    let text = std::fs::read_to_string(out.join("ui.rs")).unwrap();
    assert!(text.starts_with(
        "// @generated by rf-bundle\npub static UI: &[(&str, u8, u32, &[u8])] = &[\n"
    ));
    assert!(text.contains(&format!(
        "(\"small.css\", 0, 4, include_bytes!({:?})),",
        src.join("small.css").to_str().unwrap()
    )));
    assert!(text.contains("(\"sub/big \\\"q\\\".txt\", 1, 15000, include_bytes!("));
    let blobs: Vec<_> = std::fs::read_dir(out.join("rf-bundle")).unwrap().collect();
    assert_eq!(blobs.len(), 1);
    std::fs::remove_dir_all(&d).unwrap();
}

/// `--compile-scripts`: the app's command writes the artifacts, they go
/// into the bundle under rf-script-cache/. (A shell stands in for the app.)
#[cfg(unix)]
#[test]
fn compiled_scripts_go_into_the_bundle() {
    let mut files = sample();
    let dir = std::env::temp_dir();
    let command = ["sh", "-c", "printf bytecode > \"$2/0123.rfsc\"; printf x > \"$2/notes.txt\"", "app"].map(String::from);
    assert_eq!(add_compiled_scripts(&mut files, &dir, &command), Ok(1));
    let b = Bundle::from_rfb(write_rfb(&files, true)).unwrap();
    assert_eq!(b.get("rf-script-cache/0123.rfsc").as_deref(), Some(&b"bytecode"[..]));
    assert!(!b.paths().any(|p| p.ends_with("notes.txt")), "only artifacts are added");
    let failing = ["sh", "-c", "exit 3", "app"].map(String::from);
    assert!(add_compiled_scripts(&mut files, &dir, &failing).unwrap_err().contains("did not build"));
}
