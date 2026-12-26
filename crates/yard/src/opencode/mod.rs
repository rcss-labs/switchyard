//! An OpenCode agent: a private server beside the screen (docs/api.md, "OpenCode").
//!
//! `yard run` starts the server, reads its events, makes the session and sends the message, and
//! only then starts the screen. While the screen runs, a thread tells Core what happens and
//! posts the owner's answers.

mod answers;
pub mod events;
pub mod server;
pub mod translate;

use crate::client;
use answers::{Request, Wait};
use serde_json::{json, Value};
use server::{unless_stopped, Api, Server, ServerFailure};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_proto::rpc::method;
use switchyard_proto::{Launch, LaunchHelper};
use translate::{is_id, Conversation, Seen, Step};

/// The server's event stream has this long to open.
const CONNECT_LIMIT: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(50);
/// At the end of a run the reporter has this long to finish what it is sending.
const LEAVE_LIMIT: Duration = Duration::from_secs(3);

/// Where the events of one agent go: the socket `yard hook event` uses.
#[derive(Clone)]
pub struct Core {
    socket: PathBuf,
    session: String,
}

impl Core {
    pub fn new(socket: PathBuf, session: String) -> Core {
        Core { socket, session }
    }

    fn session(&self) -> &str {
        &self.session
    }

    /// `None` when anything at all went wrong.
    fn call(&self, method: &str, params: Value, limit: Duration) -> Option<Value> {
        client::call(&self.socket, method, params, limit, 16 << 20).ok()
    }

    fn event(&self, event: &str, payload: Value) -> Option<Value> {
        let limit = match event {
            "Interrupt" => Duration::from_secs(2),
            _ => Duration::from_secs(5),
        };
        let params = json!({"session_id": self.session, "event": event, "payload": payload});
        self.call(method::HOOK_EVENT, params, limit)
    }

    /// Best effort, as a hook's report is.
    fn tell(&self, event: &str, payload: Value) {
        let _ = self.event(event, payload);
    }
}

pub enum Start {
    /// The server runs and the session is there.
    Joined(Box<Opencode>),
    /// No server: the screen starts alone, and Core is told that it cannot be seen.
    Alone(Alone),
    /// The terminal closed or `yard run` was told to end.
    Stopped,
    /// The launch is not one to start.
    Refused(String),
}

pub struct Alone {
    conversation: String,
    /// A message of the launch is known not to have reached the conversation.
    unsent: bool,
}

impl Alone {
    /// The screen's command with a server of its own inside.
    pub fn screen(&self, launch: &Launch) -> Launch {
        let mut screen = launch.clone();
        screen.argv.push("--standalone".into());
        screen
    }

    pub fn tell(&self, core: &Core) {
        let mut payload = json!({
            "session_id": self.conversation, "notification_type": "blind",
        });
        if self.unsent {
            payload["unsent"] = json!(true);
        }
        core.tell("Notification", payload);
    }
}

struct Reporting {
    leave: mpsc::Sender<bool>,
    done: Receiver<()>,
}

pub struct Opencode {
    server: Server,
    reading: Arc<AtomicBool>,
    /// What is to be told first, and the events that follow it.
    told_first: Option<(Conversation, Vec<Step>, Receiver<Seen>)>,
    reporting: Option<Reporting>,
}

/// The id of the conversation, as the screen's command names it.
fn conversation_of(argv: &[String]) -> Option<String> {
    let mut args = argv.iter();
    args.find(|a| *a == "--session")?;
    args.next().filter(|id| is_id(id)).cloned()
}

/// Starts what a launch with a helper needs before its screen. `stop` is asked while it waits.
pub fn start(
    helper: &LaunchHelper,
    launch: &Launch,
    terminal_env: &[(String, String)],
    stop: &mut dyn FnMut() -> bool,
    say: &dyn Fn(&str),
) -> Start {
    if let Err(why) = server::check(helper) {
        return Start::Refused(why);
    }
    let Some(conversation) = conversation_of(&launch.argv) else {
        return Start::Refused("the launch of OpenCode names no conversation".into());
    };
    let message = helper.first_message.is_some() || helper.next_message.is_some();
    let alone = |unsent| {
        Start::Alone(Alone {
            conversation: conversation.clone(),
            unsent,
        })
    };
    let server = match Server::start(helper, launch, terminal_env, stop, say) {
        Ok(server) => server,
        Err(ServerFailure::Stopped) => return Start::Stopped,
        Err(ServerFailure::Failed(words)) => {
            say_failed(say, &words);
            return alone(message);
        }
    };
    let reading = Arc::new(AtomicBool::new(false));
    let mut opencode = Opencode {
        server,
        reading,
        told_first: None,
        reporting: None,
    };
    match opencode.join(helper, launch, &conversation, stop) {
        Ok(()) => Start::Joined(Box::new(opencode)),
        Err(Unjoined::Stopped) => Start::Stopped,
        Err(Unjoined::Failed) => {
            opencode.stop_server();
            say_failed(say, &opencode.server.last_words());
            alone(message)
        }
        Err(Unjoined::Unanswered { unsent }) => {
            opencode.stop_server();
            say_failed(say, &opencode.server.last_words());
            alone(unsent)
        }
    }
}

fn say_failed(say: &dyn Fn(&str), words: &str) {
    say("OpenCode's server did not answer. The agent starts without it.");
    for line in words.lines().rev().take(5).collect::<Vec<_>>().iter().rev() {
        say(line);
    }
}

enum Unjoined {
    Stopped,
    /// Before the message was sent: it is not in the conversation.
    Failed,
    /// The message was posted and no answer says that it was taken. `unsent` when it is known
    /// not to be in the conversation.
    Unanswered {
        unsent: bool,
    },
}

/// What a conversation holds: the messages that wait for their turn (`/inbox`) and those whose
/// turn has begun (`/message`, the newest of them).
struct Held {
    /// Nothing in either list.
    empty: bool,
    /// What waits, and the messages of the owner.
    ids: HashSet<String>,
    /// Both lists could be asked.
    whole: bool,
}

fn held(api: &Api, id: &str) -> Held {
    let list = |what: &str| match api.get(&format!("/api/session/{id}/{what}")) {
        Some((200, mut body)) => match body["data"].take() {
            Value::Array(list) => Some(list),
            _ => None,
        },
        _ => None,
    };
    // In this order: what goes from the one to the other in between is not missed.
    let waiting = list("inbox");
    let begun = list("message?limit=200&order=desc");
    let whole = waiting.is_some() && begun.is_some();
    let empty = waiting.iter().chain(&begun).all(Vec::is_empty);
    let of_owner = begun.into_iter().flatten().filter(|m| m["type"] == "user");
    let ids = waiting
        .into_iter()
        .flatten()
        .chain(of_owner)
        .map(|m| {
            m["id"]
                .as_str()
                .map_or_else(|| m.to_string(), str::to_string)
        })
        .collect();
    Held { empty, ids, whole }
}

fn ask_held(api: &Api, id: &str, stop: &mut dyn FnMut() -> bool) -> Result<Held, Unjoined> {
    let (api, id) = (api.clone(), id.to_string());
    unless_stopped(stop, move || held(&api, &id)).ok_or(Unjoined::Stopped)
}

impl Opencode {
    /// The stream, then the session, then the message.
    fn join(
        &mut self,
        helper: &LaunchHelper,
        launch: &Launch,
        id: &str,
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<(), Unjoined> {
        let failed = || Unjoined::Failed;
        let api = self.server.api().clone();
        let events = events::read(api.clone(), id.to_string(), self.reading.clone());
        let end = Instant::now() + CONNECT_LIMIT;
        loop {
            match events.recv_timeout(TICK) {
                Ok(Seen::Connected) => break,
                Ok(_) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(failed()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if stop() {
                return Err(Unjoined::Stopped);
            }
            if Instant::now() >= end || self.server.gone() {
                return Err(failed());
            }
        }
        let mut body = json!({"id": id});
        let folder = match launch.cwd.as_str() {
            "" => std::env::current_dir().ok(),
            cwd => Some(PathBuf::from(cwd)),
        };
        if let Some(folder) = folder.as_deref().and_then(|f| f.to_str()) {
            body["location"] = json!({"directory": folder});
        }
        let made = {
            let api = api.clone();
            unless_stopped(stop, move || api.post("/api/session", &body))
                .ok_or(Unjoined::Stopped)?
        };
        if !matches!(made, Some((200..=299, _))) {
            return Err(failed());
        }
        let before = ask_held(&api, id, stop)?;
        if !before.whole {
            return Err(failed());
        }
        let empty = before.empty;
        let mut conversation = Conversation::new(id.to_string());
        let mut first = vec![Step::Tell {
            event: "SessionStart",
            payload: json!({"session_id": id}),
        }];
        // A conversation that exists has children and totals already.
        if !empty {
            let mut known = BTreeSet::from([id.to_string()]);
            let asking = api.clone();
            let snapshot = unless_stopped(stop, move || events::snapshot(&asking, &mut known))
                .ok_or(Unjoined::Stopped)?
                .ok_or_else(failed)?;
            first.extend(conversation.to_hook(&Seen::Resync(snapshot), Instant::now()));
        }
        // Never both: the first message only into an empty conversation.
        let message = match &helper.first_message {
            Some(first) if empty => Some(first),
            _ => helper.next_message.as_ref(),
        };
        if let Some(message) = message {
            let path = format!("/api/session/{id}/prompt");
            let body = json!({"text": message});
            // The last look before the agent is given something to do.
            if stop() {
                return Err(Unjoined::Stopped);
            }
            let sent = {
                let api = api.clone();
                unless_stopped(stop, move || {
                    api.post_within(&path, &body, server::PROMPT_LIMIT)
                })
                .ok_or(Unjoined::Stopped)?
            };
            if !matches!(sent, Some((200..=299, _))) {
                // It may have been taken all the same: the server is asked before it is stopped.
                let after = ask_held(&api, id, stop)?;
                if after.ids.is_subset(&before.ids) {
                    return Err(Unjoined::Unanswered {
                        unsent: after.whole,
                    });
                }
            }
            conversation.expect_turn();
        }
        self.told_first = Some((conversation, first, events));
        Ok(())
    }

    /// The screen's launch: joined to the server, with its password in the environment.
    pub fn screen(&self, launch: &Launch, terminal_env: &[(String, String)]) -> Launch {
        let mut screen = launch.clone();
        screen.argv = self.server.screen_args(&launch.argv);
        self.server.screen_env(&mut screen.env, terminal_env);
        screen
    }

    /// Starts telling Core. Called once Core has heard that the run started: it forgets then
    /// what an agent said before.
    pub fn report(&mut self, core: Core) {
        let Some((conversation, first, events)) = self.told_first.take() else {
            return;
        };
        let (leave, asked_to_leave) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let reporter = Reporter {
            core,
            api: self.server.api().clone(),
            waits: HashMap::new(),
        };
        std::thread::spawn(move || {
            reporter.run(conversation, first, &events, &asked_to_leave);
            let _ = finished.send(());
        });
        self.reporting = Some(Reporting { leave, done });
    }

    /// The server ended while the screen runs.
    pub fn server_died(&mut self) -> bool {
        self.server.gone()
    }

    /// Ends the reporter. With `over`, every open question is first said to be over.
    pub fn leave(&mut self, over: bool) {
        if let Some(reporting) = self.reporting.take() {
            let _ = reporting.leave.send(over);
            let _ = reporting.done.recv_timeout(LEAVE_LIMIT);
        }
    }

    fn stop_server(&mut self) {
        self.reading.store(true, Ordering::SeqCst);
        self.server.stop();
    }

    /// After the screen: the reporter, then the server.
    pub fn stop(&mut self) {
        self.leave(false);
        self.stop_server();
    }

    pub fn last_words(&self) -> String {
        self.server.last_words()
    }
}

impl Drop for Opencode {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Reporter {
    core: Core,
    api: Api,
    waits: HashMap<String, Wait>,
}

impl Reporter {
    fn run(
        mut self,
        mut conversation: Conversation,
        first: Vec<Step>,
        events: &Receiver<Seen>,
        leave: &Receiver<bool>,
    ) {
        for step in first {
            self.take(step);
        }
        let over = loop {
            match leave.try_recv() {
                Ok(over) => break over,
                Err(mpsc::TryRecvError::Disconnected) => break false,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            let mut steps = match events.recv_timeout(TICK) {
                Ok(seen) => conversation.to_hook(&seen, Instant::now()),
                Err(RecvTimeoutError::Timeout) => Vec::new(),
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(TICK);
                    Vec::new()
                }
            };
            steps.extend(conversation.due(Instant::now()));
            for step in steps {
                self.take(step);
            }
        };
        for wait in self.waits.values() {
            if over {
                wait.over();
            } else {
                wait.leave();
            }
        }
        for (_, wait) in self.waits.drain() {
            wait.join();
        }
    }

    fn take(&mut self, step: Step) {
        match step {
            Step::Tell { event, payload } => self.core.tell(event, payload),
            Step::Ask {
                session,
                request,
                payload,
            } => {
                let heard = self.core.event("PermissionRequest", payload);
                let question = heard.and_then(|h| h["question_id"].as_str().map(str::to_string));
                if let Some(question) = question {
                    let about = Request {
                        session,
                        request: request.clone(),
                        question,
                    };
                    let wait = Wait::start(self.core.clone(), self.api.clone(), about);
                    self.waits.insert(request, wait);
                }
            }
            Step::Over { request } => {
                if let Some(wait) = self.waits.get(&request) {
                    wait.over();
                }
            }
        }
    }
}
