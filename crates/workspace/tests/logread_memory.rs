//! Memory of the log reader. A file of its own: nothing else may allocate in this process.

use std::time::Duration;
use switchyard_proto::{LogFilterState, LogState, LogsFilter};
use switchyard_workspace::logread::Logs;

fn resident_mb() -> u64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .unwrap()
        / 1024
}

#[test]
#[ignore = "opens a log 300 times: full.yml runs it"]
fn three_hundred_opens_stay_under_100_mb() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let path = dir.path().join("app.log");
    let line = |n: u32| {
        format!(
            "2026-03-01T{:02}:{:02}:{:02}Z ERROR request {n} failed {}\n",
            n / 3600 % 24,
            n / 60 % 60,
            n % 60,
            "x".repeat(60)
        )
    };
    let content: String = (0..80_000).map(line).collect();
    std::fs::write(&path, content).unwrap();
    let logs = Logs::default();
    let mut most = 0;
    for n in 0..300 {
        let id = format!("l{n}");
        logs.open(&id, path.to_str().unwrap(), &cache).unwrap();
        let filter = LogsFilter {
            id: id.clone(),
            words: Some("failed".into()),
            pattern: None,
            levels: Vec::new(),
            from: None,
            to: None,
        };
        logs.filter("f", &filter).unwrap();
        loop {
            let now = logs.now(&id, Some("f")).unwrap();
            if now.file.state == LogState::Ready
                && now.filter.unwrap().state != LogFilterState::Searching
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if n % 50 == 49 {
            let now = resident_mb();
            eprintln!("after {} opens: {now} MB", n + 1);
            most = most.max(now);
        }
    }
    assert!(most < 100, "{most} MB");
}
