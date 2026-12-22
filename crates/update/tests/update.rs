//! What may be installed, and what the root helper must refuse.

use base64::Engine as _;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::path::{Path, PathBuf};
use switchyard_update::install::{check, installer, Checked, Policy, Request};
use switchyard_update::target::detect_in;
use switchyard_update::{Manifest, PublicKey, UpdateError};

const TARGET: &str = "linux-gnome-amd64";

struct Signer(Ed25519KeyPair);

impl Signer {
    fn new(seed: u8) -> Self {
        Self(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap())
    }
    fn key(&self) -> PublicKey {
        let text = base64::engine::general_purpose::STANDARD.encode(self.0.public_key().as_ref());
        PublicKey::from_base64(&text).unwrap()
    }
    fn sign(&self, bytes: &[u8]) -> Vec<u8> {
        self.0.sign(bytes).as_ref().to_vec()
    }
}

fn sha256(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn list(version: &str, file: &str, content: &[u8]) -> Vec<u8> {
    serde_json::json!({
        "version": version,
        "packages": [{"target": TARGET, "file": file, "size": content.len(), "sha256": sha256(content)}],
    })
    .to_string()
    .into_bytes()
}

/// The files Core hands to the helper, in a directory of their own.
struct Case {
    dir: tempfile::TempDir,
    signer: Signer,
}

const PACKAGE: &[u8] = b"the real package";

impl Case {
    fn new(version: &str) -> Self {
        let case = Self {
            dir: tempfile::tempdir().unwrap(),
            signer: Signer::new(1),
        };
        std::fs::create_dir(case.path("work")).unwrap();
        case.write_list(&list(version, "switchyard.deb", PACKAGE));
        std::fs::write(case.path("package"), PACKAGE).unwrap();
        case
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn write_list(&self, bytes: &[u8]) {
        std::fs::write(self.path("list"), bytes).unwrap();
        std::fs::write(self.path("sig"), self.signer.sign(bytes)).unwrap();
    }
    fn check(&self) -> Result<Checked, UpdateError> {
        check(
            &Request {
                manifest: &self.path("list"),
                signature: &self.path("sig"),
                package: &self.path("package"),
            },
            &Policy {
                key: &self.signer.key(),
                installed: "0.1.0",
                target: TARGET,
                work_dir: &self.path("work"),
            },
        )
    }
    fn nothing_left(&self) -> bool {
        std::fs::read_dir(self.path("work")).unwrap().count() == 0
    }
}

#[test]
fn a_signed_newer_package_is_copied_and_removed_afterwards() {
    let case = Case::new("0.2.0");
    let checked = case.check().unwrap();
    assert_eq!(checked.version, "0.2.0");
    assert_eq!(std::fs::read(&checked.path).unwrap(), PACKAGE);
    assert_eq!(checked.path.extension().unwrap(), "deb");
    drop(checked);
    assert!(case.nothing_left());
}

#[test]
fn a_package_swapped_after_core_checked_it_is_refused() {
    let case = Case::new("0.2.0");
    for swapped in [
        &b"the evil package"[..],
        b"short",
        b"the real package and more",
    ] {
        std::fs::write(case.path("package"), swapped).unwrap();
        assert!(matches!(case.check(), Err(UpdateError::WrongPackage)));
        assert!(case.nothing_left());
    }
}

#[test]
fn a_list_signed_by_someone_else_or_changed_is_refused() {
    let case = Case::new("0.2.0");
    let bytes = std::fs::read(case.path("list")).unwrap();
    std::fs::write(case.path("sig"), Signer::new(2).sign(&bytes)).unwrap();
    assert!(matches!(case.check(), Err(UpdateError::BadSignature)));

    case.write_list(&bytes);
    let changed = String::from_utf8(bytes).unwrap().replace("0.2.0", "0.3.0");
    std::fs::write(case.path("list"), changed).unwrap();
    assert!(matches!(case.check(), Err(UpdateError::BadSignature)));

    std::fs::write(case.path("sig"), b"").unwrap();
    assert!(matches!(case.check(), Err(UpdateError::BadSignature)));
}

#[test]
fn an_older_or_equal_release_is_refused_although_it_is_signed() {
    for version in ["0.0.9", "0.1.0"] {
        let refused = Case::new(version).check();
        assert!(
            matches!(refused, Err(UpdateError::NotNewer { .. })),
            "{version}"
        );
    }
}

#[test]
fn links_and_pipes_are_not_followed() {
    let case = Case::new("0.2.0");
    std::fs::rename(case.path("package"), case.path("elsewhere")).unwrap();
    std::os::unix::fs::symlink(case.path("elsewhere"), case.path("package")).unwrap();
    assert!(matches!(case.check(), Err(UpdateError::Io { .. })));

    std::fs::remove_file(case.path("package")).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(case.path("package"))
        .status()
        .unwrap();
    assert!(status.success());
    assert!(case.check().is_err());
}

#[test]
fn a_signed_list_cannot_name_a_path_or_an_impossible_package() {
    let signer = Signer::new(1);
    for file in [
        "../x.deb",
        "/etc/x.deb",
        "",
        "-o.deb",
        ".x",
        "a b.deb",
        "a;b.deb",
    ] {
        let bytes = list("0.2.0", file, PACKAGE);
        let got = Manifest::verify(&bytes, &signer.sign(&bytes), &signer.key());
        assert!(matches!(got, Err(UpdateError::BadManifest(_))), "{file:?}");
    }
    let empty = list("0.2.0", "x.deb", b"");
    assert!(Manifest::verify(&empty, &signer.sign(&empty), &signer.key()).is_err());
}

#[test]
fn a_release_without_a_package_for_this_system_is_refused() {
    let signer = Signer::new(1);
    let bytes = list("0.2.0", "x.deb", PACKAGE);
    let manifest = Manifest::verify(&bytes, &signer.sign(&bytes), &signer.key()).unwrap();
    assert!(matches!(
        manifest.package("macos-arm64"),
        Err(UpdateError::NoPackage(_))
    ));
}

#[test]
fn the_built_in_key_is_usable() {
    PublicKey::built_in().unwrap();
}

#[test]
fn only_a_packaged_copy_updates_itself() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    let touch = |p: &str, text: &str| {
        let path = r.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let core = r.join("usr/bin/switchyard-core");
    assert!(detect_in(r, &core, false).is_err());
    touch("usr/lib/switchyard/switchyard-update-helper", "");
    touch("usr/lib/switchyard/desktop", "kde\n");
    let found = detect_in(r, &core, false).unwrap();
    assert!(found.target.starts_with("linux-kde-"), "{}", found.target);
    // a build in someone's home beside an installed package is still a developer build
    assert!(detect_in(r, Path::new("/home/u/.local/bin/switchyard-core"), false).is_err());
    touch("usr/lib/switchyard/desktop", "../../etc");
    assert!(detect_in(r, &core, false).is_err());

    let helpers = "Applications/Switchyard.app/Contents/Helpers";
    let mac_core = r.join(helpers).join("switchyard-core");
    assert!(detect_in(r, &mac_core, true).is_err());
    touch(&format!("{helpers}/switchyard-update-helper"), "");
    assert!(detect_in(r, &mac_core, true)
        .unwrap()
        .target
        .starts_with("macos-"));
}

#[test]
fn the_installer_gets_no_environment_from_the_caller() {
    for mac in [true, false] {
        let cmd = installer(Path::new("/var/tmp/x/y.deb"), mac);
        let names: Vec<_> = cmd
            .get_envs()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert!(names.contains(&"PATH".to_string()));
        assert!(!names.contains(&"HOME".to_string()));
        assert!(Path::new(cmd.get_program()).is_absolute());
    }
}
