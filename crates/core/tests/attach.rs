//! Pictures and files for an agent: copied into its folder and named to it.

mod common;

use common::direct::{id_of, rig, Rig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use switchyard_proto::error_code;

/// A file the owner has, outside every workspace.
fn owned(rig: &Rig, name: &str, content: &[u8]) -> String {
    let dir = rig.root.join("picked");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), content).unwrap();
    dir.join(name).to_string_lossy().into_owned()
}

fn prompt_of(argv: &[String]) -> &str {
    let at = argv.iter().position(|a| a == "--").expect("a prompt");
    &argv[at + 1]
}

fn folder(session: &Value) -> PathBuf {
    PathBuf::from(session["path"].as_str().unwrap()).join(".switchyard/attachments")
}

/// The files of the folder, without what hides them from git.
fn listed(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != ".gitignore")
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn files_are_copied_and_named_in_the_first_message() {
    let mut rig = rig().await;
    let shot = owned(&rig, "shot.png", b"\x89PNG\r\n\x1a\n\0\0");
    let log = owned(&rig, "build.log", b"one\ntwo\n");
    let s = rig
        .scratch(json!({"first_prompt": "look", "attachments": [shot, log]}))
        .await;
    assert_eq!(s["state"], "running", "{s}");
    // The apps remove what they wrote into their cache after the call.
    let dir = folder(&s);
    assert_eq!(std::fs::read(dir.join("build.log")).unwrap(), b"one\ntwo\n");
    let yard = rig.yard(&id_of(&s)).await;
    let expected = format!(
        "look\n\nAttached files:\n{}\n{}",
        dir.join("shot.png").display(),
        dir.join("build.log").display()
    );
    let launch = yard.launch();
    assert_eq!(prompt_of(&launch.argv), expected);
    assert!(!launch.argv.iter().any(|a| a.starts_with("--image")));
    // Git does not see them.
    let status = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(s["path"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&status.stdout).contains("attachments"));
}

#[tokio::test]
async fn codex_gets_pictures_as_image_options() {
    let mut rig = rig().await;
    let shot = owned(&rig, "a,b.png", b"\x89PNG\r\n\x1a\n");
    let log = owned(&rig, "notes.txt", b"n");
    let s = rig
        .scratch(json!({"agent": "codex", "attachments": [shot, log]}))
        .await;
    let launch = rig.yard(&id_of(&s)).await.launch();
    // A comma would make two paths of one.
    let picture = folder(&s).join("a_b.png");
    let images: Vec<&String> = launch
        .argv
        .iter()
        .filter(|a| a.starts_with("--image"))
        .collect();
    assert_eq!(images, [&format!("--image={}", picture.display())]);
    assert!(prompt_of(&launch.argv).starts_with("Attached files:\n"));
}

#[tokio::test]
async fn a_name_cannot_leave_the_folder() {
    let mut rig = rig().await;
    let odd = [
        owned(&rig, "-i.png", b"1"),
        owned(&rig, "two\nlines.txt", b"2"),
        owned(&rig, "צילום.png", b"3"),
    ];
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let done = rig
        .ok("sessions.attach", json!({"id": id, "paths": odd}))
        .await;
    let dir = folder(&s);
    let names: Vec<&str> = done["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["-i.png", "two_lines.txt", "צילום.png"]);
    for (file, name) in done["files"].as_array().unwrap().iter().zip(&names) {
        assert_eq!(file["path"], json!(dir.join(name)), "{done}");
    }
    assert_eq!(done["files"][0]["kind"], "image");
    assert_eq!(done["files"][1]["kind"], "text");
    assert_eq!(done["files"][0]["bytes"], 1);
    // One paste, each path quoted for a shell, and nothing sent.
    let paste = done["type"][0]["paste"].as_str().unwrap();
    assert_eq!(done["type"].as_array().unwrap().len(), 1);
    assert!(paste.contains(&format!("'{}'", dir.join("צילום.png").display())));
    assert!(!paste.contains('\n') && !paste.contains('\r'), "{paste}");

    // A name that is taken gets a number; the first copy stays.
    let again = owned(&rig, "-i.png", b"other");
    let done = rig
        .ok("sessions.attach", json!({"id": id, "paths": [again]}))
        .await;
    assert_eq!(done["files"][0]["name"], "-i-2.png");
    assert_eq!(std::fs::read(dir.join("-i.png")).unwrap(), b"1");

    // A link that leads out of its folder is not followed.
    let secret = owned(&rig, "plain", b"x");
    std::fs::create_dir_all(rig.root.join("links")).unwrap();
    let link = rig.root.join("links/notes.txt");
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    for refused in [link.to_str().unwrap(), "relative.txt", "/no/such/file"] {
        let r = rig
            .client
            .call(1, "sessions.attach", json!({"id": id, "paths": [refused]}))
            .await;
        assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
        assert_eq!(r["error"]["data"]["path"], refused, "{r}");
        assert!(r["error"]["data"]["reason"].is_string(), "{r}");
    }
}

#[tokio::test]
async fn limits_are_said_for_the_file() {
    let mut rig = rig().await;
    let big = rig.root.join("big.bin");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(25 * 1024 * 1024 + 1)
        .unwrap();
    let many: Vec<String> = (0..21)
        .map(|n| owned(&rig, &format!("{n}"), b"x"))
        .collect();
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    for paths in [json!([many[0], big]), json!(many)] {
        let r = rig
            .client
            .call(1, "sessions.attach", json!({"id": id, "paths": paths}))
            .await;
        assert_eq!(r["error"]["code"], error_code::INVALID_PARAMS, "{r}");
        assert_eq!(
            r["error"]["data"]["path"],
            paths.as_array().unwrap().last().unwrap().clone()
        );
    }
    assert!(listed(&folder(&s)).is_empty(), "nothing was copied");

    // The same at the start: no agent is made.
    let before = rig.ok("sessions.list", Value::Null).await;
    let (code, _) = rig
        .err(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "attachments": [big]}),
        )
        .await;
    assert_eq!(code, error_code::INVALID_PARAMS);
    assert_eq!(rig.ok("sessions.list", Value::Null).await, before);

    // 200 MB for one agent.
    let full = rig.root.join("full.bin");
    std::fs::File::create(&full)
        .unwrap()
        .set_len(25 * 1024 * 1024)
        .unwrap();
    let eight = vec![full.clone(); 8];
    rig.ok("sessions.attach", json!({"id": id, "paths": eight}))
        .await;
    let one = owned(&rig, "one.txt", b"x");
    let (code, message) = rig
        .err("sessions.attach", json!({"id": id, "paths": [one]}))
        .await;
    assert_eq!(code, error_code::INVALID_PARAMS, "{message}");
}

#[tokio::test]
async fn finish_takes_the_copies_out_of_a_folder_of_the_owner() {
    let mut rig = rig().await;
    let own = rig.root.join("home/own");
    std::fs::create_dir_all(own.join(".switchyard/attachments")).unwrap();
    std::fs::write(own.join(".switchyard/attachments/note.txt"), "theirs").unwrap();
    let note = owned(&rig, "note.txt", b"mine");
    let s = rig
        .create(
            json!({"kind": "folder", "path": own}),
            json!({"first_prompt": "x", "attachments": [note]}),
        )
        .await;
    let dir = own.join(".switchyard/attachments");
    assert_eq!(listed(&dir), ["note-2.txt", "note.txt"]);
    rig.ok("sessions.finish", json!({"id": id_of(&s)})).await;
    assert_eq!(listed(&dir), ["note.txt"]);
}

#[tokio::test]
async fn a_start_that_fails_leaves_no_copies_and_retry_brings_them() {
    let mut rig = rig().await;
    let mut settings = rig.ok("settings.get", Value::Null).await;
    // A program that is chosen and then gone: the start fails after the files were copied.
    let program = rig.root.join("claude-that-goes");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(&program, executable).unwrap();
    settings["claude_path"] = json!(program);
    rig.ok("settings.save", json!({"settings": settings})).await;
    std::fs::remove_file(&program).unwrap();
    let own = rig.root.join("home/own");
    std::fs::create_dir_all(&own).unwrap();
    let note = owned(&rig, "note.txt", b"mine");
    let s = rig
        .create(
            json!({"kind": "folder", "path": own}),
            json!({"first_prompt": "x", "attachments": [note.clone()]}),
        )
        .await;
    assert_eq!(s["state"], "failed", "{s}");
    let dir = own.join(".switchyard/attachments");
    assert!(listed(&dir).is_empty());
    std::fs::remove_file(&note).unwrap();
    settings["claude_path"] = json!("");
    rig.ok("settings.save", json!({"settings": settings})).await;
    let id = id_of(&s);
    rig.ok("sessions.retry", json!({"id": id})).await;
    rig.wait_for(&id, "prepared", |s| s["state"] != "preparing")
        .await;
    assert_eq!(listed(&dir), ["note.txt"]);
    // Nothing waits to be copied again.
    assert!(!rig.cfg.data_dir.join("attachments").join(&id).exists());
    let launch = rig.yard(&id).await.launch();
    assert!(prompt_of(&launch.argv).ends_with("note.txt"), "{launch:?}");
}

#[tokio::test]
async fn names_that_one_disk_takes_for_the_same_do_not_delete_each_other() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let dir = folder(&s);
    // The same word with one code point, and with a letter and its accent.
    for (first, second, content) in [
        ("Shot.png", "shot.png", "one"),
        ("caf\u{e9}.txt", "cafe\u{301}.txt", "two"),
    ] {
        let one = owned(&rig, first, content.as_bytes());
        let done = rig
            .ok("sessions.attach", json!({"id": id, "paths": [one]}))
            .await;
        let kept = done["files"][0]["path"].as_str().unwrap().to_string();
        std::fs::remove_file(&one).unwrap();
        let other = owned(&rig, second, b"other");
        let done = rig
            .ok("sessions.attach", json!({"id": id, "paths": [other]}))
            .await;
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), content);
        let name = done["files"][0]["name"].as_str().unwrap();
        assert!(name.contains("-2."), "{name}");
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"other");
    }
}

#[tokio::test]
async fn a_file_named_like_a_temporary_one_stays() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let odd = [
        owned(&rig, ".part-note", b"mine"),
        owned(&rig, ".switchyard-part-note", b"mine too"),
    ];
    let done = rig
        .ok("sessions.attach", json!({"id": id, "paths": odd}))
        .await;
    let note = owned(&rig, "note", b"x");
    rig.ok("sessions.attach", json!({"id": id, "paths": [note]}))
        .await;
    for (file, content) in done["files"]
        .as_array()
        .unwrap()
        .iter()
        .zip(["mine", "mine too"])
    {
        let path = file["path"].as_str().unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
    }
}

#[tokio::test]
async fn a_picture_below_a_comma_is_named_and_not_an_option() {
    let mut rig = rig().await;
    let own = rig.root.join("home/a,b");
    std::fs::create_dir_all(&own).unwrap();
    let shot = owned(&rig, "shot.png", b"\x89PNG");
    let s = rig
        .create(
            json!({"kind": "folder", "path": own}),
            json!({"agent": "codex", "attachments": [shot]}),
        )
        .await;
    let launch = rig.yard(&id_of(&s)).await.launch();
    assert!(!launch.argv.iter().any(|a| a.starts_with("--image")));
    assert!(prompt_of(&launch.argv).ends_with("shot.png"));
}
