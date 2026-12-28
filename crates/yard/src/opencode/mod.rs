//! An OpenCode agent: a private server beside the screen (docs/api.md, "OpenCode").
//!
//! `yard run` starts the server, reads its events, makes the session and sends the message, and
//! only then starts the screen. While the screen runs, a thread tells Core what happens and
//! posts the owner's answers.

mod answers;
pub mod events;
mod rules;
pub mod server;
pub mod translate;

use crate::client;
use answers::{Request, Wait};
use events::Events;
use serde_json::{json, Value};
use server::{unless_stopped, Api, Server, ServerFailure};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_proto::rpc::method;
use switchyard_proto::{Launch, LaunchHelper, MessageFate};
use translate::{is_id, Conversation, Seen, Step};

/// The server's event stream has this long to open.
const CONNECT_LIMIT: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(50);
/// Before Core, having missed something, is told again; it doubles up to the longest.
const OWED_PAUSE: Duration = Duration::from_secs(1);
const OWED_PAUSE_MAX: Duration = Duration::from_secs(5);
/// Permission requests that wait for the owner at once. The rest are asked when one of these ends.
const MAX_WAITS: usize = 16;
/// At the end of a run the reporter has this long to finish what it is sending.
const LEAVE_LIMIT: Duration = Duration::from_secs(3);
/// At the end of a run a notice that is on its way has this long to arrive.
const NOTICE_LIMIT: Duration = Duration::from_secs(1);
/// Looks at a conversation that exists before a list that cannot be read is gone without.
const JOIN_TRIES: u32 = 3;
/// Core waits 10 s for a run to end. The screen, the reporter and the server together are kept
/// under 8 s: what the screen took of this is not there for the other two.
const STOP_BUDGET: Duration = Duration::from_millis(7500);

/// Where the events of one agent go: the socket `yard hook event` uses.
#[derive(Clone)]
pub struct Core {
    socket: PathBuf,
    session: String,
    run_id: String,
}

impl Core {
    pub fn new(socket: PathBuf, session: String, run_id: String) -> Core {
        Core {
            socket,
            session,
            run_id,
        }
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
        let params = json!({"session_id": self.session, "event": event, "payload": payload,
                            "run_id": self.run_id});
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
    /// The addition to the configuration that hands over the folder's rule files.
    content: Option<String>,
}

impl Alone {
    /// The screen's command with a server of its own inside, which needs what a server gets.
    pub fn screen(&self, launch: &Launch) -> Launch {
        let mut screen = launch.clone();
        screen.argv.push("--standalone".into());
        let switches = server::NO_PROJECT_CONFIG.map(|(k, v)| (k.to_string(), v.to_string()));
        screen.env.extend(switches);
        if let Some(content) = &self.content {
            let name = rules::CONTENT_VARIABLE.to_string();
            screen.env.insert(name, content.clone());
        }
        screen
    }

    /// Tells Core, on a thread of its own, that the agent cannot be seen, until Core has heard.
    pub fn keep_telling(&self, core: Core) -> Telling {
        let (again, asked) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let notice = self.notice();
        std::thread::spawn(move || {
            keep_telling(&core, &notice, &asked);
            let _ = finished.send(());
        });
        Telling {
            again: Some(again),
            done,
        }
    }

    fn notice(&self) -> Value {
        let mut payload = json!({
            "session_id": self.conversation, "notification_type": "blind",
            "until_seeing": true,
        });
        if self.unsent {
            payload["unsent"] = json!(true);
        }
        payload
    }
}

/// Says `notice` again and again until Core has answered it, and once more for each word on
/// `again`. Ends when the sender is dropped.
fn keep_telling(core: &Core, notice: &Value, again: &Receiver<()>) {
    let mut pause = OWED_PAUSE;
    loop {
        // Only an answer counts: a Runner whose link to Core is down gives an error.
        let heard = core.event("Notification", notice.clone()).is_some();
        let next = if heard {
            again.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            again.recv_timeout(pause)
        };
        match next {
            Ok(()) => pause = OWED_PAUSE,
            Err(RecvTimeoutError::Timeout) => pause = (pause * 2).min(OWED_PAUSE_MAX),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The telling of a screen that runs alone. Dropping it ends the telling.
pub struct Telling {
    again: Option<mpsc::Sender<()>>,
    done: Receiver<()>,
}

impl Telling {
    /// Core took the run again: it may know nothing of what was said before.
    pub fn adopted(&self) {
        if let Some(again) = &self.again {
            let _ = again.send(());
        }
    }
}

impl Drop for Telling {
    fn drop(&mut self) {
        self.again = None;
        let _ = self.done.recv_timeout(NOTICE_LIMIT);
    }
}

struct Reporting {
    words: mpsc::Sender<Word>,
    done: Receiver<()>,
}

pub struct Opencode {
    server: Server,
    reading: Arc<AtomicBool>,
    /// What is to be told first, and the events that follow it.
    told_first: Option<(Conversation, Vec<Step>, Events)>,
    reporting: Option<Reporting>,
    /// When the run began to be stopped.
    stopping: Option<Instant>,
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
    // What became of the launch's message, for the report of the run's end.
    fate: &mut Option<MessageFate>,
) -> Start {
    // Until it is posted, it is not in the conversation.
    let message = helper.first_message.is_some() || helper.next_message.is_some();
    *fate = message.then_some(MessageFate::NotSent);
    if let Err(why) = server::check(helper) {
        return Start::Refused(why);
    }
    let Some(conversation) = conversation_of(&launch.argv) else {
        return Start::Refused("the launch of OpenCode names no conversation".into());
    };
    let content = rules::content_for(launch, terminal_env, say);
    let alone = |unsent| {
        Start::Alone(Alone {
            conversation: conversation.clone(),
            unsent,
            content: content.clone(),
        })
    };
    let started = Server::start(helper, launch, terminal_env, content.as_deref(), stop, say);
    let server = match started {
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
        stopping: None,
    };
    match opencode.join(helper, launch, &conversation, stop, fate) {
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
        fate: &mut Option<MessageFate>,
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
        let mut active = false;
        let mut conversation = Conversation::new(id.to_string());
        let mut first = vec![Step::Tell {
            event: "SessionStart",
            payload: json!({"session_id": id}),
        }];
        // A conversation that exists has children and totals already.
        if !empty {
            let mut tries = 0;
            let snapshot = loop {
                let mut known = BTreeSet::from([id.to_string()]);
                let asking = api.clone();
                let now = unless_stopped(stop, move || events::snapshot(&asking, &mut known))
                    .ok_or(Unjoined::Stopped)?
                    .ok_or_else(failed)?;
                tries += 1;
                // A server that never gives a list still gets an agent that is followed.
                if !now.unread || tries == JOIN_TRIES {
                    break now;
                }
                std::thread::sleep(Duration::from_millis(500));
            };
            active = snapshot.active.contains(id);
            first.extend(conversation.to_hook(&Seen::Resync(snapshot), Instant::now()));
        }
        // Never both: the first message only into an empty conversation.
        let message = match &helper.first_message {
            Some(first) if empty => Some(first),
            _ => helper.next_message.as_ref(),
        };
        if message.is_none() {
            *fate = None;
        }
        // The first message is left out: without a word from here Core would take the agent for
        // working until a turn that does not come.
        if message.is_none() && helper.first_message.is_some() && !active {
            first.push(Step::Tell {
                event: "Notification",
                payload: json!({"session_id": id, "notification_type": "idle_prompt"}),
            });
        }
        if let Some(message) = message {
            let path = format!("/api/session/{id}/prompt");
            let body = json!({"text": message});
            // The last look before the agent is given something to do.
            if stop() {
                return Err(Unjoined::Stopped);
            }
            // From here on only the server's word says where the message is.
            *fate = None;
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
                    *fate = after.whole.then_some(MessageFate::NotSent);
                    return Err(Unjoined::Unanswered {
                        unsent: after.whole,
                    });
                }
            }
            *fate = Some(MessageFate::Taken);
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
        let (words, heard) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let reporter = Reporter::new(core, self.server.api().clone());
        std::thread::spawn(move || {
            reporter.run(conversation, first, &events, &heard);
            let _ = finished.send(());
        });
        self.reporting = Some(Reporting { words, done });
    }

    /// Core took the run again, after it was away.
    pub fn adopted(&self) {
        if let Some(reporting) = &self.reporting {
            let _ = reporting.words.send(Word::Adopted);
        }
    }

    /// The server ended while the screen runs.
    pub fn server_died(&mut self) -> bool {
        self.server.gone()
    }

    /// The screen is about to be stopped: the reporter ends meanwhile, not after it.
    pub fn begin_stop(&mut self) {
        self.stopping.get_or_insert_with(Instant::now);
        if let Some(reporting) = &self.reporting {
            let _ = reporting.words.send(Word::Leave(false));
        }
    }

    /// What is left of the time for stopping.
    fn time_left(&self) -> Duration {
        match self.stopping {
            Some(began) => STOP_BUDGET.saturating_sub(began.elapsed()),
            None => STOP_BUDGET,
        }
    }

    /// Ends the reporter. With `over`, every open question is first said to be over.
    pub fn leave(&mut self, over: bool) {
        let limit = LEAVE_LIMIT.min(self.time_left());
        if let Some(reporting) = self.reporting.take() {
            let _ = reporting.words.send(Word::Leave(over));
            let _ = reporting.done.recv_timeout(limit);
        }
    }

    fn stop_server(&mut self) {
        self.reading.store(true, Ordering::SeqCst);
        let limit = self.time_left();
        self.server.stop_within(limit);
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

/// What the reporter is told by the run.
enum Word {
    /// Core took the run again: it may know nothing of what was said before.
    Adopted,
    /// The run ends. With `true`, every open question is first said to be over.
    Leave(bool),
}

/// A permission request that the server has open.
struct Pending {
    session: String,
    payload: Value,
    /// The order in which the server asked: the oldest is asked first.
    asked: u64,
    /// Core said that it waits for nothing: the waiting does not ask it again.
    told: bool,
    wait: Option<Wait>,
    /// Since when Core has had it no more, and how often that has happened.
    lost_since: Option<Instant>,
    lost: u32,
}

/// Core missed something, and is to be told where the agent stands.
struct Owed {
    next: Instant,
    pause: Duration,
    adopted: bool,
}

struct Reporter {
    core: Core,
    api: Api,
    open: HashMap<String, Pending>,
    /// Waits of requests that are over.
    ended: Vec<Wait>,
    /// Those that have not yet said all of it.
    closing: Vec<Wait>,
    /// A request is over: the open forms are to be told again.
    forms_due: bool,
    owed: Option<Owed>,
    /// The end of a turn did not reach Core.
    end_missed: bool,
    next_asked: u64,
}

impl Reporter {
    fn new(core: Core, api: Api) -> Reporter {
        Reporter {
            core,
            api,
            open: HashMap::new(),
            ended: Vec::new(),
            closing: Vec::new(),
            forms_due: false,
            owed: None,
            end_missed: false,
            next_asked: 0,
        }
    }

    fn run(
        mut self,
        mut conversation: Conversation,
        first: Vec<Step>,
        events: &Events,
        words: &Receiver<Word>,
    ) {
        for step in first {
            self.take(step);
        }
        let over = loop {
            match words.try_recv() {
                Ok(Word::Leave(over)) => break over,
                Ok(Word::Adopted) => {
                    self.owed = Some(Owed {
                        next: Instant::now(),
                        pause: OWED_PAUSE,
                        adopted: true,
                    });
                }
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
            self.tell_forms(&conversation);
            self.catch_up(&conversation);
            self.ask_the_lost();
            self.ask_the_waiting();
        };
        let open = self.open.into_values().filter_map(|p| p.wait);
        let waits: Vec<Wait> = open.chain(self.ended).chain(self.closing).collect();
        for wait in &waits {
            if over {
                wait.over();
            } else {
                wait.leave();
            }
        }
        for wait in waits {
            wait.join();
        }
    }

    /// Tells one thing; a failure is remembered.
    fn tell(&mut self, event: &str, payload: Value) -> bool {
        let heard = self.core.event(event, payload).is_some();
        if matches!(event, "Stop" | "StopFailure" | "Interrupt") {
            self.end_missed = !heard;
        }
        if !heard {
            self.missed();
        }
        heard
    }

    fn missed(&mut self) {
        self.owed.get_or_insert_with(|| Owed {
            next: Instant::now() + OWED_PAUSE,
            pause: OWED_PAUSE,
            adopted: false,
        });
    }

    fn take(&mut self, step: Step) {
        match step {
            Step::Tell { event, payload } => {
                self.tell(event, payload);
            }
            Step::Ask {
                session,
                request,
                payload,
            } => {
                self.next_asked += 1;
                let pending = Pending {
                    session,
                    payload,
                    asked: self.next_asked,
                    told: false,
                    wait: None,
                    lost_since: None,
                    lost: 0,
                };
                self.open.insert(request.clone(), pending);
                self.ask(&request);
            }
            Step::Over { request } => match self.open.remove(&request).and_then(|p| p.wait) {
                Some(wait) => {
                    wait.over();
                    self.closing.push(wait);
                }
                None => self.forms_due = true,
            },
        }
    }

    /// Core is to have closed the question first: the word of a form says nothing while one is
    /// open. So each wait is let to end.
    fn tell_forms(&mut self, conversation: &Conversation) {
        let (done, closing) = std::mem::take(&mut self.closing)
            .into_iter()
            .partition::<Vec<_>, _>(Wait::done);
        self.closing = closing;
        self.forms_due |= !done.is_empty();
        self.ended.extend(done);
        if std::mem::take(&mut self.forms_due) {
            for step in conversation.open_forms() {
                self.take(step);
            }
        }
    }

    /// Waits that still hold a question: a finished one holds none.
    fn waiting(&self) -> usize {
        let open = self.open.values().filter_map(|p| p.wait.as_ref());
        open.chain(&self.closing)
            .chain(&self.ended)
            .filter(|w| !w.done())
            .count()
    }

    /// Asks Core about an open request and waits for the owner's answer. False when Core did
    /// not hear. A request without a wait waits its turn while `MAX_WAITS` are open.
    fn ask(&mut self, request: &str) -> bool {
        let full = self.waiting() >= MAX_WAITS;
        let Some(pending) = self.open.get_mut(request) else {
            return true;
        };
        if full && pending.wait.is_none() {
            return true;
        }
        pending.lost_since = None;
        let Some(heard) = self
            .core
            .event("PermissionRequest", pending.payload.clone())
        else {
            self.missed();
            return false;
        };
        // Without a question id Core waits for nothing.
        if let Some(question) = heard["question_id"].as_str() {
            let about = Request {
                session: pending.session.clone(),
                request: request.to_string(),
                question: question.to_string(),
            };
            pending.wait = Some(Wait::start(self.core.clone(), self.api.clone(), about));
        } else {
            pending.told = true;
        }
        true
    }

    /// Asks the oldest request that has no wait yet, while there is room for another wait.
    fn ask_the_waiting(&mut self) {
        self.ended.retain(|wait| !wait.done());
        if self.owed.is_some() {
            return;
        }
        while self.waiting() < MAX_WAITS {
            let next = self
                .open
                .iter()
                .filter(|(_, p)| p.wait.is_none() && !p.told)
                .min_by_key(|(_, p)| p.asked)
                .map(|(request, _)| request.clone());
            let Some(request) = next else {
                break;
            };
            if !self.ask(&request) {
                break;
            }
        }
    }

    /// Asks again what Core has lost, more slowly each time.
    fn ask_the_lost(&mut self) {
        let mut due = Vec::new();
        for (request, pending) in &mut self.open {
            if !pending.wait.as_ref().is_some_and(Wait::lost) {
                continue;
            }
            let since = *pending.lost_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= OWED_PAUSE * (1 << pending.lost.min(5)) {
                due.push(request.clone());
            }
        }
        for request in due {
            if let Some(pending) = self.open.get_mut(&request) {
                pending.lost += 1;
                self.ended.extend(pending.wait.take());
            }
            self.ask(&request);
        }
    }

    /// Sends what Core is owed: where the agent stands, then the requests that have no wait.
    fn catch_up(&mut self, conversation: &Conversation) {
        let now = Instant::now();
        if self.owed.as_ref().is_none_or(|o| now < o.next) {
            return;
        }
        let Some(owed) = self.owed.take() else {
            return;
        };
        let with_end = owed.adopted || self.end_missed;
        let mut heard = conversation
            .present(with_end)
            .into_iter()
            .all(|step| match step {
                Step::Tell { event, payload } => self.tell(event, payload),
                Step::Ask { .. } | Step::Over { .. } => true,
            });
        let unasked: Vec<String> = self
            .open
            .iter()
            .filter(|(_, p)| p.wait.is_none())
            .map(|(request, _)| request.clone())
            .collect();
        heard = heard
            && unasked.iter().all(|request| {
                if let Some(pending) = self.open.get_mut(request) {
                    pending.told = false;
                }
                self.ask(request)
            });
        self.owed = (!heard).then(|| {
            let pause = (owed.pause * 2).min(OWED_PAUSE_MAX);
            Owed {
                next: Instant::now() + pause,
                pause,
                adopted: owed.adopted,
            }
        });
    }
}
