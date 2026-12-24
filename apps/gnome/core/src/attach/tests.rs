use super::*;
use switchyard_proto::{error_code, AttachedFile, AttachmentKind};

fn file(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn files_win_and_a_picture_wins_over_a_web_address() {
    let dir = tempfile::tempdir().unwrap();
    let local = vec![file(dir.path(), "a.png", b"x")];
    // A folder, or anything that is no file, stays what the terminal makes of it.
    let mixed = vec![local[0].clone(), dir.path().to_path_buf()];
    assert_eq!(offer(mixed, false, None), Offer::Nothing);
    assert_eq!(
        offer(vec![dir.path().join("gone")], true, None),
        Offer::Nothing
    );
    assert_eq!(offer(local.clone(), true, Some("x")), Offer::Files(local));
    assert_eq!(offer(vec![], true, None), Offer::Picture);
    assert_eq!(
        offer(vec![], true, Some("https://x.test/a.png\n")),
        Offer::Picture
    );
    assert_eq!(offer(vec![], true, Some("cells 1 2 3")), Offer::Nothing);
    assert_eq!(
        offer(vec![], false, Some("https://x.test/a.png")),
        Offer::Nothing
    );
}

#[test]
fn a_chip_says_what_the_file_is_and_why_it_does_not_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut set = FileSet::default();
    let text = file(dir.path(), "notes\n.txt", b"one\ntwo\n");
    let picture = file(dir.path(), "-i.png", b"\x89PNG");
    let binary = file(dir.path(), "blob", &[0u8; 2048]);
    assert!(set.add(&text, None, false));
    assert!(set.add(&picture, Some((390, 844)), false));
    assert!(set.add(&binary, None, false));
    assert!(!set.add(&text, None, false), "there already");
    assert!(!set.add(dir.path(), None, false), "a folder");
    assert!(!set.add(&dir.path().join("gone"), None, false));
    let chips = set.chips();
    let shown: Vec<(&str, &str)> = chips.iter().map(|c| (&*c.name, &*c.info)).collect();
    assert_eq!(
        shown,
        [
            ("notes .txt", "2 lines"),
            ("-i.png", "390 \u{d7} 844"),
            ("blob", "2 KB")
        ]
    );
    let big = dir.path().join("big");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(MAX_FILE + 1)
        .unwrap();
    set.add(&big, None, false);
    assert_eq!(set.chips()[3].problem, Some("Too large: 25 MB a file"));
    assert_eq!(set.paths().len(), 3);
}

#[test]
fn only_twenty_files_and_200_mb_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut set = FileSet::default();
    for i in 0..21 {
        set.add(&file(dir.path(), &format!("f{i}"), b"x"), None, false);
    }
    assert_eq!(set.paths().len(), 20);
    assert_eq!(
        set.chips()[20].problem,
        Some("Only 20 files go with one message")
    );
    set.clear();
    for i in 0..9 {
        let path = dir.path().join(format!("m{i}"));
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE)
            .unwrap();
        set.add(&path, None, false);
    }
    assert_eq!(set.paths().len(), 8);
    assert_eq!(
        set.chips()[8].problem,
        Some("More than 200 MB for one agent")
    );
}

#[test]
fn a_picture_of_the_apps_own_goes_with_its_chip_and_nothing_else_does() {
    let dir = tempfile::tempdir().unwrap();
    let theirs = file(dir.path(), "theirs", b"x");
    let ours = |name| file(dir.path(), name, b"x");
    let (removed, cleared, dropped) = (ours("a.png"), ours("b.png"), ours("c.png"));
    let mut set = FileSet::default();
    set.add(&theirs, None, false);
    set.add(&removed, None, true);
    set.add(&cleared, None, true);
    set.remove(&removed);
    assert!(!removed.exists());
    set.clear();
    assert!(!cleared.exists() && set.is_empty());
    set.add(&theirs, None, false);
    set.add(&dropped, None, true);
    drop(set);
    assert!(!dropped.exists() && theirs.exists());
}

fn attached(steps: Vec<Step>) -> Attached {
    Attached {
        files: vec![AttachedFile {
            name: "a.png".into(),
            path: "/w/.switchyard/attachments/a.png".into(),
            bytes: 1,
            kind: AttachmentKind::Image,
        }],
        steps,
    }
}

#[test]
fn only_pastes_are_typed_and_a_reason_is_said_when_nothing_is() {
    let mut giving = Giving::default();
    giving.begin("a");
    giving.begin("a");
    let answer = attached(vec![
        Step::Paste("'/w/a.png'".into()),
        Step::Key("enter".into()),
    ]);
    assert_eq!(
        giving.finish("a", Ok(&answer), None).as_deref(),
        Some("'/w/a.png'")
    );
    assert!(giving.is_busy("a"), "one is still on its way");
    assert_eq!(
        giving.finish("a", Ok(&answer), Some(TERMINAL_CHANGED)),
        None
    );
    assert_eq!(
        giving.problem("a"),
        Some("The terminal changed while the file was copied: nothing was pasted.")
    );
    assert!(!giving.is_busy("a"));
    giving.begin("a");
    assert_eq!(giving.problem("a"), None);
    let refused = RpcError::Rpc {
        code: error_code::INVALID_PARAMS,
        message: "/x/big.mov: too large".into(),
    };
    assert_eq!(giving.finish("a", Err(&refused), None), None);
    assert_eq!(giving.problem("a"), Some("/x/big.mov: too large"));
    giving.dismiss("a");
    assert_eq!(giving.problem("a"), None);
}

#[test]
fn nothing_is_pasted_while_the_agent_shows_a_dialog() {
    let mut session = crate::testing::sample_data().sessions.remove(0);
    session.state = switchyard_proto::SessionState::WaitingOnMe;
    session.waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
    session.question = None;
    assert_eq!(block(&session), Some(ANSWER_FIRST));
    session.state = switchyard_proto::SessionState::Running;
    session.waiting_reason = None;
    assert_eq!(block(&session), None);
    let mut giving = Giving::default();
    giving.refuse("a", ANSWER_FIRST);
    assert_eq!(giving.problem("a"), Some(ANSWER_FIRST));
    assert!(!giving.is_busy("a"));
}
