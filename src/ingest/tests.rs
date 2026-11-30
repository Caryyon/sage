//! Fixture-based tests for `load_document` and tests for `discover`.
//! Fixtures live in `tests/fixtures/ingest/`; everything written goes to temp dirs.

use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ingest")
        .join(name)
}

fn paths(doc: &Document) -> Vec<Vec<String>> {
    doc.sections
        .iter()
        .map(|s| s.heading_path.clone())
        .collect()
}

fn p(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn section<'a>(doc: &'a Document, path: &[&str]) -> &'a str {
    let want = p(path);
    &doc.sections
        .iter()
        .find(|s| s.heading_path == want)
        .unwrap_or_else(|| panic!("no section {want:?} in {:?}", paths(doc)))
        .text
}

fn all_text(doc: &Document) -> String {
    doc.sections
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Invariants every loaded document must satisfy.
fn check_invariants(doc: &Document, path: &Path, format: &str) {
    assert_eq!(doc.format, format);
    assert_eq!(
        Path::new(&doc.source),
        fs::canonicalize(path).unwrap().as_path()
    );
    assert!(Path::new(&doc.source).is_absolute());
    assert_eq!(doc.content_hash, content_hash(&fs::read(path).unwrap()));
    assert_eq!(doc.content_hash.len(), 64);
    assert!(doc
        .content_hash
        .chars()
        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
    assert!(!doc.title.is_empty());
    assert!(!doc.sections.is_empty());
    for s in &doc.sections {
        assert!(
            !s.text.trim().is_empty(),
            "empty section {:?}",
            s.heading_path
        );
        assert!(!s.text.contains("\n\n\n"), "triple newline in {:?}", s.text);
        for para in s.text.split("\n\n") {
            assert_eq!(para, para.trim(), "untrimmed paragraph {para:?}");
            assert!(!para.is_empty());
        }
        assert!(s
            .heading_path
            .iter()
            .all(|h| !h.is_empty() && h.trim() == h));
        assert!(
            !s.heading_path.contains(&doc.title),
            "title repeated in path {:?}",
            s.heading_path
        );
    }
}

#[test]
fn content_hash_is_sha256_hex() {
    assert_eq!(
        content_hash(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn format_for_path_is_case_insensitive() {
    assert_eq!(format_for_path(Path::new("a/B.MD")), Some("markdown"));
    assert_eq!(format_for_path(Path::new("x.Markdown")), Some("markdown"));
    assert_eq!(format_for_path(Path::new("x.text")), Some("text"));
    assert_eq!(format_for_path(Path::new("x.HTM")), Some("html"));
    assert_eq!(format_for_path(Path::new("x.pdf")), Some("pdf"));
    assert_eq!(format_for_path(Path::new("x.docx")), None);
    assert_eq!(format_for_path(Path::new("README")), None);
}

// ── Markdown ───────────────────────────────────────────────────────────────

#[test]
fn markdown_fixture() {
    let path = fixture("heron-deploy-guide.md");
    let doc = load_document(&path).unwrap();
    check_invariants(&doc, &path, "markdown");
    assert_eq!(doc.title, "Heron Deployment Guide");
    assert_eq!(
        paths(&doc),
        vec![
            p(&[]),
            p(&["Environments"]),
            p(&["Environments", "Staging"]),
            p(&["Environments", "Production"]),
            p(&["Rollback"]),
        ]
    );
    // Front matter is gone; the H1 title is not repeated.
    let all = all_text(&doc);
    assert!(
        !all.contains("platform-team") && !all.contains("tags:"),
        "{all}"
    );
    assert_eq!(
        section(&doc, &[]),
        "Heron is the internal job scheduler. This guide covers how to ship it."
    );
    // Emphasis and inline code stripped, link text kept, URL dropped, soft break joined.
    assert_eq!(
        section(&doc, &["Environments", "Staging"]),
        "Staging listens on port 7311 and deploys automatically from the main branch. See the dashboard for the current build."
    );
    assert!(!all.contains("dash.example.internal"));
    assert_eq!(
        section(&doc, &["Environments", "Production"]),
        "Production listens on port 7411. Deploys need an approved change ticket.\n\n\
Setting | Staging | Production\nPort | 7311 | 7411\nReplicas | 2 | 6"
    );
    assert_eq!(
        section(&doc, &["Rollback"]),
        "1. Pause the scheduler queue.\n\
2. Run the rollback script:\n  heronctl rollback --to previous\n  heronctl status\n\
3. Resume the queue.\n\n\
Expect the whole procedure to take about four minutes.\n\n\
Rollback flow diagram\n\n\
- Owners\n  - Primary: Ines Valdivia\n  - Backup: Tomasz Orlik"
    );
}

// ── HTML ───────────────────────────────────────────────────────────────────

#[test]
fn html_fixture() {
    let path = fixture("quarry-hill-choir.html");
    let doc = load_document(&path).unwrap();
    check_invariants(&doc, &path, "html");
    assert_eq!(doc.title, "Quarry Hill Community Choir - TownWiki");
    assert_eq!(
        paths(&doc),
        vec![
            p(&[]),
            p(&["Rehearsals"]),
            p(&["Rehearsals", "Sectionals"]),
            p(&["Fees"]),
            p(&["Concerts"])
        ]
    );
    assert_eq!(
        section(&doc, &[]),
        "The Quarry Hill Community Choir is an un-auditioned choir founded in 1994. About 60 singers meet in the Methodist hall on Fennel Street."
    );
    assert!(section(&doc, &["Rehearsals"]).contains("The musical director is Hollis Penrose, who"));
    assert_eq!(
        section(&doc, &["Fees"]),
        "Membership | Cost per term\nAdult | £45\nStudent | £20"
    );
    assert_eq!(
        section(&doc, &["Concerts"]),
        "The winter concert is held on the second Saturday of December at St Aldhelm's church.\n\n\
- Doors open at 18:30\n- Tickets cost £8 & children go free"
    );
    let all = all_text(&doc);
    for noise in [
        "shared notebook",  // site header
        "Recent changes",   // link bar
        "Clubs",            // nav menu and breadcrumbs
        "Sponsored",        // sidebar
        "Upload file",      // sidebar links
        "Contents",         // table of contents
        "edit",             // wiki edit links
        "cookies",          // cookie banner
        "Accept",           // button
        "Creative Commons", // footer
        "Privacy",          // footer links
        "tracking",         // script
        "float",            // style
    ] {
        assert!(!all.contains(noise), "{noise:?} leaked: {all}");
    }
}

// ── Plain text ─────────────────────────────────────────────────────────────

#[test]
fn text_memo_fixture() {
    let path = fixture("lab-move-memo.txt");
    let doc = load_document(&path).unwrap();
    check_invariants(&doc, &path, "text");
    assert_eq!(doc.title, "Lab relocation memo");
    assert_eq!(paths(&doc), vec![p(&[]), p(&["FREEZER SPACE"])]);
    assert_eq!(
        section(&doc, &[]),
        "To: All research staff\nFrom: Priya Raman, Facilities\nDate: 14 April 2027\n\n\
The wet lab will move from the old annexe to the second floor of the Corrin Building over the weekend of 22 and 23 May. \
Please make sure every sample in the shared freezers carries your initials and a date, because unlabelled samples will be discarded before the move.\n\n\
Before you leave on Friday 21 May:\n- empty your bench drawers into the grey crates\n- log out of the plate reader and the spectrometer\n\
- return borrowed pipettes to the stores counter"
    );
    assert_eq!(
        section(&doc, &["FREEZER SPACE"]),
        "The new cold room has six upright freezers. Space is allocated by group, and Dr. Okonkwo's group gets the two freezers nearest the door \
because they hold the long-term cell lines.\n\n\
Questions go to the facilities desk on extension 4471.\n\n\
Priya Raman\nFacilities Manager"
    );
}

#[test]
fn gutenberg_fixture() {
    let path = fixture("gutenberg-lighthouse-keeper.txt");
    let doc = load_document(&path).unwrap();
    check_invariants(&doc, &path, "text");
    assert_eq!(
        doc.title,
        "The Lighthouse Keeper's Almanac by Marguerite Ashdown"
    );
    assert_eq!(
        paths(&doc),
        vec![
            p(&[]),
            p(&["CHAPTER I. The Lamp Room"]),
            p(&["CHAPTER II. Storm Signals"]),
            p(&["CHAPTER III. The Relief Boat"]),
        ]
    );
    let all = all_text(&doc);
    for gone in [
        "Project Gutenberg",
        "gutenberg.org",
        "LICENSE",
        "Produced by",
        "[Illustration]",
        "_bitterly_",
        "Release date",
    ] {
        assert!(!all.contains(gone), "{gone:?} should be stripped: {all}");
    }
    // The contents list stays as text in the front matter, one entry per line.
    assert!(
        section(&doc, &[]).contains("CHAPTER I. The Lamp Room\nCHAPTER II. Storm Signals"),
        "{}",
        section(&doc, &[])
    );
    let ch1 = section(&doc, &["CHAPTER I. The Lamp Room"]);
    assert!(
        ch1.starts_with(
            "The lamp at Gullstone Point was lit each evening at the exact minute of sunset, and the keeper wrote the time in the log in red ink."
        ),
        "{ch1}"
    );
    assert!(ch1.contains("complained bitterly about the stairs"));
    assert_eq!(ch1.split("\n\n").count(), 2);
    assert!(section(&doc, &["CHAPTER III. The Relief Boat"]).ends_with("THE END"));
}

#[test]
fn gutenberg_without_markers_is_plain_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    fs::write(
        &path,
        "Short notes\n\nCHAPTER 1 is mentioned once here and goes nowhere at all.\n",
    )
    .unwrap();
    let doc = load_document(&path).unwrap();
    assert_eq!(doc.title, "Short notes");
    assert_eq!(paths(&doc), vec![p(&[])]);
}

// ── PDF ────────────────────────────────────────────────────────────────────

#[test]
fn pdf_fixture() {
    let path = fixture("oven-care-guide.pdf");
    let doc = load_document(&path).unwrap();
    check_invariants(&doc, &path, "pdf");
    assert_eq!(doc.title, "Harbour Light Bakery Oven Care Guide");
    assert_eq!(
        paths(&doc),
        vec![
            p(&["Daily Checks"]),
            p(&["Weekly Cleaning"]),
            p(&["Weekly Cleaning", "Descaling the Steam System"]),
            p(&["Faults and Contacts"]),
            p(&["Shutdown and Night Mode"]),
            p(&["Shutdown and Night Mode", "Holiday Closures"]),
            p(&["Shutdown and Night Mode", "Record Keeping"]),
        ]
    );
    assert_eq!(
        section(&doc, &["Daily Checks"]),
        "Before the first bake, the shift lead checks the deck oven’s door seals for cracks and confirms that the steam injector \
reaches 0.8 bar within ninety seconds of the call button being pressed. A slower response usually means limescale in the injector nozzle.\n\n\
The proving cabinet should hold 36 degrees and 80 percent humidity. Record both readings in the green logbook kept beside the flour store, \
together with the time and your initials."
    );
    let weekly = section(&doc, &["Weekly Cleaning"]);
    assert!(
        weekly.ends_with(
            "- Wipe the glass with the blue cloth only\n- Vacuum the vent grilles above the decks\n- Check that the extraction fan runs quietly"
        ),
        "{weekly}"
    );
    assert!(section(&doc, &["Faults and Contacts"])
        .contains("call Brennock Ovens on 0161 555 0193, quoting service contract BL-7741."));
    // The page break between "comes on." and "The baker ..." is a paragraph break, and the
    // page-number footers are gone.
    let night = section(&doc, &["Shutdown and Night Mode"]);
    assert_eq!(night.split("\n\n").count(), 2, "{night}");
    assert!(night
        .split("\n\n")
        .nth(1)
        .unwrap()
        .starts_with("The baker who closes the shop"));
    for s in &doc.sections {
        for line in s.text.lines() {
            assert!(
                line.trim().parse::<u32>().is_err(),
                "page number left: {line:?}"
            );
        }
    }
}

/// A minimal PDF with one page whose content draws a filled rectangle and no text, like a
/// scanned page. With `media_box = false` the page lacks its required /MediaBox, which makes
/// pdf-extract panic.
fn tiny_pdf(media_box: bool) -> Vec<u8> {
    let content = "0 0 1 rg 10 10 100 100 re f\n";
    let mb = if media_box {
        "/MediaBox [0 0 612 792] "
    } else {
        ""
    };
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R {mb}/Contents 4 0 R /Resources << >> >>"),
        format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[test]
fn pdf_without_text_is_no_text_with_ocr_hint() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.pdf");
    fs::write(&path, tiny_pdf(true)).unwrap();
    match load_document(&path) {
        Err(IngestError::NoText { path: p, reason }) => {
            assert_eq!(p, path);
            assert!(reason.contains("OCR"), "{reason}");
        }
        other => panic!("expected NoText, got {other:?}"),
    }
}

#[test]
fn pdf_extractor_panic_becomes_parse_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.pdf");
    fs::write(&path, tiny_pdf(false)).unwrap();
    match load_document(&path) {
        Err(IngestError::Parse { reason, .. }) => assert!(reason.contains("crashed"), "{reason}"),
        other => panic!("expected Parse, got {other:?}"),
    }
    // The process (and this thread) carry on normally afterwards.
    assert!(load_document(&fixture("oven-care-guide.pdf")).is_ok());
}

#[test]
fn garbage_pdf_is_parse_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fake.pdf");
    fs::write(&path, b"this is not a pdf").unwrap();
    assert!(matches!(
        load_document(&path),
        Err(IngestError::Parse { .. })
    ));
}

// ── Errors ─────────────────────────────────────────────────────────────────

#[test]
fn error_variants_carry_path_and_reason() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();

    let bin = d.join("image.txt");
    fs::write(&bin, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    let e = load_document(&bin).unwrap_err();
    assert!(matches!(e, IngestError::Binary { .. }), "{e:?}");
    assert_eq!(e.path(), bin.as_path());
    assert!(e.to_string().starts_with(&bin.display().to_string()));
    assert!(e.reason().contains("binary"));

    let docx = d.join("report.docx");
    fs::write(&docx, b"PK").unwrap();
    let e = load_document(&docx).unwrap_err();
    assert!(matches!(e, IngestError::Unsupported { .. }), "{e:?}");
    assert!(
        e.reason().contains(".docx") && e.reason().contains(".md"),
        "{}",
        e.reason()
    );

    let empty = d.join("empty.md");
    fs::write(&empty, "\n\n   \n").unwrap();
    assert!(matches!(
        load_document(&empty),
        Err(IngestError::NoText { .. })
    ));

    let bad = d.join("bad.txt");
    let mut bytes = "é".as_bytes().to_vec();
    bytes.extend(std::iter::repeat_n(&b"ab\xC3"[..], 50).flatten());
    fs::write(&bad, bytes).unwrap();
    assert!(matches!(
        load_document(&bad),
        Err(IngestError::Encoding { .. })
    ));

    let missing = d.join("missing.md");
    let e = load_document(&missing).unwrap_err();
    assert!(matches!(e, IngestError::Io { .. }));
    assert!(std::error::Error::source(&e).is_some());

    let big = d.join("big.txt");
    fs::File::create(&big)
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap(); // sparse
    let e = load_document(&big).unwrap_err();
    assert!(matches!(e, IngestError::TooLarge { .. }), "{e:?}");
    assert!(e.reason().contains("50 MB"), "{}", e.reason());

    assert!(matches!(
        load_document(d),
        Err(IngestError::Unsupported { .. })
    ));
}

#[test]
fn latin1_text_file_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("menu.txt");
    fs::write(
        &path,
        b"Caf\xE9 menu\n\nCr\xE8me br\xFBl\xE9e costs four euros.\n",
    )
    .unwrap();
    let doc = load_document(&path).unwrap();
    assert_eq!(doc.title, "Café menu");
    assert_eq!(doc.sections[0].text, "Crème brûlée costs four euros.");
}

#[test]
fn one_line_file_keeps_its_line_as_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.txt");
    fs::write(&path, "Buy oat milk on Tuesday\n").unwrap();
    let doc = load_document(&path).unwrap();
    assert_eq!(doc.title, "Buy oat milk on Tuesday");
    assert_eq!(doc.sections.len(), 1);
    assert_eq!(doc.sections[0].text, "Buy oat milk on Tuesday");
}

#[test]
fn title_falls_back_to_file_stem() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain-notes.md");
    fs::write(&path, "Just a paragraph with no heading at all.\n").unwrap();
    let doc = load_document(&path).unwrap();
    assert_eq!(doc.title, "plain-notes");
    assert_eq!(paths(&doc), vec![p(&[])]);
}

#[test]
fn same_bytes_same_hash_and_symlink_source_is_canonical() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.md");
    fs::write(&a, "# A\n\ntext\n").unwrap();
    let doc1 = load_document(&a).unwrap();
    let doc2 = load_document(&a).unwrap();
    assert_eq!(doc1, doc2);
    #[cfg(unix)]
    {
        let link = dir.path().join("link.md");
        std::os::unix::fs::symlink(&a, &link).unwrap();
        let via_link = load_document(&link).unwrap();
        assert_eq!(via_link.source, doc1.source);
    }
    fs::write(&a, "# A\n\ntext changed\n").unwrap();
    assert_ne!(load_document(&a).unwrap().content_hash, doc1.content_hash);
}

// ── discover ───────────────────────────────────────────────────────────────

struct Tree {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

fn tree() -> Tree {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("docs");
    let w = |rel: &str, body: &str| {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    w("a.md", "# A");
    w("b.TXT", "b");
    w("c.docx", "c");
    w(".hidden.md", "h");
    w(".git/x.md", "x");
    w(".obsidian/y.md", "y");
    w("target/t.md", "t");
    w("node_modules/pkg/readme.md", "n");
    w("sub/d.html", "<p>d</p>");
    w("sub/deeper/e.pdf", "%PDF");
    w("sub/f.markdown", "f");
    fs::File::create(root.join("huge.txt"))
        .unwrap()
        .set_len(MAX_FILE_BYTES + 1)
        .unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("sub"), root.join("link-to-sub")).unwrap();
        std::os::unix::fs::symlink(root.join("a.md"), root.join("link-to-a.md")).unwrap();
        std::os::unix::fs::symlink(root.join("nowhere.md"), root.join("broken.md")).unwrap();
    }
    let root = fs::canonicalize(&root).unwrap();
    Tree { _dir: dir, root }
}

fn rels(root: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned())
        .collect()
}

fn reason_for<'a>(d: &'a Discovery, root: &Path, rel: &str) -> Option<&'a SkipReason> {
    d.skipped
        .iter()
        .find(|s| s.path == root.join(rel))
        .map(|s| &s.reason)
}

#[test]
fn discover_non_recursive_takes_direct_files_only() {
    let t = tree();
    let d = discover_with_skips(std::slice::from_ref(&t.root), false);
    // link-to-a.md resolves to a.md and is not listed twice.
    assert_eq!(rels(&t.root, &d.files), vec!["a.md", "b.TXT"]);
    assert_eq!(
        reason_for(&d, &t.root, "sub"),
        Some(&SkipReason::NotRecursive)
    );
    assert_eq!(
        reason_for(&d, &t.root, "c.docx"),
        Some(&SkipReason::Unsupported)
    );
    assert_eq!(
        reason_for(&d, &t.root, ".hidden.md"),
        Some(&SkipReason::Hidden)
    );
    assert_eq!(reason_for(&d, &t.root, ".git"), Some(&SkipReason::Hidden));
    assert_eq!(
        reason_for(&d, &t.root, "target"),
        Some(&SkipReason::IgnoredDirectory)
    );
    assert_eq!(
        reason_for(&d, &t.root, "node_modules"),
        Some(&SkipReason::IgnoredDirectory)
    );
    assert!(
        matches!(reason_for(&d, &t.root, "huge.txt"), Some(SkipReason::TooLarge { bytes }) if *bytes == MAX_FILE_BYTES + 1)
    );
    #[cfg(unix)]
    {
        assert_eq!(
            reason_for(&d, &t.root, "link-to-sub"),
            Some(&SkipReason::SymlinkedDirectory)
        );
        assert!(matches!(
            reason_for(&d, &t.root, "broken.md"),
            Some(SkipReason::Unreadable(_))
        ));
    }
    assert_eq!(discover(std::slice::from_ref(&t.root), false), d.files);
}

#[test]
fn discover_recursive_walks_subdirectories_sorted() {
    let t = tree();
    let files = discover(std::slice::from_ref(&t.root), true);
    assert_eq!(
        rels(&t.root, &files),
        vec![
            "a.md",
            "b.TXT",
            "sub/d.html",
            "sub/deeper/e.pdf",
            "sub/f.markdown"
        ]
    );
    // Symlinked directories are not followed: nothing under link-to-sub.
    assert!(files
        .iter()
        .all(|f| !f.to_string_lossy().contains("link-to-sub")));
    // Deterministic and independent of argument order; overlapping arguments are de-duplicated.
    let again = discover(
        &[
            t.root.join("sub/d.html"),
            t.root.clone(),
            t.root.join("a.md"),
        ],
        true,
    );
    assert_eq!(again, files);
    assert!(files.iter().all(|f| f.is_absolute()));
}

#[test]
fn discover_skips_binary_text_files_but_not_utf16() {
    let dir = tempfile::tempdir().unwrap();
    let d = fs::canonicalize(dir.path()).unwrap();
    fs::write(d.join("photo.txt"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "UTF-16 notes".encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    fs::write(d.join("notes16.txt"), &utf16).unwrap();
    // PDFs are binary by nature and are not sniffed.
    fs::write(d.join("scan.pdf"), b"%PDF-1.4\n\x00\x01binary").unwrap();
    let found = discover_with_skips(std::slice::from_ref(&d), false);
    assert_eq!(rels(&d, &found.files), vec!["notes16.txt", "scan.pdf"]);
    assert_eq!(
        reason_for(&found, &d, "photo.txt"),
        Some(&SkipReason::Binary)
    );
    let doc = load_document(&d.join("notes16.txt")).unwrap();
    assert_eq!(doc.title, "UTF-16 notes");
}

#[test]
fn discover_honours_explicit_arguments() {
    let t = tree();
    // A hidden file named explicitly is taken; so is an ignored directory named explicitly.
    assert_eq!(
        rels(&t.root, &discover(&[t.root.join(".hidden.md")], false)),
        vec![".hidden.md"]
    );
    assert_eq!(
        rels(&t.root, &discover(&[t.root.join("target")], false)),
        vec!["target/t.md"]
    );
    // Explicit unsupported / missing / too-large paths are reported.
    let d = discover_with_skips(
        &[
            t.root.join("c.docx"),
            t.root.join("missing.md"),
            t.root.join("huge.txt"),
        ],
        false,
    );
    assert!(d.files.is_empty());
    assert_eq!(d.skipped.len(), 3);
    assert_eq!(d.skipped[0].reason, SkipReason::Unsupported);
    assert_eq!(d.skipped[1].reason, SkipReason::NotFound);
    assert!(matches!(d.skipped[2].reason, SkipReason::TooLarge { .. }));
    assert!(d.skipped[0].reason.to_string().contains("unsupported"));
}

#[cfg(unix)]
#[test]
fn discover_skips_unreadable_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("secret.md");
    fs::write(&f, "x").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&f).is_ok() {
        return; // running as root: permissions don't apply
    }
    let d = discover_with_skips(&[dir.path().to_path_buf()], false);
    assert!(d.files.is_empty());
    assert!(matches!(d.skipped[0].reason, SkipReason::Unreadable(_)));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
}

// ── Robustness: no parser panics on arbitrary input ────────────────────────

mod no_panic {
    use super::super::{html, markdown, normalize_sections, pdf, text};
    use proptest::prelude::*;

    /// Fragments that exercise the parsers' special cases, glued together at random.
    fn doc_text() -> impl Strategy<Value = String> {
        let token = prop_oneof![
            Just("\n".to_string()),
            Just("\n\n".to_string()),
            Just("\r\n".to_string()),
            Just("# Heading\n".to_string()),
            Just("## ".to_string()),
            Just("---\n".to_string()),
            Just("+++\n".to_string()),
            Just("title: \"T\"\n".to_string()),
            Just("- item ".to_string()),
            Just("1. ".to_string()),
            Just("| a | b |\n|---|---|\n| 1 | 2 |\n".to_string()),
            Just("```\ncode\n".to_string()),
            Just("<div class=\"ünav sidebar\">".to_string()),
            Just("</div>".to_string()),
            Just("<p>".to_string()),
            Just("<h1>".to_string()),
            Just("</h1><h3>x</h3>".to_string()),
            Just("<ul><li>a<ol start=\"x\"><li>b".to_string()),
            Just("<table><tr><td>c</td><table>".to_string()),
            Just("<dl><dd>d</dd><dt>t</dt>".to_string()),
            Just("<script>x</script>".to_string()),
            Just("CHAPTER I.\n".to_string()),
            Just("Chapter IV.]\n".to_string()),
            Just("*** START OF THE PROJECT GUTENBERG EBOOK ß ***\n".to_string()),
            Just("*** END OF THE PROJECT GUTENBERG EBOOK X ***\n".to_string()),
            Just("Title: T\nAuthor: A\n".to_string()),
            Just("KEY DATES\n\n".to_string()),
            Just("2.1 Scope\n\n".to_string()),
            Just("=====\n".to_string()),
            Just("To: x\n".to_string()),
            Just("_it_ ".to_string()),
            Just("ü ß é \u{a0}\u{ad}\t".to_string()),
            "[ -~]{0,30}",
            "\\PC{0,12}",
        ];
        prop::collection::vec(token, 0..40).prop_map(|v| v.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

        #[test]
        fn text_parsers_never_panic(s in doc_text()) {
            for parsed in [text::parse(&s), markdown::parse(&s), html::parse(&s)] {
                for sec in normalize_sections(parsed.sections) {
                    prop_assert!(!sec.text.trim().is_empty());
                    prop_assert!(sec.heading_path.iter().all(|h| !h.is_empty()));
                }
            }
        }

        #[test]
        fn pdf_parser_never_panics(body in prop::collection::vec(any::<u8>(), 0..400)) {
            let mut bytes = b"%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_vec();
            bytes.extend(body);
            let _ = pdf::parse(&bytes);
        }
    }
}
