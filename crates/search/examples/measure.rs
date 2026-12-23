//! How long indexing and searching take, over invented conversation files.
//!
//! `cargo run --release -p switchyard-search --example measure -- <empty folder> <megabytes>`

use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;
use switchyard_proto::SearchQuery;
use switchyard_search::{Index, Roots};

/// Pseudo-random, the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }

    /// Words as often as in a language: a few very often, most seldom. One in twenty is Hebrew.
    fn word(&mut self, out: &mut String) {
        let spread = 1 + self.next(16);
        let mut rest = self.next(1 << spread);
        let hebrew = self.next(20) == 0;
        loop {
            let base = if hebrew { 0x05D0 } else { 'a' as u32 };
            out.extend(char::from_u32(base + (rest % 22) as u32));
            rest /= 22;
            if rest == 0 {
                break;
            }
        }
        if !hebrew {
            out.push_str("er");
        }
    }

    fn text(&mut self, bytes: usize) -> String {
        let mut out = String::with_capacity(bytes + 20);
        let mut words = 0;
        while out.len() < bytes {
            self.word(&mut out);
            words += 1;
            out.push(if words % 12 == 0 { '\n' } else { ' ' });
        }
        out
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("an empty folder"));
    let megabytes: u64 = args.next().and_then(|m| m.parse().ok()).unwrap_or(500);
    let project = dir.join("projects/-work-shop");
    std::fs::create_dir_all(&project).expect("the folder");
    let mut dice = Dice(0x2545_F491_4F6C_DD1D);
    let (total, per_file) = (megabytes * 1_000_000, 2_500_000);
    let started = Instant::now();
    let mut written = 0;
    let mut n = 0;
    while written < total {
        let path = project.join(format!("00000000-0000-0000-0000-{n:012}.jsonl"));
        let mut file = std::io::BufWriter::new(std::fs::File::create(path).expect("a file"));
        let mut size = 0;
        while size < per_file {
            // The mix of a real folder: mostly tool output and records that are not messages.
            let lines = [
                json!({"type": "user", "cwd": "/work/shop", "timestamp": "2026-12-01T10:00:00Z",
                       "message": {"content": dice.text(300)}}),
                json!({"type": "assistant", "timestamp": "2026-12-01T10:00:01Z",
                       "message": {"content": [{"type": "text", "text": dice.text(1500)},
                           {"type": "tool_use", "name": "Bash",
                            "input": {"command": dice.text(300)}}]}}),
                json!({"type": "user", "timestamp": "2026-12-01T10:00:02Z", "message": {"content":
                       [{"type": "tool_result", "content": dice.text(12_000)}]}}),
                json!({"type": "api-request-blob", "message": {"content": "x".repeat(11_000)}}),
            ];
            for line in lines {
                let line = line.to_string();
                size += line.len() as u64 + 1;
                writeln!(file, "{line}").expect("a line");
            }
        }
        written += size;
        n += 1;
    }
    let first = project.join("00000000-0000-0000-0000-000000000000.jsonl");
    let mut first = std::fs::OpenOptions::new()
        .append(true)
        .open(first)
        .expect("the first file");
    writeln!(
        first,
        "{}",
        json!({"type": "user", "message": {"content": "needleword"}})
    )
    .expect("a line");
    println!(
        "wrote {n} files, {} MB, in {:.0?}",
        written / 1_000_000,
        started.elapsed()
    );

    let index = Index::open(&dir.join("search.db")).expect("an index");
    let roots = Roots {
        claude: vec![dir.join("projects")],
        codex: Vec::new(),
    };
    let started = Instant::now();
    index.update(&roots, &mut |_| true).expect("indexing");
    let took = started.elapsed();
    let status = index.status().expect("status");
    println!(
        "indexed in {took:.0?} ({:.0} MB/s), index {} MB",
        written as f64 / 1e6 / took.as_secs_f64(),
        status.index_bytes / 1_000_000
    );
    let started = Instant::now();
    index.update(&roots, &mut |_| true).expect("a second look");
    println!("a look with nothing new: {:.0?}", started.elapsed());

    for (name, words, in_output) in [
        ("a word said once", "needleword", false),
        ("common word", "aer", false),
        ("two common words", "aer ber", false),
        ("Hebrew word", "בג", false),
        ("common word, with output", "aer", true),
        ("three common words, with output", "aer ber cer", true),
    ] {
        let query = SearchQuery {
            words: words.into(),
            in_output,
            ..SearchQuery::default()
        };
        let started = Instant::now();
        let found = index.search(&query).expect("a search");
        println!(
            "{name}: {:.0?} ({} on the first page)",
            started.elapsed(),
            found.hits.len()
        );
    }
}
