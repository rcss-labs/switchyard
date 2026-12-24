//! The card of a log bundle. Names from an archive are plain text.

use crate::copies::visible;
use crate::machine::format_bytes;
use switchyard_proto::*;

/// What is dropped goes as a bundle: an archive, a log, or an archive of a kind Core cannot unpack
/// and gives as it is.
pub fn is_bundle(path: &str) -> bool {
    let path = path.to_lowercase();
    let ends = [
        ".zip", ".tar", ".tgz", ".tbz", ".tbz2", ".txz", ".gz", ".bz2", ".xz", ".zst", ".7z",
        ".rar", ".log",
    ];
    // A rotated log: app.log.1.
    let unrotated = path.trim_end_matches(|c: char| c.is_ascii_digit());
    ends.iter().any(|end| path.ends_with(end))
        || (unrotated.len() < path.len() && unrotated.ends_with(".log."))
}

/// Whether a file goes as a bundle. A form may be filled before Core said what it can do: an
/// archive is a bundle then too, never an attachment with its 25 MB limit.
pub fn goes_as_bundle(capabilities: &[String], path: &str) -> bool {
    let none = !capabilities.is_empty()
        && !capabilities
            .iter()
            .any(|c| c == switchyard_proto::CAPABILITY_BUNDLES);
    !none && is_bundle(path)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub status: String,
    /// How far the unpacking is, when that is known.
    pub progress: Option<f64>,
    pub sections: Vec<(&'static str, Vec<String>)>,
    pub path: String,
    /// The files that "Read" opens: name in the bundle and whole path.
    pub read: Vec<(String, String)>,
    /// "Cancel" while it is made, else "Remove".
    pub cancel: bool,
    /// "Tell the agent": the agent has something there to read.
    pub tell: bool,
}

/// The text files a bundle names: those with error lines, then the largest.
fn readable(bundle: &Bundle) -> Vec<(String, String)> {
    let mut files: Vec<&str> = vec![];
    let errors = bundle.errors.iter().map(|e| e.path.as_str());
    for path in errors.chain(bundle.largest.iter().map(|f| f.path.as_str())) {
        if !files.contains(&path) {
            files.push(path);
        }
    }
    files
        .into_iter()
        .take(10)
        .map(|f| (visible(f), format!("{}/{f}", bundle.path)))
        .collect()
}

fn left_words(reason: LeftOutReason) -> &'static str {
    match reason {
        LeftOutReason::LeavesFolder => "would leave the folder",
        LeftOutReason::Link => "a link",
        LeftOutReason::NotAFile => "not a file",
        LeftOutReason::TooDeep => "too deep",
        LeftOutReason::OverLimit => "over the limit",
        LeftOutReason::ArchiveInside => "an archive inside, not unpacked",
        LeftOutReason::Unreadable => "could not be read",
    }
}

fn status(bundle: &Bundle) -> String {
    let holds = || {
        let mut words = vec![
            match bundle.files {
                1 => "1 file".to_string(),
                n => format!("{n} files"),
            },
            format_bytes(bundle.bytes as f64),
        ];
        if let (Some(from), Some(to)) = (bundle.from, bundle.to) {
            let day = |at: chrono::DateTime<chrono::Utc>| {
                at.with_timezone(&chrono::Local)
                    .format("%-d %b %H:%M")
                    .to_string()
            };
            words.push(format!("logs from {} to {}", day(from), day(to)));
        } else if bundle.state == BundleState::Ready {
            words.push("times not recognised".into());
        }
        words.join(" \u{b7} ")
    };
    let mut status = match bundle.state {
        BundleState::Unpacking => match (bundle.done, bundle.total) {
            (Some(done), Some(total)) => format!("Unpacking: {done} of about {total} files"),
            (Some(done), None) => format!("Unpacking: {done} files"),
            _ => "Unpacking\u{2026}".into(),
        },
        BundleState::Counting => format!("Counting errors\u{2026} {}", holds()),
        BundleState::Ready => holds(),
        BundleState::Cancelled => "Cancelled.".into(),
        BundleState::Failed => "Failed".into(),
        BundleState::GivenAsIs => "Not unpacked".into(),
    };
    let added = bundle
        .reason
        .iter()
        .chain(&bundle.stopped)
        .map(|words| visible(words));
    for words in added {
        status = format!("{status}. {words}");
    }
    status
}

pub fn card(bundle: &Bundle) -> Card {
    let mut sections: Vec<(&'static str, Vec<String>)> = vec![];
    let folders = bundle.folders.iter().map(|f| {
        format!(
            "{}  {} files, {}",
            visible(&f.path),
            f.files,
            format_bytes(f.bytes as f64)
        )
    });
    sections.push(("Folders", folders.collect()));
    let errors = bundle.errors.iter().map(|e| {
        format!(
            "{}  {} errors, {} warnings",
            visible(&e.path),
            e.errors,
            e.warnings
        )
    });
    let mut errors: Vec<String> = errors.collect();
    if errors.is_empty() && bundle.state == BundleState::Ready {
        errors.push(match &bundle.counted {
            Some(counted) if counted.done == 0 => "error lines not counted".into(),
            _ => "no error lines".to_string(),
        });
    }
    if let Some(counted) = &bundle.counted {
        errors.push(format!(
            "counted in {} of {} files",
            counted.done, counted.total
        ));
    }
    sections.push(("Errors and warnings", errors));
    let largest = bundle
        .largest
        .iter()
        .map(|f| format!("{}  {}", visible(&f.path), format_bytes(f.bytes as f64)));
    sections.push(("Largest files", largest.collect()));
    let left = bundle.left_out.iter().map(|l| {
        let names: Vec<String> = l.names.iter().map(|n| visible(n)).collect();
        let names = match names.is_empty() {
            true => String::new(),
            false => format!(": {}", names.join(", ")),
        };
        format!("{} {}{names}", l.count, left_words(l.reason))
    });
    sections.push(("Left out", left.collect()));
    sections.push(("Notes", bundle.notes.iter().map(|n| visible(n)).collect()));
    sections.retain(|s| !s.1.is_empty());
    let cancel = matches!(bundle.state, BundleState::Unpacking | BundleState::Counting);
    Card {
        id: bundle.id.clone(),
        title: visible(&bundle.name),
        status: status(bundle),
        progress: match (bundle.state, bundle.done, bundle.total) {
            (BundleState::Unpacking, Some(done), Some(total)) if total > 0 => {
                Some(f64::from(done.min(total)) / f64::from(total))
            }
            _ => None,
        },
        sections,
        path: visible(&bundle.path),
        read: readable(bundle),
        cancel,
        tell: matches!(bundle.state, BundleState::Ready | BundleState::GivenAsIs),
    }
}
