//! `yard conversation`: prints the messages of a stopped OpenCode session as JSON lines. It starts
//! OpenCode's own server for a moment, reads the session's messages page by page, and stops the
//! server in every case.

use crate::commands::EXIT_USAGE;
use crate::opencode::server::{unless_stopped, Api, Server, ServerFailure};
use crate::opencode::translate::is_id;
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use switchyard_conversation::opencode::entries;
use switchyard_proto::{Launch, LaunchHelper, LaunchKind, StopPlan, HELPER_OPENCODE_SERVER};
use switchyard_workspace::launch::opencode_server;

const PAGE: u32 = 200;
const EXIT_FAILURE: i32 = 1;
const EXIT_NO_ANSWER: i32 = 3;
const EXIT_UNKNOWN_SESSION: i32 = 4;
const EXIT_STOPPED: i32 = 128 + libc::SIGTERM;

static STOPPED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop_signal(_: libc::c_int) {
    STOPPED.store(true, Ordering::SeqCst);
}

/// Prints the session's entries to `out` as they come, and returns the exit code. Errors are one
/// plain sentence on stderr: none of them names the password, the address or a conversation text.
pub fn run(program: &str, session: &str, out: &mut dyn Write) -> i32 {
    if !is_id(session) {
        eprintln!(
            "The session id does not fit: an OpenCode session id has letters, digits, _ and -."
        );
        return EXIT_USAGE;
    }
    install_stop_signals();
    let mut stop = || STOPPED.load(Ordering::SeqCst);
    let helper = LaunchHelper {
        kind: HELPER_OPENCODE_SERVER.into(),
        argv: opencode_server(program),
        first_message: None,
        next_message: None,
    };
    let launch = Launch {
        run_id: String::new(),
        generation: 0,
        kind: LaunchKind::Local,
        argv: Vec::new(),
        env: BTreeMap::new(),
        cwd: std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default(),
        stop: StopPlan::default(),
        helper: None,
    };
    let say = |line: &str| eprintln!("{line}");
    let mut server = match Server::start(&helper, &launch, &[], None, &mut stop, &say) {
        Ok(server) => server,
        Err(ServerFailure::Stopped) => return EXIT_STOPPED,
        Err(ServerFailure::Failed(_)) => {
            eprintln!("OpenCode's server did not answer.");
            return EXIT_NO_ANSWER;
        }
    };
    let code = read_pages(server.api(), session, out, &mut stop);
    server.stop();
    code
}

fn install_stop_signals() {
    let handler: extern "C" fn(libc::c_int) = on_stop_signal;
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler only stores to an atomic.
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}

/// Pages from the first, with `order` given once; the cursor the server names next is asked for
/// until a page is empty. A cursor that was already asked for is a failure: a server that repeats
/// itself cannot hold the reading forever, and what it did not give is named as a gap.
fn read_pages(
    api: &Api,
    session: &str,
    out: &mut dyn Write,
    stop: &mut dyn FnMut() -> bool,
) -> i32 {
    let mut asked: HashSet<String> = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            None => format!("/api/session/{session}/message?limit={PAGE}&order=asc"),
            Some(cursor) => format!("/api/session/{session}/message?limit={PAGE}&cursor={cursor}"),
        };
        let request = api.clone();
        let Some(answer) = unless_stopped(stop, move || request.get(&path)) else {
            return EXIT_STOPPED;
        };
        let Some((status, body)) = answer else {
            eprintln!("OpenCode's server did not answer.");
            return EXIT_NO_ANSWER;
        };
        match status {
            200 => {}
            404 => {
                eprintln!("OpenCode has no session with this id.");
                return EXIT_UNKNOWN_SESSION;
            }
            _ => {
                eprintln!("OpenCode's server could not list the messages.");
                return EXIT_FAILURE;
            }
        }
        let Some(messages) = body["data"].as_array() else {
            eprintln!("OpenCode's server gave no list of messages.");
            return EXIT_FAILURE;
        };
        if messages.is_empty() {
            return 0;
        }
        for entry in messages.iter().flat_map(entries) {
            if serde_json::to_writer(&mut *out, &entry).is_err() || writeln!(out).is_err() {
                eprintln!("The output could not be written.");
                return EXIT_FAILURE;
            }
        }
        if out.flush().is_err() {
            eprintln!("The output could not be written.");
            return EXIT_FAILURE;
        }
        let Some(next) = body["cursor"]["next"].as_str() else {
            return 0;
        };
        if !next
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:~=".contains(&b))
        {
            eprintln!("OpenCode's server gave a cursor that cannot be asked for.");
            return EXIT_FAILURE;
        }
        if !asked.insert(next.to_string()) {
            eprintln!("OpenCode's server repeated a page of the messages.");
            return EXIT_FAILURE;
        }
        cursor = Some(next.to_string());
    }
}
