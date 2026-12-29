//! What the server of an OpenCode agent says, turned into what Core hears.
//!
//! One server holds several sessions: the agent's, its subagents' and those the owner makes with
//! `/new`. Core knows one agent, so the sum over the sessions is made here: a turn of the agent
//! has ended only when no session of the server runs or asks. Nothing here reads or writes
//! anything; time is given by the caller.
//!
//! Events are words from outside. One that cannot be read is dropped and counted, ids are held to
//! what an id looks like (they go into paths), and texts are capped.

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::{UsageTotals, EVENT_USAGE};

/// A held end is sent when nothing has run or asked for this long.
pub const QUIET: Duration = Duration::from_secs(1);
/// Without a stream for this long, the owner is told that the agent cannot be seen.
pub const LOST: Duration = Duration::from_secs(30);
/// Longest text of an event that is passed on. Core shows far less.
const MAX_TEXT: usize = 64 * 1024;
/// Longest id of a tool call that is kept.
const MAX_CALL_ID: usize = 256;

/// What has arrived from the server.
#[derive(Debug)]
pub enum Seen {
    /// The stream is open.
    Connected,
    Event(Value),
    /// A line of the stream that is no event.
    Unreadable,
    /// The stream ended; what happens from now on is not sent again.
    Cut,
    /// The state as the server tells it after a new connection, and at a resume.
    Resync(Snapshot),
}

#[derive(Debug, Default)]
pub struct Snapshot {
    /// The sessions that run.
    pub active: BTreeSet<String>,
    pub sessions: Vec<SessionNow>,
    /// What a session that runs asks could not be read: a request may wait unseen.
    pub unread: bool,
}

/// One session now. What could not be asked is `None`: nothing is concluded from it.
#[derive(Debug, Default)]
pub struct SessionNow {
    pub id: String,
    pub info: Option<Value>,
    pub permissions: Option<Vec<Value>>,
    pub forms: Option<Vec<Value>>,
}

/// What is to be done about it, in order.
#[derive(Debug, PartialEq)]
pub enum Step {
    Tell {
        event: &'static str,
        payload: Value,
    },
    /// A permission request: tell Core, and wait for the owner's answer.
    Ask {
        session: String,
        request: String,
        payload: Value,
    },
    /// The request is answered or gone: its wait ends.
    Over {
        request: String,
    },
}

#[derive(Default)]
struct Note {
    parent: Option<String>,
    agent: Option<String>,
    running: bool,
    /// A `SubagentStart` was told and no `SubagentStop` yet.
    announced: bool,
    requests: BTreeSet<String>,
    forms: BTreeSet<String>,
    /// The last text of the running or last execution.
    text: Option<String>,
    model: Option<String>,
    /// Totals that wait for the model they belong to.
    pending: Option<UsageTotals>,
    told: Option<UsageTotals>,
    /// Calls that run: the tool and its input.
    calls: HashMap<String, (String, Value)>,
}

pub struct Conversation {
    /// The agent's own session.
    root: String,
    sessions: BTreeMap<String, Note>,
    /// Requests and forms already seen, so that none is asked twice.
    seen: HashSet<String>,
    /// The end of the agent's turn, until the server is quiet.
    held: Option<(&'static str, Value)>,
    /// The end that was told last, while no turn has begun since.
    last_end: Option<(&'static str, Value)>,
    quiet_since: Option<Instant>,
    /// A turn began while something asked. Core takes questions away at the start of a turn, so
    /// it hears of this one when nothing asks.
    prompt_due: bool,
    /// The turn of a sent message has not been seen yet.
    expected: bool,
    down_since: Option<Instant>,
    blind: bool,
    dropped: u64,
}

/// An id as OpenCode makes them.
pub fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn id_of(value: &Value) -> Option<String> {
    value.as_str().filter(|v| is_id(v)).map(str::to_string)
}

fn cut(text: &str) -> &str {
    cut_to(text, MAX_TEXT)
}

fn cut_to(text: &str, longest: usize) -> &str {
    let mut end = text.len().min(longest);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The id of a tool call is the model provider's and may hold any character. It goes into no
/// path, so it is only capped.
fn call_id(value: &Value) -> Option<String> {
    let id = value.as_str().filter(|id| !id.is_empty())?;
    Some(cut_to(id, MAX_CALL_ID).to_string())
}

fn capped(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(cut(s).to_string()),
        Value::Array(a) => Value::Array(a.iter().map(capped).collect()),
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| (cut(k).to_string(), capped(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

fn model_of(model: &Value) -> Option<String> {
    let (provider, id) = (model["providerID"].as_str()?, model["id"].as_str()?);
    Some(cut(&format!("{provider}/{id}")).to_string())
}

fn totals_of(conversation: &str, value: &Value) -> Option<UsageTotals> {
    let tokens = value.get("tokens")?;
    let count = |v: &Value| v.as_u64().unwrap_or(0);
    tokens["input"].as_u64()?;
    Some(UsageTotals {
        conversation_id: conversation.to_string(),
        model: String::new(),
        input_tokens: count(&tokens["input"]),
        output_tokens: count(&tokens["output"]).saturating_add(count(&tokens["reasoning"])),
        cache_read_tokens: count(&tokens["cache"]["read"]),
        cache_write_tokens: count(&tokens["cache"]["write"]),
        cost_usd: value["cost"].as_f64(),
    })
}

/// How an execution ended: the event, and what it brings.
enum End<'a> {
    Succeeded,
    Failed(&'a Value),
    Interrupted,
}

impl Conversation {
    pub fn new(root: String) -> Self {
        let mut sessions = BTreeMap::new();
        sessions.insert(root.clone(), Note::default());
        Self {
            root,
            sessions,
            seen: HashSet::new(),
            held: None,
            last_end: None,
            quiet_since: None,
            prompt_due: false,
            expected: false,
            down_since: None,
            blind: false,
            dropped: 0,
        }
    }

    /// A message was sent: a turn is to come. Core takes the agent for working, also when the
    /// whole turn passes while the stream is away.
    pub fn expect_turn(&mut self) {
        self.expected = true;
    }

    /// Events that could not be read.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    fn note(&mut self, id: &str) -> &mut Note {
        self.sessions.entry(id.to_string()).or_default()
    }

    fn any_asks(&self) -> bool {
        self.sessions
            .values()
            .any(|n| !n.requests.is_empty() || !n.forms.is_empty())
    }

    fn any_runs(&self) -> bool {
        self.sessions.values().any(|n| n.running)
    }

    /// What every event of a session says about it.
    fn payload(&self, sid: &str) -> Value {
        let mut payload = json!({"session_id": sid});
        let Some(note) = self.sessions.get(sid) else {
            return payload;
        };
        if note.parent.is_some() {
            payload["agent_id"] = json!(sid);
            payload["agent_type"] = json!(note.agent.as_deref().unwrap_or("subagent"));
        }
        if let Some(model) = &note.model {
            payload["model"] = json!(model);
        }
        payload
    }

    fn tell(&self, sid: &str, event: &'static str, more: Value) -> Step {
        let mut payload = self.payload(sid);
        if let (Some(payload), Value::Object(more)) = (payload.as_object_mut(), more) {
            payload.extend(more);
        }
        Step::Tell { event, payload }
    }

    pub fn to_hook(&mut self, seen: &Seen, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        match seen {
            Seen::Connected => self.down_since = None,
            Seen::Cut => {
                self.down_since.get_or_insert(now);
            }
            Seen::Unreadable => self.dropped += 1,
            Seen::Event(event) => {
                if self.event(event, &mut steps).is_none() {
                    self.dropped += 1;
                }
            }
            Seen::Resync(snapshot) => self.resync(snapshot, &mut steps),
        }
        if self.prompt_due && !self.any_asks() {
            self.prompt_due = false;
            let running = self
                .sessions
                .iter()
                .find(|(_, n)| n.running && n.parent.is_none());
            if let Some(sid) = running.map(|(sid, _)| sid.clone()) {
                steps.push(self.tell(&sid, "UserPromptSubmit", Value::Null));
            }
        }
        if self.any_runs() || self.any_asks() {
            self.quiet_since = None;
        }
        steps
    }

    /// What time alone brings: the held end of a turn, and the word that nothing can be seen.
    pub fn due(&mut self, now: Instant) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.any_runs() || self.any_asks() || self.down_since.is_some() {
            self.quiet_since = None;
        } else if self.held.is_some() {
            let since = *self.quiet_since.get_or_insert(now);
            if now.duration_since(since) >= QUIET {
                if let Some((event, payload)) = self.held.take() {
                    self.last_end = Some((event, payload.clone()));
                    steps.push(Step::Tell { event, payload });
                }
            }
        }
        let lost = self
            .down_since
            .is_some_and(|at| now.duration_since(at) >= LOST);
        if lost && !self.blind {
            self.blind = true;
            steps.push(self.blind_notice());
        }
        steps
    }

    /// What Core is to hear when it may have missed something: where the agent stands now,
    /// without the permission requests. `with_end` also tells the last end of a turn again.
    pub fn present(&self, with_end: bool) -> Vec<Step> {
        let mut steps = vec![self.tell(&self.root, "SessionStart", Value::Null)];
        let running = self
            .sessions
            .iter()
            .find(|(_, n)| n.running && n.parent.is_none());
        match running {
            Some((sid, _)) if !self.any_asks() => {
                steps.push(self.tell(sid, "UserPromptSubmit", Value::Null));
            }
            // A held end goes by itself.
            None if with_end && self.held.is_none() => {
                if let Some((event, payload)) = &self.last_end {
                    let (event, payload) = (*event, payload.clone());
                    steps.push(Step::Tell { event, payload });
                }
            }
            _ => {}
        }
        for (sid, note) in &self.sessions {
            if let Some(Ok(payload)) = note.told.as_ref().map(serde_json::to_value) {
                let event = EVENT_USAGE;
                steps.push(Step::Tell { event, payload });
            }
            if !note.forms.is_empty() {
                steps.push(self.form_notice(sid));
            }
        }
        steps.push(if self.blind {
            self.blind_notice()
        } else {
            self.seeing_notice()
        });
        steps
    }

    /// `None` for an event that lacks what it must have.
    fn event(&mut self, event: &Value, steps: &mut Vec<Step>) -> Option<()> {
        let kind = event.get("type")?.as_str()?;
        let data = event.get("data")?;
        data.as_object()?;
        let session = || id_of(&data["sessionID"]);
        match kind {
            "session.created" => {
                let sid = session()?;
                let new = !self.sessions.contains_key(&sid);
                if let Some(parent) = id_of(&data["parentID"]) {
                    let note = self.note(&sid);
                    note.parent = Some(parent);
                    note.agent = data["agent"].as_str().map(|a| cut(a).to_string());
                    if !note.announced {
                        note.announced = true;
                        steps.push(self.tell(&sid, "SubagentStart", Value::Null));
                    }
                } else if new {
                    // The agent's own session is told by `yard run` itself, at every start. One
                    // made later is the owner's `/new`, and the agent's own from then on.
                    self.note(&sid);
                    self.root = sid.clone();
                    // A message was sent to the one before, not to this one.
                    self.expected = false;
                    steps.push(self.tell(&sid, "SessionStart", Value::Null));
                }
            }
            "session.execution.started" => self.began(&session()?, steps),
            "session.execution.succeeded" => self.ended(&session()?, End::Succeeded, steps),
            "session.execution.failed" => {
                let sid = session()?;
                self.ended(&sid, End::Failed(&data["error"]), steps);
            }
            "session.execution.interrupted" => self.ended(&session()?, End::Interrupted, steps),
            "session.tool.input.started" => {
                let (sid, call) = (session()?, call_id(&data["id"])?);
                let name = cut(data["name"].as_str()?).to_string();
                self.note(&sid).calls.insert(call, (name, Value::Null));
            }
            "session.tool.called" => {
                let (sid, call) = (session()?, call_id(&data["id"])?);
                let (name, input) = self
                    .note(&sid)
                    .calls
                    .entry(call.clone())
                    .or_insert_with(|| ("tool".into(), Value::Null));
                *input = capped(&data["input"]);
                let more = json!({"tool_name": name, "tool_input": input, "tool_use_id": call});
                steps.push(self.tell(&sid, "PreToolUse", more));
            }
            "session.tool.success" | "session.tool.failed" => {
                let (sid, call) = (session()?, call_id(&data["id"])?);
                let (name, input) = self
                    .note(&sid)
                    .calls
                    .remove(&call)
                    .unwrap_or_else(|| ("tool".into(), Value::Null));
                let mut more = json!({"tool_name": name, "tool_input": input, "tool_use_id": call});
                let event = if kind == "session.tool.success" {
                    "PostToolUse"
                } else {
                    more["error"] = capped(&data["error"]["message"]);
                    "PostToolUseFailure"
                };
                steps.push(self.tell(&sid, event, more));
                // Core takes a tool's end for the end of a wait; what is open still waits.
                let asking = |open: fn(&Note) -> bool| {
                    let found = self.sessions.iter().find(|(_, n)| open(n));
                    found.map(|(sid, _)| sid.clone())
                };
                if let Some(asking) = asking(|n| !n.forms.is_empty()) {
                    steps.push(self.form_notice(&asking));
                } else if let Some(asking) = asking(|n| !n.requests.is_empty()) {
                    let more = json!({"notification_type": "permission_prompt"});
                    steps.push(self.tell(&asking, "Notification", more));
                }
            }
            "permission.asked" => {
                let sid = session()?;
                id_of(&data["id"])?;
                self.asked(&sid, data, steps);
            }
            "permission.replied" => {
                let (sid, request) = (session()?, id_of(&data["requestID"])?);
                if self.note(&sid).requests.remove(&request) {
                    steps.push(Step::Over { request });
                }
            }
            "form.created" => {
                let form = &data["form"];
                let (sid, id) = (id_of(&form["sessionID"])?, id_of(&form["id"])?);
                if self.seen.insert(id.clone()) {
                    self.note(&sid).forms.insert(id);
                    steps.push(self.form_notice(&sid));
                }
            }
            "form.replied" | "form.cancelled" => {
                let id = id_of(&data["id"])?;
                for note in self.sessions.values_mut() {
                    // Core is to hear that the wait is over, as after a resync.
                    self.prompt_due |= note.forms.remove(&id);
                }
            }
            "session.text.ended" => {
                let sid = session()?;
                let text = cut(data["text"].as_str()?).to_string();
                self.note(&sid).text = Some(text);
            }
            "session.step.started" => {
                let sid = session()?;
                let model = model_of(&data["model"])?;
                let note = self.note(&sid);
                note.model = Some(model);
                self.usage(&sid, false, steps);
            }
            "session.usage.updated" => {
                let sid = session()?;
                let totals = totals_of(&sid, data)?;
                self.note(&sid).pending = Some(totals);
                self.usage(&sid, false, steps);
            }
            // A kind this does not know says nothing to Core.
            _ => {}
        }
        Some(())
    }

    /// Every form that is open. Core drops the word of one while a permission is open, and
    /// takes its wait to be over when the permission is.
    pub fn open_forms(&self) -> Vec<Step> {
        let asking = self.sessions.iter().filter(|(_, n)| !n.forms.is_empty());
        asking.map(|(sid, _)| self.form_notice(sid)).collect()
    }

    fn blind_notice(&self) -> Step {
        self.tell(
            &self.root,
            "Notification",
            json!({"notification_type": "blind", "until_seeing": true}),
        )
    }

    /// The stream is back and the state was read: Core takes the warning back.
    fn seeing_notice(&self) -> Step {
        self.tell(
            &self.root,
            "Notification",
            json!({"notification_type": "seeing"}),
        )
    }

    fn form_notice(&self, sid: &str) -> Step {
        self.tell(
            sid,
            "Notification",
            json!({"notification_type": "elicitation_dialog"}),
        )
    }

    /// Tells the waiting totals of a session once their model is known; at the end of an
    /// execution they go as they are.
    fn usage(&mut self, sid: &str, at_end: bool, steps: &mut Vec<Step>) {
        let note = self.note(sid);
        let model = match &note.model {
            Some(model) => model.clone(),
            None if at_end => "unknown".into(),
            None => return,
        };
        let Some(mut totals) = note.pending.take() else {
            return;
        };
        totals.model = model;
        let same = note.told.as_ref().is_some_and(|told| {
            UsageTotals {
                model: totals.model.clone(),
                ..told.clone()
            } == totals
        });
        let nothing = note.told.is_none()
            && totals.input_tokens == 0
            && totals.output_tokens == 0
            && totals.cache_read_tokens == 0
            && totals.cache_write_tokens == 0;
        if same || nothing {
            return;
        }
        note.told = Some(totals.clone());
        if let Ok(payload) = serde_json::to_value(totals) {
            steps.push(Step::Tell {
                event: EVENT_USAGE,
                payload,
            });
        }
    }

    fn began(&mut self, sid: &str, steps: &mut Vec<Step>) {
        self.expected &= sid != self.root;
        let note = self.note(sid);
        note.running = true;
        note.text = None;
        if note.parent.is_some() {
            if !note.announced {
                note.announced = true;
                steps.push(self.tell(sid, "SubagentStart", Value::Null));
            }
            return;
        }
        self.held = None;
        self.last_end = None;
        if self.any_asks() {
            self.prompt_due = true;
        } else {
            steps.push(self.tell(sid, "UserPromptSubmit", Value::Null));
        }
    }

    fn ended(&mut self, sid: &str, end: End, steps: &mut Vec<Step>) {
        self.expected &= sid != self.root;
        let note = self.note(sid);
        note.running = false;
        note.calls.clear();
        let forms = std::mem::take(&mut note.forms);
        let requests = std::mem::take(&mut note.requests);
        // A late event for one of these comes after the end, so it is asked again.
        for id in forms.iter().chain(&requests) {
            self.seen.remove(id);
        }
        // An interrupt drops a request without an event.
        for request in requests {
            steps.push(Step::Over { request });
        }
        self.usage(sid, true, steps);
        let note = self.note(sid);
        if note.parent.is_some() {
            if std::mem::take(&mut note.announced) {
                steps.push(self.tell(sid, "SubagentStop", Value::Null));
            }
            return;
        }
        let text = note.text.clone();
        let (event, more) = match end {
            End::Succeeded => {
                let more = text.map(|t| json!({"last_assistant_message": t}));
                ("Stop", more.unwrap_or(Value::Null))
            }
            End::Failed(error) => (
                "StopFailure",
                json!({
                    "error": capped(&error["message"]),
                    "error_details": capped(&error["type"]),
                }),
            ),
            End::Interrupted => ("Interrupt", Value::Null),
        };
        self.prompt_due = false;
        if let Step::Tell { event, payload } = self.tell(sid, event, more) {
            self.held = Some((event, payload));
        }
    }

    fn asked(&mut self, sid: &str, data: &Value, steps: &mut Vec<Step>) {
        let Some(request) = id_of(&data["id"]) else {
            return;
        };
        if !self.seen.insert(request.clone()) {
            return;
        }
        let call = call_id(&data["source"]["id"]).unwrap_or_default();
        let note = self.note(sid);
        note.requests.insert(request.clone());
        let (name, input, incomplete) = match note.calls.get(&call) {
            Some((name, input)) if !input.is_null() => {
                // A string that `capped` cut is this long at the least.
                let command = input["command"].as_str();
                let cut_off = command.is_some_and(|c| c.len() > MAX_TEXT - 4);
                (name.clone(), input.clone(), cut_off)
            }
            // The call was not seen: the request names parts of it, which make no command.
            _ => {
                let action = cut(data["action"].as_str().unwrap_or("tool")).to_string();
                let input = json!({"resources": capped(&data["resources"])});
                (action, input, true)
            }
        };
        let mut payload = self.payload(sid);
        payload["tool_name"] = json!(name);
        payload["tool_input"] = input;
        if let Some(action) = data["action"].as_str() {
            let resources = match &data["resources"] {
                resources @ Value::Array(_) => capped(resources),
                _ => json!([]),
            };
            payload["permission"] = json!({"action": cut(action), "resources": resources});
        }
        if incomplete {
            payload["incomplete"] = json!(true);
        }
        steps.push(Step::Ask {
            session: sid.to_string(),
            request,
            payload,
        });
    }

    fn resync(&mut self, snapshot: &Snapshot, steps: &mut Vec<Step>) {
        self.down_since = None;
        let was_blind = std::mem::take(&mut self.blind);
        for now in &snapshot.sessions {
            let note = self.note(&now.id);
            if let Some(info) = &now.info {
                if let Some(parent) = id_of(&info["parentID"]) {
                    note.parent = Some(parent);
                    note.agent = info["agent"].as_str().map(|a| cut(a).to_string());
                }
            }
        }
        for sid in &snapshot.active {
            if is_id(sid) && !self.note(sid).running {
                self.began(sid, steps);
            }
        }
        for now in &snapshot.sessions {
            let sid = now.id.as_str();
            if let Some(permissions) = &now.permissions {
                let listed: HashSet<&str> = permissions
                    .iter()
                    .filter_map(|p| p["id"].as_str())
                    .collect();
                let note = self.note(sid);
                let gone: Vec<String> = note
                    .requests
                    .iter()
                    .filter(|r| !listed.contains(r.as_str()))
                    .cloned()
                    .collect();
                for request in gone {
                    note.requests.remove(&request);
                    steps.push(Step::Over { request });
                }
                for request in permissions {
                    self.asked(sid, request, steps);
                }
            }
            if let Some(forms) = &now.forms {
                let listed: BTreeSet<String> =
                    forms.iter().filter_map(|f| id_of(&f["id"])).collect();
                let note = self.note(sid);
                let before = note.forms.len();
                note.forms.retain(|f| listed.contains(f));
                // Answered while away: the agent works again, and Core is to hear so.
                self.prompt_due |= self.sessions[sid].forms.len() < before;
                for id in listed {
                    if self.seen.insert(id.clone()) {
                        self.note(sid).forms.insert(id);
                        steps.push(self.form_notice(sid));
                    }
                }
            }
            if let Some(totals) = now.info.as_ref().and_then(|i| totals_of(sid, i)) {
                self.note(sid).pending = Some(totals);
                let idle = !snapshot.active.contains(sid);
                self.usage(sid, idle, steps);
            }
        }
        // What ran and no longer does has ended: as `outcome` says, when it is there.
        let over: Vec<String> = self
            .sessions
            .iter()
            .filter(|(sid, n)| {
                let ran = n.running || (self.expected && **sid == self.root);
                ran && !snapshot.active.contains(*sid)
            })
            .map(|(sid, _)| sid.clone())
            .collect();
        for sid in over {
            let outcome = snapshot
                .sessions
                .iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.info.as_ref()?["outcome"].as_str());
            let end = match outcome {
                Some("failed") => End::Failed(&Value::Null),
                Some("interrupted") => End::Interrupted,
                _ => End::Succeeded,
            };
            self.note(&sid).text = None;
            self.ended(&sid, end, steps);
        }
        // Core takes "blind" back with the word that the stream is back, which needs all of it.
        if snapshot.unread {
            self.blind = true;
            if !was_blind {
                steps.push(self.blind_notice());
            }
        } else if was_blind {
            steps.push(self.seeing_notice());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "ses_root";
    const CHILD: &str = "ses_child";

    struct Sum {
        conversation: Conversation,
        now: Instant,
    }

    impl Sum {
        fn new() -> Self {
            Self {
                conversation: Conversation::new(ROOT.into()),
                now: Instant::now(),
            }
        }

        fn see(&mut self, kind: &str, data: Value) -> Vec<String> {
            let seen = Seen::Event(json!({"type": kind, "data": data}));
            names(&self.conversation.to_hook(&seen, self.now))
        }

        fn of(&mut self, sid: &str, kind: &str) -> Vec<String> {
            self.see(
                &format!("session.execution.{kind}"),
                json!({"sessionID": sid}),
            )
        }

        fn child(&mut self) -> Vec<String> {
            self.see(
                "session.created",
                json!({"sessionID": CHILD, "parentID": ROOT, "agent": "general"}),
            )
        }

        fn after(&mut self, millis: u64) -> Vec<String> {
            self.now += Duration::from_millis(millis);
            names(&self.conversation.due(self.now))
        }
    }

    fn names(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|s| match s {
                Step::Tell { event, .. } => event.to_string(),
                Step::Ask { request, .. } => format!("ask {request}"),
                Step::Over { request } => format!("over {request}"),
            })
            .collect()
    }

    fn none() -> Vec<String> {
        Vec::new()
    }

    fn last_tell(steps: &[Step]) -> (&'static str, Value) {
        match steps.last() {
            Some(Step::Tell { event, payload }) => (event, payload.clone()),
            other => panic!("the last step is not a tell: {other:?}"),
        }
    }

    #[test]
    fn a_new_session_is_the_agents_own_from_then_on() {
        let mut sum = Sum::new();
        let new = "ses_new";
        assert_eq!(
            sum.see("session.created", json!({"sessionID": new})),
            ["SessionStart"]
        );
        // Telling Core again where the agent stands must not bring back the one before.
        let Some(Step::Tell { event, payload }) =
            sum.conversation.present(false).into_iter().next()
        else {
            panic!("nothing told");
        };
        assert_eq!(
            (event, &payload["session_id"]),
            ("SessionStart", &json!(new))
        );
    }

    #[test]
    fn a_new_session_has_no_turn_to_come() {
        let mut sum = Sum::new();
        sum.conversation.expect_turn();
        sum.see("session.created", json!({"sessionID": "ses_new"}));
        let idle = Seen::Resync(Snapshot {
            active: BTreeSet::new(),
            sessions: Vec::new(),
            unread: false,
        });
        assert_eq!(names(&sum.conversation.to_hook(&idle, sum.now)), none());
        sum.after(0);
        assert_eq!(sum.after(5000), none(), "no end of a turn that never was");
    }

    #[test]
    fn the_end_of_a_turn_waits_until_nothing_has_run_for_a_second() {
        let mut sum = Sum::new();
        assert_eq!(sum.of(ROOT, "started"), ["UserPromptSubmit"]);
        assert_eq!(sum.of(ROOT, "succeeded"), none());
        assert_eq!(sum.after(0), none());
        assert_eq!(sum.after(900), none());
        assert_eq!(sum.after(100), ["Stop"]);
        assert_eq!(sum.after(5000), none(), "once");
    }

    #[test]
    fn a_child_that_runs_or_asks_holds_the_parents_end() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        assert_eq!(sum.child(), ["SubagentStart"]);
        assert_eq!(sum.of(CHILD, "started"), none());
        sum.of(ROOT, "failed");
        assert_eq!(sum.after(10_000), none());
        sum.see(
            "permission.asked",
            json!({"sessionID": CHILD, "id": "per_1"}),
        );
        assert_eq!(sum.after(10_000), none());
        assert_eq!(sum.of(CHILD, "succeeded"), ["over per_1", "SubagentStop"]);
        assert_eq!(sum.after(0), none());
        assert_eq!(sum.after(1000), ["StopFailure"]);
    }

    #[test]
    fn a_turn_that_begins_again_drops_the_held_end() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        sum.of(ROOT, "succeeded");
        assert_eq!(sum.after(500), none());
        assert_eq!(sum.of(ROOT, "started"), ["UserPromptSubmit"]);
        assert_eq!(sum.after(10_000), none());
    }

    #[test]
    fn a_turn_that_begins_while_something_asks_is_told_when_it_has_its_answer() {
        let mut sum = Sum::new();
        sum.child();
        sum.of(CHILD, "started");
        sum.see(
            "permission.asked",
            json!({"sessionID": CHILD, "id": "per_1"}),
        );
        assert_eq!(sum.of(ROOT, "started"), none());
        let replied = sum.see(
            "permission.replied",
            json!({"sessionID": CHILD, "requestID": "per_1"}),
        );
        assert_eq!(replied, ["over per_1", "UserPromptSubmit"]);
    }

    #[test]
    fn a_tools_end_leaves_an_open_form_asking() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let form = json!({"form": {"id": "frm_1", "sessionID": ROOT}});
        assert_eq!(sum.see("form.created", form), ["Notification"]);
        let done = sum.see(
            "session.tool.success",
            json!({"sessionID": ROOT, "id": "c"}),
        );
        assert_eq!(done, ["PostToolUse", "Notification"]);
    }

    #[test]
    fn a_tool_calls_id_is_the_providers_and_is_only_capped() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let id = "call:1/ü.{x} y";
        let data = json!({"sessionID": ROOT, "id": id, "name": "shell"});
        sum.see("session.tool.input.started", data);
        let data = json!({"sessionID": ROOT, "id": id, "input": {"command": "ls"}});
        assert_eq!(sum.see("session.tool.called", data), ["PreToolUse"]);
        // the request finds its call by the same id
        let data = json!({"sessionID": ROOT, "id": "per_1", "source": {"id": id}});
        let steps = sum.conversation.to_hook(
            &Seen::Event(json!({"type": "permission.asked", "data": data})),
            sum.now,
        );
        let [Step::Ask { payload, .. }] = &steps[..] else {
            panic!("{steps:?}");
        };
        assert_eq!(payload["tool_input"]["command"], "ls");
        let done = json!({"type": "session.tool.success", "data": {"sessionID": ROOT, "id": id}});
        let steps = sum.conversation.to_hook(&Seen::Event(done), sum.now);
        // the second says that the request is open still
        let [Step::Tell { payload, .. }, _] = &steps[..] else {
            panic!("{steps:?}");
        };
        assert_eq!(payload["tool_use_id"], id);
        assert_eq!(payload["tool_name"], "shell");

        let long = json!({"type": "session.tool.called",
            "data": {"sessionID": ROOT, "id": "é".repeat(300), "input": {}}});
        let steps = sum.conversation.to_hook(&Seen::Event(long), sum.now);
        let [Step::Tell { payload, .. }] = &steps[..] else {
            panic!("{steps:?}");
        };
        assert_eq!(payload["tool_use_id"], "é".repeat(128));
        assert_eq!(sum.conversation.dropped(), 0);
    }

    #[test]
    fn a_request_whose_call_was_not_seen_is_told_as_known_in_parts() {
        let parts = ["test -n x", "echo A", "echo B"];
        for action in ["shell", "edit"] {
            let mut sum = Sum::new();
            sum.of(ROOT, "started");
            let request = json!({"id": "per_1", "action": action, "resources": parts,
                "source": {"id": "missed"}});
            let snapshot = Snapshot {
                active: BTreeSet::from([ROOT.to_string()]),
                sessions: vec![SessionNow {
                    id: ROOT.into(),
                    permissions: Some(vec![request]),
                    ..SessionNow::default()
                }],
                unread: false,
            };
            let steps = sum.conversation.to_hook(&Seen::Resync(snapshot), sum.now);
            let [Step::Ask { payload, .. }] = &steps[..] else {
                panic!("{steps:?}");
            };
            assert_eq!(payload["tool_name"], action);
            assert_eq!(payload["tool_input"], json!({ "resources": parts }));
            assert_eq!(payload["incomplete"], true);
        }
    }

    #[test]
    fn a_seen_calls_command_is_whole_unless_it_had_to_be_cut() {
        let long = "x".repeat(MAX_TEXT + 1);
        for (command, incomplete) in [("test -n x && echo A", false), (long.as_str(), true)] {
            let mut sum = Sum::new();
            sum.of(ROOT, "started");
            let data = json!({"sessionID": ROOT, "id": "c", "input": {"command": command}});
            sum.see("session.tool.called", data);
            let data = json!({"sessionID": ROOT, "id": "per_1", "source": {"id": "c"}});
            let steps = sum.conversation.to_hook(
                &Seen::Event(json!({"type": "permission.asked", "data": data})),
                sum.now,
            );
            let [Step::Ask { payload, .. }] = &steps[..] else {
                panic!("{steps:?}");
            };
            assert_eq!(payload["tool_input"]["command"], cut(command));
            let told = payload.get("incomplete");
            assert_eq!(told, incomplete.then_some(&json!(true)));
        }
    }

    #[test]
    fn a_form_that_is_answered_or_cancelled_is_no_longer_waited_for() {
        for kind in ["form.replied", "form.cancelled"] {
            let mut sum = Sum::new();
            sum.of(ROOT, "started");
            for id in ["frm_1", "frm_2"] {
                let form = json!({"form": {"id": id, "sessionID": ROOT}});
                sum.see("form.created", form);
            }
            let first = sum.see(kind, json!({"id": "frm_1"}));
            assert_eq!(first, none(), "one still asks");
            let last = sum.see(kind, json!({"id": "frm_2"}));
            assert_eq!(last, ["UserPromptSubmit"]);
            assert_eq!(sum.see(kind, json!({"id": "frm_2"})), none());
        }
    }

    #[test]
    fn totals_wait_for_their_model_or_the_end() {
        let mut sum = Sum::new();
        let totals = json!({"sessionID": ROOT, "cost": 0.5, "tokens":
            {"input": 1, "output": 2, "reasoning": 3, "cache": {"read": 4, "write": 5}}});
        sum.of(ROOT, "started");
        assert_eq!(sum.see("session.usage.updated", totals.clone()), none());
        assert_eq!(sum.of(ROOT, "succeeded"), ["Usage"]);
        assert_eq!(sum.see("session.usage.updated", totals), none(), "the same");
    }

    #[test]
    fn what_cannot_be_read_is_counted() {
        let mut sum = Sum::new();
        sum.see("session.execution.started", json!({"sessionID": "a/../b"}));
        sum.see("permission.asked", json!({"sessionID": ROOT}));
        sum.conversation.to_hook(&Seen::Unreadable, sum.now);
        assert_eq!(sum.conversation.dropped(), 3);
        assert_eq!(sum.see("session.renamed", json!({})), none());
        assert_eq!(sum.conversation.dropped(), 3, "an unknown kind is no fault");
    }

    #[test]
    fn a_stream_that_is_away_for_thirty_seconds_is_blind_and_holds_the_end() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        sum.of(ROOT, "succeeded");
        sum.conversation.to_hook(&Seen::Cut, sum.now);
        assert_eq!(sum.after(29_000), none());
        assert_eq!(sum.after(1_000), ["Notification"]);
        assert_eq!(sum.after(60_000), none(), "once");
        // nothing to tell after it: the stream's return is said all the same, to take it back
        let idle = Seen::Resync(Snapshot::default());
        let steps = sum.conversation.to_hook(&idle, sum.now);
        assert_eq!(names(&steps), ["Notification"]);
        assert_eq!(last_tell(&steps).1["notification_type"], "seeing");
        sum.after(0);
        assert_eq!(sum.after(1000), ["Stop"]);
    }

    #[test]
    fn a_short_cut_says_nothing_of_seeing() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        sum.conversation.to_hook(&Seen::Cut, sum.now);
        assert_eq!(sum.after(10_000), none());
        let idle = Seen::Resync(Snapshot::default());
        assert_eq!(names(&sum.conversation.to_hook(&idle, sum.now)), none());
    }

    #[test]
    fn a_state_with_a_list_that_was_not_read_is_blind_until_all_is_read() {
        let mut sum = Sum::new();
        let unread = Seen::Resync(Snapshot {
            unread: true,
            ..Snapshot::default()
        });
        let steps = sum.conversation.to_hook(&unread, sum.now);
        assert_eq!(last_tell(&steps).1["notification_type"], "blind");
        // said once
        assert!(sum.conversation.to_hook(&unread, sum.now).is_empty());
        let again = sum.conversation.present(false);
        assert_eq!(last_tell(&again).1["notification_type"], "blind");
        let read = Seen::Resync(Snapshot::default());
        let steps = sum.conversation.to_hook(&read, sum.now);
        assert_eq!(last_tell(&steps).1["notification_type"], "seeing");
    }

    #[test]
    fn what_is_told_again_ends_with_blind_or_seeing() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let (event, payload) = last_tell(&sum.conversation.present(false));
        assert_eq!(event, "Notification");
        assert_eq!(payload["notification_type"], "seeing");
        sum.conversation.to_hook(&Seen::Cut, sum.now);
        assert_eq!(sum.after(30_000), ["Notification"]);
        let (event, payload) = last_tell(&sum.conversation.present(false));
        assert_eq!(event, "Notification");
        assert_eq!(payload["notification_type"], "blind");
        assert_eq!(payload["until_seeing"], true);
    }

    #[test]
    fn a_message_whose_whole_turn_passed_while_away_is_not_left_working() {
        let mut sum = Sum::new();
        sum.conversation.expect_turn();
        sum.conversation.to_hook(&Seen::Cut, sum.now);
        let idle = Seen::Resync(Snapshot::default());
        assert_eq!(names(&sum.conversation.to_hook(&idle, sum.now)), none());
        sum.after(0);
        assert_eq!(sum.after(1000), ["Stop"]);
    }

    #[test]
    fn a_form_answered_while_away_is_taken_back() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        sum.see(
            "form.created",
            json!({"form": {"id": "frm_1", "sessionID": ROOT}}),
        );
        let snapshot = Snapshot {
            active: BTreeSet::from([ROOT.to_string()]),
            sessions: vec![SessionNow {
                id: ROOT.into(),
                forms: Some(Vec::new()),
                ..SessionNow::default()
            }],
            unread: false,
        };
        let steps = sum.conversation.to_hook(&Seen::Resync(snapshot), sum.now);
        assert_eq!(names(&steps), ["UserPromptSubmit"]);
    }

    #[test]
    fn a_turn_that_ended_while_away_is_told_as_ended() {
        for (info, told) in [
            (None, "Stop"),
            (Some(json!({})), "Stop"),
            (Some(json!({"outcome": "succeeded"})), "Stop"),
            (Some(json!({"outcome": "failed"})), "StopFailure"),
            (Some(json!({"outcome": "interrupted"})), "Interrupt"),
        ] {
            let mut sum = Sum::new();
            sum.of(ROOT, "started");
            sum.see(
                "permission.asked",
                json!({"sessionID": ROOT, "id": "per_1"}),
            );
            let snapshot = Snapshot {
                sessions: vec![SessionNow {
                    id: ROOT.into(),
                    info,
                    permissions: Some(Vec::new()),
                    forms: None,
                }],
                ..Snapshot::default()
            };
            let steps = sum.conversation.to_hook(&Seen::Resync(snapshot), sum.now);
            assert_eq!(names(&steps), ["over per_1"]);
            sum.after(0);
            assert_eq!(sum.after(1000), [told]);
        }
    }

    #[test]
    fn a_tools_end_leaves_an_open_permission_asking() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        sum.child();
        sum.of(CHILD, "started");
        sum.see(
            "permission.asked",
            json!({"sessionID": ROOT, "id": "per_1"}),
        );
        let done = json!({"sessionID": CHILD, "id": "c"});
        let steps = sum.conversation.to_hook(
            &Seen::Event(json!({"type": "session.tool.success", "data": done})),
            sum.now,
        );
        assert_eq!(names(&steps), ["PostToolUse", "Notification"]);
        let Step::Tell { payload, .. } = &steps[1] else {
            panic!("{steps:?}");
        };
        assert_eq!(payload["notification_type"], "permission_prompt");
    }

    #[test]
    fn a_request_closed_by_a_late_end_is_asked_again_when_its_event_comes() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let asked = json!({"sessionID": ROOT, "id": "per_1"});
        assert_eq!(sum.see("permission.asked", asked.clone()), ["ask per_1"]);
        // The end of the turn before arrives late, after the snapshot listed the request.
        assert_eq!(sum.of(ROOT, "succeeded"), ["over per_1"]);
        assert_eq!(sum.of(ROOT, "started"), ["UserPromptSubmit"]);
        assert_eq!(sum.see("permission.asked", asked.clone()), ["ask per_1"]);
        let replied = json!({"sessionID": ROOT, "requestID": "per_1"});
        assert_eq!(sum.see("permission.replied", replied), ["over per_1"]);
        assert_eq!(
            sum.see("permission.asked", asked),
            none(),
            "answered, so not asked twice"
        );

        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let form = json!({"form": {"id": "frm_1", "sessionID": ROOT}});
        assert_eq!(sum.see("form.created", form.clone()), ["Notification"]);
        assert_eq!(sum.of(ROOT, "succeeded"), none());
        assert_eq!(sum.of(ROOT, "started"), ["UserPromptSubmit"]);
        assert_eq!(sum.see("form.created", form.clone()), ["Notification"]);
        sum.see("form.replied", json!({"id": "frm_1"}));
        assert_eq!(
            sum.see("form.created", form),
            none(),
            "answered, so not asked twice"
        );
    }

    /// The requests of a session's `permission.asked` event, each with its payload.
    fn asked_payloads(sum: &mut Sum, data: Value) -> Vec<(String, Value)> {
        let event = Seen::Event(json!({"type": "permission.asked", "data": data}));
        sum.conversation
            .to_hook(&event, sum.now)
            .into_iter()
            .filter_map(|step| match step {
                Step::Ask {
                    request, payload, ..
                } => Some((request, payload)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_permission_says_what_it_is_for() {
        let mut sum = Sum::new();
        sum.of(ROOT, "started");
        let call = json!({"sessionID": ROOT, "id": "c", "input": {"path": "/outside/there.txt"}});
        sum.see("session.tool.called", call);
        let outside = json!({"sessionID": ROOT, "id": "per_1", "action": "external_directory",
            "resources": ["/outside/*"], "source": {"id": "c"}});
        let read = json!({"sessionID": ROOT, "id": "per_2", "action": "read",
            "resources": ["/outside/there.txt"], "source": {"id": "c"}});
        let first = asked_payloads(&mut sum, outside);
        let second = asked_payloads(&mut sum, read);
        let [(first_id, first)] = &first[..] else {
            panic!("{first:?}");
        };
        let [(second_id, second)] = &second[..] else {
            panic!("{second:?}");
        };
        assert_eq!((first_id.as_str(), second_id.as_str()), ("per_1", "per_2"));
        assert_eq!(
            first["permission"],
            json!({"action": "external_directory", "resources": ["/outside/*"]})
        );
        assert_eq!(
            second["permission"],
            json!({"action": "read", "resources": ["/outside/there.txt"]})
        );
        assert_eq!(first["tool_input"], second["tool_input"]);
        assert_eq!(first["tool_name"], second["tool_name"]);
    }

    #[test]
    fn a_request_without_an_action_has_no_permission_field() {
        for action in [None, Some(json!(null)), Some(json!(5))] {
            let mut sum = Sum::new();
            sum.of(ROOT, "started");
            let call = json!({"sessionID": ROOT, "id": "c", "input": {"command": "ls"}});
            sum.see("session.tool.called", call);
            let mut data = json!({"sessionID": ROOT, "id": "per_1", "source": {"id": "c"}});
            if let Some(action) = action {
                data["action"] = action;
            }
            let asks = asked_payloads(&mut sum, data);
            let [(_, payload)] = &asks[..] else {
                panic!("{asks:?}");
            };
            assert_eq!(payload["tool_input"]["command"], "ls");
            assert!(payload.get("permission").is_none(), "{payload}");
        }
    }

    #[test]
    fn the_recorded_permissions_say_what_they_are_for() {
        let recorded = include_str!("../../tests/fixtures/opencode/permission_other.jsonl");
        let mut conversation = Conversation::new("ses_d4b8c5e4effexkxP24CRmJnvAB".into());
        let mut asks = Vec::new();
        for line in recorded.lines() {
            let event: Value = serde_json::from_str(line).unwrap();
            for step in conversation.to_hook(&Seen::Event(event), Instant::now()) {
                if let Step::Ask { payload, .. } = step {
                    asks.push(payload);
                }
            }
        }
        let asks_of = |tool: &str| -> Vec<Value> {
            asks.iter()
                .filter(|payload| payload["tool_name"] == tool)
                .cloned()
                .collect()
        };
        let outside =
            json!({"action": "external_directory", "resources": ["/home/tester/outside/*"]});

        // table A, `read`: first no, second yes
        let reads = asks_of("read");
        assert_eq!(reads.len(), 2, "{reads:?}");
        assert_eq!(reads[0]["permission"], outside);
        assert_eq!(
            reads[1]["permission"],
            json!({"action": "read", "resources": ["/home/tester/outside/there.txt"]})
        );
        assert_eq!(reads[0]["tool_input"], reads[1]["tool_input"]);

        // table A, `write`: the request for `edit` is what `write` asks
        let writes = asks_of("write");
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert_eq!(writes[0]["permission"], outside);
        assert_eq!(
            writes[1]["permission"],
            json!({"action": "edit", "resources": ["/home/tester/outside/new.txt"]})
        );

        // table A, `shell`
        let shells = asks_of("shell");
        assert_eq!(shells.len(), 2, "{shells:?}");
        assert_eq!(shells[0]["permission"], outside);
        assert_eq!(
            shells[1]["permission"],
            json!({"action": "shell", "resources": ["echo trial-outside-ran"]})
        );
    }
}
