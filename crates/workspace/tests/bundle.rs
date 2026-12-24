//! Log bundles: an archive from outside is unpacked into an agent's folder, and never anywhere else.

use flate2::write::{DeflateEncoder, GzEncoder};
use flate2::Compression;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use switchyard_proto::bundle::{Bundle, BundleState, LeftOutReason};
use switchyard_workspace::bundle::{reserve, run, Control, Limits};

struct World {
    dir: tempfile::TempDir,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("agent")).unwrap();
        std::fs::create_dir_all(dir.path().join("in")).unwrap();
        World { dir }
    }
    fn agent(&self) -> PathBuf {
        self.dir.path().join("agent")
    }
    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.dir.path().join("in").join(name);
        std::fs::write(&path, content).unwrap();
        path
    }
    fn unpack_within(&self, name: &str, content: &[u8], limits: Limits) -> Bundle {
        let source = self.file(name, content);
        let reserved = reserve(self.agent().to_str().unwrap(), &source, name).unwrap();
        let cancel = AtomicBool::new(false);
        let control = Control {
            cancel: &cancel,
            report: &|_| {},
        };
        run(reserved, "b1", limits, control)
    }
    fn unpack(&self, name: &str, content: &[u8]) -> Bundle {
        self.unpack_within(name, content, Limits::default())
    }
    /// The bytes of a file of the bundle.
    fn read(&self, bundle: &Bundle, path: &str) -> Vec<u8> {
        std::fs::read(self.agent().join(&bundle.path).join(path)).unwrap()
    }
    /// Every file of the bundle but its summary, relative to it.
    fn files(&self, bundle: &Bundle) -> Vec<String> {
        let root = self.agent().join(&bundle.path);
        let mut found = tree(&root);
        found.retain(|f| f != "SUMMARY.md");
        found
    }
    /// Everything that is not below the agent's bundles or among the inputs.
    fn outside(&self) -> Vec<String> {
        let mut found = tree(self.dir.path());
        found.retain(|f| !f.starts_with("in/") && !f.starts_with("agent/.switchyard/bundles/"));
        found
    }
}

/// Files and links below a folder, sorted; links are not followed.
fn tree(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                open.push(entry.path());
            } else {
                let relative = entry.path().strip_prefix(root).unwrap().to_path_buf();
                found.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

fn left(bundle: &Bundle, reason: LeftOutReason) -> (u32, Vec<String>) {
    bundle
        .left_out
        .iter()
        .find(|l| l.reason == reason)
        .map_or((0, Vec::new()), |l| (l.count, l.names.clone()))
}

/// An entry of a zip that the test writes byte by byte, so that it can lie.
#[derive(Clone)]
struct Z {
    name: Vec<u8>,
    data: Vec<u8>,
    mode: u32,
    deflate: bool,
    declared: Option<u32>,
    flags: u16,
}

fn z(name: &str, data: &[u8]) -> Z {
    Z {
        name: name.as_bytes().to_vec(),
        data: data.to_vec(),
        mode: 0o100644,
        deflate: true,
        declared: None,
        flags: 0x800,
    }
}

fn zip(entries: &[Z]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let body = if e.deflate {
            let mut w = DeflateEncoder::new(Vec::new(), Compression::default());
            w.write_all(&e.data).unwrap();
            w.finish().unwrap()
        } else {
            e.data.clone()
        };
        let mut crc = flate2::Crc::new();
        crc.update(&e.data);
        let size = e.declared.unwrap_or(e.data.len() as u32);
        let method: u16 = if e.deflate { 8 } else { 0 };
        let at = out.len() as u32;
        let mut common = Vec::new();
        common.extend(20u16.to_le_bytes());
        common.extend(e.flags.to_le_bytes());
        common.extend(method.to_le_bytes());
        common.extend([0; 4]);
        common.extend(crc.sum().to_le_bytes());
        common.extend((body.len() as u32).to_le_bytes());
        common.extend(size.to_le_bytes());
        common.extend((e.name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(&e.name);
        out.extend(&body);
        central.extend(b"PK\x01\x02");
        central.extend(0x031eu16.to_le_bytes());
        central.extend(&common);
        central.extend([0; 6]);
        central.extend((e.mode << 16).to_le_bytes());
        central.extend(at.to_le_bytes());
        central.extend(&e.name);
    }
    let at = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06");
    out.extend([0; 4]);
    let count = entries.len().min(0xffff) as u16;
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// A tar entry with its name written as it is, which the writer of the crate would refuse.
fn tar_of(entries: &[(&str, tar::EntryType, &str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, kind, target, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.as_old_mut().linkname[..target.len()].copy_from_slice(target.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o4755);
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder.append(&header, *data).unwrap();
    }
    builder.into_inner().unwrap()
}

fn file_entry<'a>(name: &'a str, data: &'a [u8]) -> (&'a str, tar::EntryType, &'a str, &'a [u8]) {
    (name, tar::EntryType::Regular, "", data)
}

fn gz(data: &[u8]) -> Vec<u8> {
    let mut w = GzEncoder::new(Vec::new(), Compression::default());
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

#[test]
fn an_entry_with_dot_dot_is_left_out_and_nothing_is_written_outside() {
    for (name, content) in [
        (
            "a.zip",
            zip(&[
                z("../../out.txt", b"x"),
                z("a/../../b", b"x"),
                z("ok", b"y"),
            ]),
        ),
        (
            "a.tar",
            tar_of(&[
                file_entry("../../out.txt", b"x"),
                file_entry("a/../../b", b"x"),
                file_entry("ok", b"y"),
            ]),
        ),
    ] {
        let w = World::new();
        let b = w.unpack(name, &content);
        assert_eq!(b.state, BundleState::Ready, "{b:?}");
        assert_eq!(w.files(&b), ["ok"]);
        assert_eq!(left(&b, LeftOutReason::LeavesFolder).0, 2);
        assert_eq!(w.outside(), Vec::<String>::new());
    }
}

#[test]
fn an_absolute_name_is_left_out() {
    let w = World::new();
    let target = w.dir.path().join("abs.txt");
    let target = target.to_str().unwrap();
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z(target, b"x"),
            z("C:/w.txt", b"x"),
            z("\\\\host\\share", b"x"),
            z("ok", b"y"),
        ]),
    );
    assert_eq!(w.files(&b), ["ok"]);
    assert_eq!(left(&b, LeftOutReason::LeavesFolder).0, 3);
    assert_eq!(w.outside(), Vec::<String>::new());
}

#[test]
fn a_backslash_path_is_treated_as_a_path() {
    let w = World::new();
    let b = w.unpack(
        "a.zip",
        &zip(&[z("var\\log\\a.log", b"x"), z("..\\..\\out", b"x")]),
    );
    assert_eq!(w.files(&b), ["var/log/a.log"]);
    assert_eq!(left(&b, LeftOutReason::LeavesFolder).0, 1);
    assert_eq!(w.outside(), Vec::<String>::new());
}

#[test]
fn a_leading_dot_slash_of_tar_is_not_a_part() {
    let w = World::new();
    let b = w.unpack(
        "a.tar",
        &tar_of(&[
            ("./", tar::EntryType::Directory, "", b""),
            file_entry("./var/a.log", b"x"),
            file_entry("var/./b", b"x"),
        ]),
    );
    assert_eq!(w.files(&b), ["var/a.log"]);
    assert_eq!(left(&b, LeftOutReason::LeavesFolder).0, 1);
}

#[test]
fn a_symbolic_link_and_what_goes_through_it_are_left_out() {
    let w = World::new();
    let outside = w.dir.path().join("victim");
    std::fs::create_dir(&outside).unwrap();
    let to = outside.to_str().unwrap();
    let mut link = z("l", to.as_bytes());
    link.mode = 0o120777;
    let b = w.unpack("a.zip", &zip(&[link, z("l/passwd", b"mine")]));
    assert_eq!(left(&b, LeftOutReason::Link).1, ["l"]);
    // What goes through it is an ordinary file in an ordinary folder of the bundle.
    assert_eq!(w.files(&b), ["l/passwd"]);
    assert_eq!(tree(&outside), Vec::<String>::new());

    let w = World::new();
    let b = w.unpack(
        "a.tar",
        &tar_of(&[
            ("l", tar::EntryType::Symlink, "/", b""),
            file_entry("l/passwd", b"mine"),
        ]),
    );
    assert_eq!(left(&b, LeftOutReason::Link).0, 1);
    let root = w.agent().join(&b.path);
    assert!(!root.join("l").symlink_metadata().unwrap().is_symlink());
    assert_eq!(w.outside(), Vec::<String>::new());
}

#[test]
fn a_hard_link_and_a_device_are_left_out() {
    let w = World::new();
    std::fs::write(w.dir.path().join("secret"), "s").unwrap();
    let b = w.unpack(
        "a.tar",
        &tar_of(&[
            ("h", tar::EntryType::Link, "../../../../secret", b""),
            ("c", tar::EntryType::Char, "", b""),
            ("p", tar::EntryType::Fifo, "", b""),
            file_entry("ok", b"y"),
        ]),
    );
    assert_eq!(w.files(&b), ["ok"]);
    assert_eq!(left(&b, LeftOutReason::Link).0, 1);
    assert_eq!(left(&b, LeftOutReason::NotAFile).0, 2);
    let mut socket = z("s", b"");
    socket.mode = 0o140755;
    let b = w.unpack("b.zip", &zip(&[socket, z("ok", b"y")]));
    assert_eq!(left(&b, LeftOutReason::NotAFile).1, ["s"]);
}

#[test]
fn a_bomb_stops_at_the_size_limit_whatever_its_header_says() {
    let limits = Limits {
        file: 3 << 20,
        total: 5 << 20,
        ..Limits::default()
    };
    let zeros = vec![0u8; 8 << 20];
    let mut lying = z("big", &zeros);
    lying.declared = Some(1024);
    let w = World::new();
    let b = w.unpack_within("a.zip", &zip(&[lying, z("after", b"y")]), limits.clone());
    assert_eq!(b.state, BundleState::Ready);
    assert!(
        b.stopped.as_deref().unwrap().starts_with("stopped at 3 MB"),
        "{b:?}"
    );
    assert_eq!(
        std::fs::metadata(w.agent().join(&b.path).join("big"))
            .unwrap()
            .len(),
        3 << 20
    );
    assert_eq!(w.files(&b), ["big"]);
    assert_eq!(left(&b, LeftOutReason::OverLimit).0, 2);

    // Many files that are each small enough.
    let part = vec![0u8; 2 << 20];
    let entries: Vec<Z> = (0..5).map(|n| z(&format!("f{n}"), &part)).collect();
    let b = w.unpack_within("b.zip", &zip(&entries), limits.clone());
    assert_eq!(b.bytes, 5 << 20);
    assert_eq!(
        b.stopped.as_deref(),
        Some("stopped at 5 MB: 3 entries were not unpacked")
    );
    let written: u64 = w.files(&b).iter().map(|f| w.read(&b, f).len() as u64).sum();
    assert_eq!(written, 5 << 20);

    let b = w.unpack_within(
        "c.tar.gz",
        &gz(&tar_of(&[file_entry("big", &zeros)])),
        limits.clone(),
    );
    assert_eq!(b.bytes, 3 << 20);
    assert!(b.stopped.is_some());
    let b = w.unpack_within("d.log.gz", &gz(&zeros), limits);
    assert_eq!(b.bytes, 3 << 20);
    assert!(b.stopped.is_some());
}

#[test]
fn a_long_name_record_of_gigabytes_is_not_read_into_memory() {
    let w = World::new();
    // A "long name" that claims 3 MB, in front of an ordinary file.
    let name = vec![b'a'; 3 << 20];
    let content = tar_of(&[
        file_entry("first", b"y"),
        ("././@LongLink", tar::EntryType::GNULongName, "", &name),
        file_entry("second", b"y"),
    ]);
    let b = w.unpack("a.tar", &content);
    assert_eq!(w.files(&b), ["first"]);
    assert_eq!(
        b.stopped.as_deref(),
        Some("the archive is damaged after entry 1")
    );
}

#[test]
fn too_many_entries_stop_at_the_count() {
    let w = World::new();
    let entries: Vec<Z> = (0..100_000).map(|n| z(&format!("e{n}"), b"")).collect();
    let limits = Limits {
        entries: 20,
        ..Limits::default()
    };
    // The count at the end of a zip holds 16 bits; what is there is counted.
    let b = w.unpack_within("a.zip", &zip(&entries), limits.clone());
    assert_eq!(w.files(&b).len(), 20);
    assert_eq!(
        b.stopped.as_deref(),
        Some("stopped at 20 entries: 99,980 entries were not unpacked")
    );
    let names: Vec<String> = (0..30).map(|n| format!("e{n}")).collect();
    let entries: Vec<_> = names.iter().map(|n| file_entry(n, b"")).collect();
    let b = w.unpack_within("b.tar", &tar_of(&entries), limits);
    assert_eq!(w.files(&b).len(), 20);
    assert!(b
        .stopped
        .as_deref()
        .unwrap()
        .starts_with("stopped at 20 entries"));
}

#[test]
fn names_that_differ_in_case_get_a_number() {
    let w = World::new();
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z("Log/a.txt", b"1"),
            z("log/a.txt", b"2"),
            z("Log/A.txt", b"3"),
            z("caf\u{e9}", b"4"),
            z("cafe\u{301}", b"5"),
            z("summary.md", b"6"),
            z("x", b"7"),
            z("x/y", b"8"),
        ]),
    );
    let mut contents: Vec<Vec<u8>> = w.files(&b).iter().map(|f| w.read(&b, f)).collect();
    contents.sort();
    assert_eq!(contents, [b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8"]);
    assert_eq!(w.read(&b, "Log/a.txt"), b"1");
    assert_eq!(w.read(&b, "log-2/a.txt"), b"2");
    assert_eq!(w.read(&b, "Log/A-2.txt"), b"3");
    assert_eq!(w.read(&b, "summary-2.md"), b"6");

    // The same bundle dropped again gets its own folder.
    let again = w.unpack("a.zip", &zip(&[z("x", b"9")]));
    assert_eq!(again.name, "a-2");
    assert_eq!(again.path, ".switchyard/bundles/a-2");
}

#[test]
fn control_characters_in_a_name_are_replaced() {
    let w = World::new();
    let long = "é".repeat(2500);
    let deep = vec!["d"; 40].join("/");
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z("two\nlines\u{1b}.txt", b"x"),
            z(&long, b"x"),
            z(&deep, b"x"),
            z(".git/config", b"x"),
        ]),
    );
    let files = w.files(&b);
    assert!(files.contains(&"two_lines_.txt".to_string()), "{files:?}");
    assert!(files.contains(&"é".repeat(100)), "{files:?}");
    assert!(files.contains(&".git_/config".to_string()), "{files:?}");
    assert_eq!(left(&b, LeftOutReason::TooDeep).0, 1);
    assert_eq!(left(&b, LeftOutReason::TooDeep).1[0].len(), 79);
}

#[test]
fn nothing_unpacked_is_executable() {
    let w = World::new();
    let mut tool = z("bin/tool", b"#!/bin/sh\n");
    tool.mode = 0o104755;
    for (name, content) in [
        ("a.zip", zip(&[tool])),
        ("b.tar", tar_of(&[file_entry("bin/tool", b"#!/bin/sh\n")])),
    ] {
        let b = w.unpack(name, &content);
        let root = w.agent().join(&b.path);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&root.join("bin/tool")), 0o600);
        assert_eq!(mode(&root.join("bin")), 0o700);
        assert_eq!(mode(&root), 0o700);
    }
    assert_eq!(
        std::fs::read_to_string(w.agent().join(".switchyard/bundles/.gitignore")).unwrap(),
        "*\n"
    );
}

#[test]
fn a_gz_of_one_file_is_unpacked_and_an_inner_zip_is_not() {
    let w = World::new();
    let inner = zip(&[z("secret", b"x")]);
    let log = gz(b"one\ntwo\n");
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z("var/a.log.gz", &log),
            z("more.zip", &inner),
            z("x.tar.gz", &log),
        ]),
    );
    assert_eq!(
        w.files(&b),
        ["more.zip", "var/a.log", "var/a.log.gz", "x.tar.gz"]
    );
    assert_eq!(w.read(&b, "var/a.log"), b"one\ntwo\n");
    assert_eq!(
        left(&b, LeftOutReason::ArchiveInside).1,
        ["more.zip", "x.tar.gz"]
    );

    // Dropped by themselves.
    let b = w.unpack("app.log.gz", &log);
    assert_eq!(w.files(&b), ["app.log"]);
    let b = w.unpack("plain.log", b"ERROR here\n");
    assert_eq!(w.files(&b), ["plain.log"]);
    let b = w.unpack("t.tgz", &gz(&tar_of(&[file_entry("in/a", b"x")])));
    assert_eq!(w.files(&b), ["in/a"]);
}

#[test]
fn a_gz_in_a_renamed_folder_is_unpacked_beside_itself() {
    let w = World::new();
    let log = gz(b"in");
    // "log" is renamed to "log-2", a name that the archive has for another folder.
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z("Log/x", b"1"),
            z("log/z", b"2"),
            z("log-2/y", b"3"),
            z("log/a.gz", &log),
        ]),
    );
    let files = w.files(&b);
    let packed = files.iter().find(|f| f.ends_with("a.gz")).unwrap();
    assert_eq!(w.read(&b, packed.strip_suffix(".gz").unwrap()), b"in");
}

#[test]
fn a_damaged_archive_keeps_what_was_read() {
    let w = World::new();
    let whole = tar_of(&[file_entry("first", b"1"), file_entry("second", &[7; 4000])]);
    let b = w.unpack("a.tar", &whole[..2560]);
    assert_eq!(b.state, BundleState::Ready, "{b:?}");
    assert_eq!(
        b.stopped.as_deref(),
        Some("the archive is damaged after entry 1")
    );
    assert_eq!(w.read(&b, "first"), b"1");

    let mut broken = z("bad", &[9; 100]);
    broken.deflate = false;
    let mut content = zip(&[z("good", b"1"), broken]);
    let at = content.windows(100).position(|s| s == [9; 100]).unwrap();
    content[at] = 8;
    let b = w.unpack("b.zip", &content);
    assert_eq!(w.files(&b), ["good"]);
    assert_eq!(left(&b, LeftOutReason::Unreadable).1, ["bad"]);
}

#[test]
fn what_cannot_be_unpacked_is_given_as_it_is() {
    let mut secret = z("a", b"x");
    secret.flags |= 1;
    for (name, content) in [
        ("core.7z", b"7z\xbc\xaf\x27\x1c rest".to_vec()),
        ("core.tar.xz", b"\xfd7zXZ\0 rest".to_vec()),
        ("core.tar.zst", b"\x28\xb5\x2f\xfd rest".to_vec()),
        ("core.tar.bz2", b"BZh91AY rest".to_vec()),
        ("locked.zip", zip(&[secret])),
        ("cut.zip", zip(&[z("a", b"x")])[..20].to_vec()),
        ("junk.tar.gz", b"\x1f\x8bnot gzip at all".to_vec()),
    ] {
        let w = World::new();
        let b = w.unpack(name, &content);
        assert_eq!(b.state, BundleState::GivenAsIs, "{name}: {b:?}");
        assert_eq!(b.path, format!(".switchyard/attachments/{name}"));
        assert!(b.reason.as_deref().unwrap().ends_with('.'), "{b:?}");
        assert_eq!(std::fs::read(w.agent().join(&b.path)).unwrap(), content);
        assert_eq!((b.files, b.bytes), (1, content.len() as u64));
        assert_eq!(tree(&w.agent().join(".switchyard/bundles")), [".gitignore"]);
    }
}

#[test]
fn a_zip_made_by_the_zip_program_is_read() {
    let w = World::new();
    let src = w.dir.path().join("in/src");
    std::fs::create_dir_all(src.join("var")).unwrap();
    std::fs::write(src.join("var/a.log"), "line\n".repeat(1000)).unwrap();
    // `-fz` writes the 64-bit form.
    for (name, extra) in [("plain.zip", "-r"), ("big.zip", "-rfz")] {
        let made = std::process::Command::new("zip")
            .args([extra, "-q"])
            .arg(w.dir.path().join("in").join(name))
            .arg("var")
            .current_dir(&src)
            .status();
        let Ok(made) = made else { return };
        assert!(made.success());
        let content = std::fs::read(w.dir.path().join("in").join(name)).unwrap();
        let b = w.unpack(name, &content);
        assert_eq!(w.files(&b), ["var/a.log"], "{b:?}");
        assert_eq!(w.read(&b, "var/a.log").len(), 5000);
    }
}

#[test]
fn cancel_removes_what_was_written() {
    let w = World::new();
    let part = vec![0u8; 4 << 20];
    let entries: Vec<Z> = (0..8).map(|n| z(&format!("f{n}"), &part)).collect();
    let source = w.file("a.zip", &zip(&entries));
    let reserved = reserve(w.agent().to_str().unwrap(), &source, "a.zip").unwrap();
    let cancel = AtomicBool::new(false);
    // Cancelled as soon as something was written.
    let report = |b: &Bundle| {
        if b.done.is_some_and(|d| d > 0) {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let control = Control {
        cancel: &cancel,
        report: &report,
    };
    let b = run(reserved, "b1", Limits::default(), control);
    assert_eq!(b.state, BundleState::Cancelled);
    assert_eq!(tree(&w.agent()), [".switchyard/bundles/.gitignore"]);
    assert!(!w.agent().join(".switchyard/bundles/a").exists());
}

#[test]
fn a_folder_that_is_a_link_is_not_written_through() {
    let w = World::new();
    let elsewhere = w.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::create_dir(w.agent().join(".switchyard")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, w.agent().join(".switchyard/bundles")).unwrap();
    let source = w.file("a.zip", &zip(&[z("a", b"x")]));
    assert!(reserve(w.agent().to_str().unwrap(), &source, "a.zip").is_err());
    assert_eq!(tree(&elsewhere), Vec::<String>::new());
}

#[test]
fn what_is_refused_is_said() {
    let w = World::new();
    let agent = w.agent();
    let agent = agent.to_str().unwrap();
    let dir = w.dir.path().join("in");
    assert!(reserve(agent, &dir, "in")
        .err()
        .unwrap()
        .contains("not a file"));
    assert!(reserve(agent, &dir.join("none"), "none").is_err());
    let big = dir.join("big.zip");
    std::fs::File::create(&big)
        .unwrap()
        .set_len((1 << 30) + 1)
        .unwrap();
    let reason = reserve(agent, &big, "big.zip").err().unwrap();
    assert!(reason.contains("1 GB"), "{reason}");
}

#[test]
fn the_time_span_is_found_in_four_formats() {
    let w = World::new();
    let year = chrono::Datelike::year(&chrono::Utc::now());
    for (line, expected) in [
        (
            "2026-03-01T10:11:12.345+02:00 up",
            "2026-03-01T08:11:12Z".to_string(),
        ),
        (
            "Jan  2 09:14:02 host sshd: hi",
            format!("{year}-01-02T09:14:02Z"),
        ),
        (
            "1.2.3.4 - - [24/Feb/2026:09:14:02 +0100] \"GET /\" 200",
            "2026-02-24T08:14:02Z".to_string(),
        ),
        ("1767225600 started", "2026-01-01T00:00:00Z".to_string()),
        ("1767225600123 started", "2026-01-01T00:00:00Z".to_string()),
    ] {
        let b = w.unpack("t.log", format!("{line}\n").as_bytes());
        let seconds = |t: Option<chrono::DateTime<chrono::Utc>>| {
            t.map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        };
        assert_eq!(seconds(b.from), Some(expected.clone()), "{line}");
        assert_eq!(seconds(b.to), Some(expected), "{line}");
    }
    // The first and the last lines of a file much longer than what is read of it.
    let mut long = String::from("2026-01-01 00:00:00 a\n");
    long.push_str(&"nothing\n".repeat(40_000));
    long.push_str("2026-02-02 00:00:00 b\n");
    let b = w.unpack("long.log", long.as_bytes());
    assert!(b.from.unwrap() < b.to.unwrap(), "{b:?}");
    let b = w.unpack("none.log", b"hello\n");
    assert_eq!((b.from, b.to), (None, None));
    assert!(b.notes.iter().any(|n| n.contains("time")), "{b:?}");
}

#[test]
fn old_times_in_numbers_count_when_the_next_line_bears_them_out() {
    let w = World::new();
    let b = w.unpack("a.log", b"1234567890 a\n1234567891 b\n");
    assert!(b.from.is_some() && b.to.is_some(), "{b:?}");
    let b = w.unpack("b.log", b"1234567890 a\nb\n1000000001 c\n");
    assert_eq!((b.from, b.to), (None, None), "{b:?}");
}

#[test]
fn a_year_the_log_does_not_write_is_said() {
    let w = World::new();
    let b = w.unpack("a.log", b"Jan  1 10:00:00 host app: up\n");
    assert!(b.from.is_some());
    assert!(b.notes.iter().any(|n| n.contains("no year")), "{b:?}");
    let b = w.unpack("b.log", b"2026-01-01 10:00:00 up\n");
    assert!(!b.notes.iter().any(|n| n.contains("no year")), "{b:?}");
}

#[test]
fn error_lines_are_counted_by_file() {
    let w = World::new();
    let api = "ERROR a\nfatal: b\n[Critical] c\nwarn d\nWARNING e\nterror error_count\n\
               {\"level\":\"info\",\"msg\":\"no error\"}\n{\"severity\": \"ERROR\"}\n{\"level\":\"warn\"}\n";
    let b = w.unpack(
        "a.zip",
        &zip(&[
            z("var/log/api.log", api.as_bytes()),
            z("var/log/quiet.log", b"all well\n"),
            z("var/log/one.log", b"error\n"),
            z("core.bin", b"\0ERROR\n"),
            z("etc/deep/er/c`x`.conf", b"a=1\n"),
        ]),
    );
    let counted: Vec<(&str, u32, u32)> = b
        .errors
        .iter()
        .map(|e| (e.path.as_str(), e.errors, e.warnings))
        .collect();
    assert_eq!(
        counted,
        [("var/log/api.log", 4, 3), ("var/log/one.log", 1, 0)]
    );
    assert_eq!(b.files, 5);
    assert_eq!(b.largest[0].path, "var/log/api.log");
    let folders: Vec<(&str, u32)> = b
        .folders
        .iter()
        .map(|f| (f.path.as_str(), f.files))
        .collect();
    assert_eq!(folders, [("var/log", 3), (".", 1), ("etc/deep", 1)]);
    assert!(b.counted.is_none());
    let summary = String::from_utf8(w.read(&b, "SUMMARY.md")).unwrap();
    assert!(summary.contains("`var/log/api.log`"), "{summary}");
    assert!(summary.contains("``etc/deep/er/c`x`.conf``"), "{summary}");
}

const EVIL: &str = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\
                    \tfsmonitor = \"touch PWNED; false\"\n";

/// `git status` there, as a prompt of a shell runs it; true when the archive's command ran.
fn git_runs_it(dir: &Path) -> bool {
    let _ = std::process::Command::new("git")
        .args(["status"])
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    dir.join("PWNED").exists()
}

#[test]
fn a_bare_repository_in_an_archive_does_not_become_one() {
    // What is tested against: git does run it from a folder laid out like this.
    let control = tempfile::tempdir().unwrap();
    for dir in ["objects", "refs"] {
        std::fs::create_dir(control.path().join(dir)).unwrap();
    }
    std::fs::write(control.path().join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(control.path().join("config"), EVIL).unwrap();
    assert!(git_runs_it(control.path()));

    // The order in an archive is free: HEAD comes before and after what makes it matter.
    for (name, head_first) in [("a.zip", true), ("b.zip", false)] {
        let w = World::new();
        let mut entries = vec![
            z("config", EVIL.as_bytes()),
            z("objects/x", b""),
            z("refs/x", b""),
            z("sub/dir/config", EVIL.as_bytes()),
            z("sub/dir/objects/x", b""),
            z("sub/dir/refs/x", b""),
        ];
        let heads = [
            z("HEAD", b"ref: refs/heads/main\n"),
            z("sub/dir/HEAD", b"ref: refs/heads/main\n"),
        ];
        match head_first {
            true => entries.splice(0..0, heads).for_each(drop),
            false => entries.extend(heads),
        }
        let b = w.unpack(name, &zip(&entries));
        let root = w.agent().join(&b.path);
        for dir in [root.clone(), root.join("sub/dir")] {
            assert!(!dir.join("HEAD").exists(), "{b:?}");
            assert!(dir.join("HEAD_").is_file(), "{b:?}");
            assert!(!git_runs_it(&dir));
        }
        assert!(b.notes.iter().any(|n| n.contains("HEAD_")), "{b:?}");
        let summary = String::from_utf8(w.read(&b, "SUMMARY.md")).unwrap();
        assert!(summary.contains("HEAD_"), "{summary}");
    }
}

#[test]
fn a_git_folder_that_borrows_another_one_or_differs_in_case_is_disarmed() {
    let w = World::new();
    let b = w.unpack(
        "a.zip",
        &zip(&[
            // A folder whose objects and refs are elsewhere.
            z("wt/HEAD", b"ref: refs/heads/main\n"),
            z("wt/commondir", b"../common\n"),
            z("wt/gitdir", b"/nowhere/.git\n"),
            z("common/config", EVIL.as_bytes()),
            z("common/objects/x", b""),
            z("common/refs/x", b""),
            // What a disk that folds case takes for the names git asks for.
            z("low/head", b"ref: refs/heads/main\n"),
            z("low/OBJECTS/x", b""),
            z("low/ref\u{17f}/x", b""),
            z("low/config", EVIL.as_bytes()),
        ]),
    );
    let root = w.agent().join(&b.path);
    for dir in ["wt", "low"] {
        assert!(!root.join(dir).join("HEAD").exists(), "{dir}: {b:?}");
        assert!(!git_runs_it(&root.join(dir)));
    }
    assert!(root.join("low/head_").is_file());

    // A HEAD by itself is a file as any other, and a name that is taken is not written over.
    let b = w.unpack(
        "b.zip",
        &zip(&[
            z("a/HEAD", b"1"),
            z("b/HEAD", b"2"),
            z("b/HEAD_", b"3"),
            z("b/objects/x", b""),
            z("b/refs/x", b""),
        ]),
    );
    assert_eq!(w.read(&b, "a/HEAD"), b"1");
    assert_eq!(w.read(&b, "b/HEAD_"), b"3");
    assert_eq!(w.read(&b, "b/HEAD_-2"), b"2");
    assert!(!w.agent().join(&b.path).join("b/HEAD").exists());
}

#[test]
fn what_is_deleted_on_cancel_is_never_reached_through_a_link() {
    let w = World::new();
    // A folder of the owner with the same names as the bundle's.
    let victim = w.dir.path().join("in/victim");
    std::fs::create_dir_all(victim.join("a")).unwrap();
    std::fs::write(victim.join("a/precious"), "x").unwrap();
    let source = w.file("a.zip", &zip(&[z("one", b"1"), z("two", b"2")]));
    let reserved = reserve(w.agent().to_str().unwrap(), &source, "a.zip").unwrap();
    let bundles = w.agent().join(".switchyard/bundles");
    let moved = w.agent().join(".switchyard/moved");
    let cancel = AtomicBool::new(false);
    let report = |b: &Bundle| {
        if b.done == Some(1) {
            std::fs::rename(&bundles, &moved).unwrap();
            std::os::unix::fs::symlink(&victim, &bundles).unwrap();
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let control = Control {
        cancel: &cancel,
        report: &report,
    };
    let b = run(reserved, "b1", Limits::default(), control);
    assert_eq!(b.state, BundleState::Cancelled);
    assert_eq!(tree(&victim), ["a/precious"]);
    // What was written is gone, where it was moved to as well.
    assert_eq!(tree(&moved), [".gitignore"]);
}

#[test]
fn a_bundle_is_removed_without_following_its_links() {
    let w = World::new();
    let outside = w.dir.path().join("in/outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("precious"), "x").unwrap();
    let b = w.unpack("a.zip", &zip(&[z("d/e/f", b"1")]));
    let root = w.agent().join(&b.path);
    // An agent may put links there.
    std::os::unix::fs::symlink(&outside, root.join("d/link")).unwrap();
    switchyard_workspace::bundle::remove(w.agent().to_str().unwrap(), &b.path).unwrap();
    assert_eq!(tree(&outside), ["precious"]);
    assert!(!w.agent().join(".switchyard").exists());
}

#[test]
fn many_entries_with_one_name_are_numbered_quickly() {
    let w = World::new();
    let long = "a".repeat(196);
    let mut entries: Vec<Z> = (0..10_000).map(|_| z("same.log", b"")).collect();
    // Names that are one once they are cut for their number.
    entries.extend((0..5_000).map(|n| z(&format!("{long}{n:04}"), b"")));
    entries.extend((0..5_000).map(|n| z(&format!("{long}{n:04}"), b"")));
    let content = zip(&entries);
    let started = std::time::Instant::now();
    let b = w.unpack("a.zip", &content);
    let took = started.elapsed();
    assert_eq!(b.files, 20_000, "{:?}", b.stopped);
    // Seconds; the bound is far off so that a busy computer passes, and quadratic work does not.
    assert!(took.as_secs() < 90, "{took:?}");
    assert!(w.agent().join(&b.path).join("same-10000.log").is_file());
}

#[test]
fn a_sparse_file_of_pax_is_left_out_and_not_written_raw() {
    let w = World::new();
    let mut builder = tar::Builder::new(Vec::new());
    builder
        .append_pax_extensions([
            ("GNU.sparse.major", &b"1"[..]),
            ("GNU.sparse.minor", b"0"),
            ("GNU.sparse.name", b"var/disk.img"),
            ("GNU.sparse.realsize", b"1048576"),
        ])
        .unwrap();
    let mut header = tar::Header::new_ustar();
    header.set_size(512);
    header.set_mode(0o644);
    builder
        .append_data(&mut header, "GNUSparseFile.0/disk.img", &[b'1'; 512][..])
        .unwrap();
    let mut content = builder.into_inner().unwrap();
    content.truncate(content.len() - 1024);
    content.extend(tar_of(&[file_entry("ok", b"y")]));
    let b = w.unpack("a.tar", &content);
    assert_eq!(w.files(&b), ["ok"], "{b:?}");
    assert_eq!(left(&b, LeftOutReason::Unreadable).1, ["var/disk.img"]);
    assert!(b.notes.iter().any(|n| n.contains("sparse")), "{b:?}");
}

#[test]
fn a_second_tar_behind_the_first_is_read() {
    let w = World::new();
    let mut content = tar_of(&[file_entry("one", b"1")]);
    // As padded to a large record.
    content.extend(vec![0; 3 << 20]);
    content.extend(tar_of(&[file_entry("two", b"2")]));
    let b = w.unpack("a.tar", &content);
    assert_eq!(w.files(&b), ["one", "two"], "{b:?}");
    assert_eq!(b.stopped, None);
    let b = w.unpack("b.tar.gz", &gz(&content));
    assert_eq!(w.files(&b), ["one", "two"], "{b:?}");
    // What is no tar is said.
    let mut content = tar_of(&[file_entry("one", b"1")]);
    content.extend(b"and something else".repeat(100));
    let b = w.unpack("c.tar", &content);
    assert_eq!(w.files(&b), ["one"]);
    assert!(b.notes.iter().any(|n| n.contains("behind")), "{b:?}");
}

#[test]
fn a_name_without_the_utf8_flag_is_read_as_cp437() {
    let w = World::new();
    let mut old = z("", b"1");
    old.name = b"r\x82sum\x82 \x9b.txt".to_vec();
    old.flags = 0;
    // Much writes UTF-8 and does not say so.
    let mut unsaid = z("caf\u{e9}", b"2");
    unsaid.flags = 0;
    let b = w.unpack("a.zip", &zip(&[old, unsaid]));
    assert_eq!(w.files(&b), ["caf\u{e9}", "r\u{e9}sum\u{e9} \u{a2}.txt"]);
}

#[test]
fn a_repository_is_disarmed_while_the_rest_is_still_unpacked() {
    let w = World::new();
    let big = vec![0u8; 40 << 20];
    // HEAD before what makes it matter, and after it.
    let source = w.file(
        "a.zip",
        &zip(&[
            z("HEAD", b"ref: refs/heads/main\n"),
            z("objects/x", b""),
            z("refs/x", b""),
            z("late/commondir", b"..\n"),
            z("late/HEAD", b"ref: refs/heads/main\n"),
            z("big", &big),
        ]),
    );
    let reserved = reserve(w.agent().to_str().unwrap(), &source, "a.zip").unwrap();
    let dir = w.agent().join(".switchyard/bundles/a");
    let looked = std::cell::Cell::new(0);
    let armed = std::cell::Cell::new(false);
    let report = |b: &Bundle| {
        if b.state == BundleState::Unpacking && b.bytes > 16 << 20 {
            looked.set(looked.get() + 1);
            armed.set(armed.get() || dir.join("HEAD").exists() || dir.join("late/HEAD").exists());
        }
    };
    let cancel = AtomicBool::new(false);
    // The report is called on this thread.
    let report: &(dyn Fn(&Bundle) + Sync) =
        unsafe { std::mem::transmute::<&dyn Fn(&Bundle), &(dyn Fn(&Bundle) + Sync)>(&report) };
    let control = Control {
        cancel: &cancel,
        report,
    };
    let b = run(reserved, "b1", Limits::default(), control);
    assert_eq!(b.state, BundleState::Ready, "{b:?}");
    assert!(looked.get() > 0, "never looked while unpacking");
    assert!(!armed.get(), "HEAD stood there while unpacking");
    assert!(dir.join("HEAD_").is_file() && dir.join("late/HEAD_").is_file());
}

#[test]
fn the_name_of_an_unpacked_gz_goes_by_the_same_rule() {
    let w = World::new();
    let inside = gz(b"gitdir: /nowhere\n");
    let b = w.unpack(
        "a.zip",
        &zip(&[z(".git.gz", &inside), z("d/...gz", &inside), z("ok", b"x")]),
    );
    assert_eq!(b.state, BundleState::Ready, "{b:?}");
    let files = w.files(&b);
    assert!(files.contains(&".git_".to_string()), "{files:?}");
    assert!(!w.agent().join(&b.path).join(".git").exists());
}
