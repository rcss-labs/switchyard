//! The words of the page "Telemetry" in Settings (docs/api.md, "Telemetry"). What comes from
//! Core or from the collector is plain text.

use crate::{RpcError, RpcResult};
use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use serde_json::Value;
use switchyard_proto::*;

/// What Core found about one tool. The tool is a word here: a newer Core may know a kind that
/// this page does not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Tool {
    pub agent: String,
    pub sends_itself: bool,
    pub why: String,
    pub leaves: Vec<String>,
}

pub const INTRO: &str =
    "Switchyard sends figures about your agents to a collector of yours. Nothing is sent to us.";

/// The most of a collector's answer that is shown.
const ANSWER_SHOWN: usize = 220;

pub fn supported(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c == CAPABILITY_TELEMETRY)
}

/// The answer of `telemetry.status`, the tools apart: one of a kind that is not known here must
/// not lose the rest.
pub fn read_status(mut answer: Value) -> RpcResult<(TelemetryStatus, Vec<Tool>)> {
    let decode = |e: serde_json::Error| RpcError::Decode(e.to_string());
    let tools = match answer.as_object_mut().and_then(|all| all.remove("tools")) {
        Some(tools) => serde_json::from_value(tools).map_err(decode)?,
        None => vec![],
    };
    Ok((serde_json::from_value(answer).map_err(decode)?, tools))
}

/// The time of `at`, with its day when that is not today.
fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    let format = if at.date_naive() == now.date_naive() {
        "%H:%M:%S"
    } else {
        "%Y-%m-%d %H:%M:%S"
    };
    at.format(format).to_string()
}

/// What the collector answered: an HTTP status and the start of its body, or why there is none.
pub fn said(answer: &str) -> String {
    let cut: String = match answer.char_indices().nth(ANSWER_SHOWN) {
        Some((end, _)) => format!("{}\u{2026}", &answer[..end]),
        None => answer.into(),
    };
    let status = answer.get(..3);
    if status.is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit())) {
        format!("the collector said {cut}")
    } else {
        cut
    }
}

pub fn status_line(status: &TelemetryStatus, now: DateTime<Utc>) -> String {
    if status.state == STATE_OFF {
        return "Off. Nothing is sent.".into();
    }
    let mut parts: Vec<String> = vec![];
    match status.state.as_str() {
        STATE_OK => {}
        STATE_WAITING => parts.push("Waiting to send again".into()),
        STATE_PROBLEM => parts.push("Problem".into()),
        word => parts.push(word.into()),
    }
    if let Some(next) = status.next_try_at {
        parts.push(format!("next try {}", when(next, now)));
    }
    if let Some(at) = status.last_sent_at {
        let lead = if parts.is_empty() { "Last" } else { "last" };
        parts.push(format!("{lead} sent {}", when(at, now)));
        let many = if status.figures == 1 { "" } else { "s" };
        parts.push(format!("{} figure{many}", status.figures));
    }
    if let Some(answer) = &status.last_answer {
        parts.push(said(answer));
    }
    if status.without_names {
        parts.push("without the names of agents: it was too large".into());
    }
    if parts.is_empty() {
        return "On. Nothing was sent yet.".into();
    }
    parts.join(" \u{b7} ")
}

pub fn tool_name(word: &str) -> String {
    match word {
        "claude" => "Claude Code".into(),
        "codex" => "Codex".into(),
        other => other.into(),
    }
}

/// What Core found about a tool, and what is left out for its agents.
pub fn tool_lines(tool: &Tool) -> (String, String) {
    let found = match (tool.sends_itself, tool.why.as_str()) {
        (true, "") => "Sends its own".into(),
        (true, why) => format!("Sends its own ({why})"),
        (false, "") => "Does not send its own".into(),
        (false, why) => format!("Does not send its own ({why})"),
    };
    let mut names: Vec<&str> = tool
        .leaves
        .iter()
        .map(|left| match left.as_str() {
            LEAVES_TOOL_CALLS if tool.agent == "claude" => "tool calls, subagents",
            LEAVES_TOOL_CALLS => "tool calls",
            word => word,
        })
        .flat_map(|names| names.split(", "))
        .collect();
    let left = match names.pop() {
        None if tool.sends_itself => "Nothing left out".into(),
        None => String::new(),
        Some(last) => {
            let list = if names.is_empty() {
                last.to_string()
            } else {
                format!("{} and {last}", names.join(", "))
            };
            let mut letters = list.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            format!("{}{} left out", first.unwrap_or_default(), letters.as_str())
        }
    };
    (found, left)
}

pub fn changed(draft: &TelemetrySettings, stored: &TelemetrySettings) -> bool {
    draft != stored
}

/// The draft on top of what is stored now: what the owner changed from `base`, field by field, and
/// the rest as it is now.
pub fn merged(
    draft: &TelemetrySettings,
    base: &TelemetrySettings,
    now: &TelemetrySettings,
) -> TelemetrySettings {
    fn field<T: Clone + PartialEq>(draft: &T, base: &T, now: &T) -> T {
        if draft == base { now } else { draft }.clone()
    }
    TelemetrySettings {
        on: field(&draft.on, &base.on, &now.on),
        endpoint: field(&draft.endpoint, &base.endpoint, &now.endpoint),
        names: TelemetryNames {
            agents: field(&draft.names.agents, &base.names.agents, &now.names.agents),
            repositories: field(
                &draft.names.repositories,
                &base.names.repositories,
                &now.names.repositories,
            ),
            hosts: field(&draft.names.hosts, &base.names.hosts, &now.names.hosts),
            custom_tools: field(
                &draft.names.custom_tools,
                &base.names.custom_tools,
                &now.names.custom_tools,
            ),
        },
        own: TelemetryOwn {
            claude: field(&draft.own.claude, &base.own.claude, &now.own.claude),
            codex: field(&draft.own.codex, &base.own.codex, &now.own.codex),
        },
    }
}

pub const UNSAVED: &str = "Test and the preview use what is saved.";

/// The longest line of a preview on screen: a text view lays out a whole line at once, and Core
/// sends one of up to a megabyte.
const LINE_SHOWN: usize = 2000;

/// The body as it is put on screen. A line that is too long is broken after its commas, or
/// anywhere when it has none; nothing else is changed. "Copy" takes the body itself.
pub fn shown(body: &str) -> String {
    if body.lines().all(|line| line.len() <= LINE_SHOWN) {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len() + body.len() / 32);
    let mut line = 0;
    for part in body.split_inclusive([',', '\n']) {
        if part.len() > 1 && line > 0 && (line + part.len() > 120) {
            out.push('\n');
            line = 0;
        }
        for c in part.chars() {
            if line + c.len_utf8() > LINE_SHOWN {
                out.push('\n');
                line = 0;
            }
            out.push(c);
            line = if c == '\n' { 0 } else { line + c.len_utf8() };
        }
    }
    out
}

const OWN_WORDS: [(&str, &str); 3] = [
    (OWN_AUTO, "By itself"),
    (OWN_SEND, "Send anyway"),
    (OWN_LEAVE, "Leave out"),
];

/// The words the overrule offers, with their labels: the three known ones, then the stored word
/// if this version does not know it, then the chosen word if it is unknown and different. A word
/// of a newer version is one more choice, as it came.
fn own_options(word: &str, stored: &str) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> = OWN_WORDS
        .iter()
        .map(|(word, label)| (word.to_string(), label.to_string()))
        .collect();
    for unknown in [stored, word] {
        let known = OWN_WORDS.iter().any(|(known, _)| *known == unknown);
        if !known && !options.iter().any(|(listed, _)| listed == unknown) {
            options.push((unknown.into(), unknown.into()));
        }
    }
    options
}

/// The labels of the overrule and the index of `word`. `stored` is the word that is saved: it stays
/// listed while this version does not know it, also when the owner chose another.
pub fn own_choices(word: &str, stored: &str) -> (Vec<String>, u32) {
    let options = own_options(word, stored);
    let at = options
        .iter()
        .position(|(listed, _)| listed == word)
        .unwrap_or(0);
    (
        options.into_iter().map(|(_, label)| label).collect(),
        at as u32,
    )
}

/// The word of the choice at `index`, of the choices made by `own_choices(word, stored)`.
pub fn own_word(index: u32, word: &str, stored: &str) -> String {
    own_options(word, stored)
        .get(index as usize)
        .map_or_else(|| word.to_string(), |(word, _)| word.clone())
}

/// The draft as Core keeps it: `raw` with `typed` laid over it, key by key, so that what a newer
/// Core put in the settings survives a save.
pub fn laid_over(raw: Value, typed: &Value) -> Value {
    match (raw, typed) {
        (Value::Object(mut raw), Value::Object(typed)) => {
            for (key, value) in typed {
                let under = raw.remove(key).unwrap_or(Value::Null);
                raw.insert(key.clone(), laid_over(under, value));
            }
            Value::Object(raw)
        }
        (_, typed) => typed.clone(),
    }
}

pub fn tested_line(tested: &TelemetryTested, unsaved: bool) -> String {
    if !tested.ok {
        return format!("The test failed: {}", said(&tested.answer));
    }
    let of = if unsaved { " of what is saved" } else { "" };
    format!("Test{of}: {}", said(&tested.answer))
}

/// Whether Core refused what was entered, which is said beside the address.
pub fn refusal(error: &RpcError) -> Option<String> {
    match error {
        RpcError::Rpc { code, message } if *code == error_code::INVALID_PARAMS => {
            Some(message.clone())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
        Local
            .with_ymd_and_hms(2026, 12, 26, h, m, s)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn sent(state: &str) -> TelemetryStatus {
        TelemetryStatus {
            state: state.into(),
            last_sent_at: Some(at(14, 5, 10)),
            last_answer: Some("200".into()),
            figures: 212,
            ..Default::default()
        }
    }

    #[test]
    fn the_page_is_offered_only_with_the_capability() {
        assert!(!supported(&["servers".into()]));
        assert!(supported(&[CAPABILITY_TELEMETRY.into()]));
    }

    #[test]
    fn a_save_sends_telemetry_and_nothing_else() {
        let base = Settings::default();
        assert!(!changed(&base.telemetry, &base.telemetry));
        let mut draft = base.clone();
        draft.telemetry.on = true;
        assert!(changed(&draft.telemetry, &base.telemetry));
        let sent = crate::connectors::settings_to_save(&draft, &base, &base);
        assert_eq!(sent.keys().collect::<Vec<_>>(), ["telemetry"]);
    }

    #[test]
    fn what_changed_elsewhere_stays_under_a_draft() {
        let mut base = TelemetrySettings {
            on: true,
            ..Default::default()
        };
        let mut draft = base.clone();
        draft.names.agents = true;
        draft.own.codex = "leave".into();
        let mut now = base.clone();
        now.on = false;
        now.endpoint = "https://otel.example.com".into();
        now.names.hosts = true;
        now.own.claude = "send".into();
        let saved = merged(&draft, &base, &now);
        assert!(!saved.on, "switched off elsewhere stays off");
        assert_eq!(saved.endpoint, "https://otel.example.com");
        assert!(saved.names.agents && saved.names.hosts);
        assert_eq!(
            (saved.own.claude.as_str(), saved.own.codex.as_str()),
            ("send", "leave")
        );
        // What the owner changed wins.
        base.on = false;
        draft = base.clone();
        draft.on = true;
        assert!(merged(&draft, &base, &now).on);
    }

    #[test]
    fn a_long_line_of_a_preview_is_broken_and_nothing_else_is_changed() {
        let short = "{\"a\":[1,2]}";
        assert_eq!(shown(short), short);
        let point = "{\"asInt\":\"1\",\"name\":\"a, \u{5e9}\"}";
        let body = format!("[{}]", vec![point; 500].join(","));
        let on_screen = shown(&body);
        assert!(on_screen.lines().all(|l| l.len() <= 2000));
        assert_eq!(on_screen.replace('\n', ""), body);
        // Also without a comma to break at.
        let solid = "\u{5e9}".repeat(10_000);
        let on_screen = shown(&solid);
        assert!(on_screen.lines().all(|l| l.len() <= 2000));
        assert_eq!(on_screen.replace('\n', ""), solid);
    }

    #[test]
    fn a_failed_test_is_said_to_have_failed() {
        let failed = TelemetryTested {
            ok: false,
            answer: "404 gone".into(),
        };
        assert_eq!(
            tested_line(&failed, true),
            "The test failed: the collector said 404 gone"
        );
    }

    #[test]
    fn a_refused_address_is_said_beside_the_field() {
        let refused = RpcError::Rpc {
            code: error_code::INVALID_PARAMS,
            message: "Use https, or http to this computer.".into(),
        };
        assert_eq!(
            refusal(&refused).as_deref(),
            Some("Use https, or http to this computer.")
        );
        assert_eq!(refusal(&RpcError::TimedOut), None);
    }

    #[test]
    fn unknown_settings_of_a_newer_core_are_laid_under_the_draft() {
        let raw = json!({
            "header": "x",
            "on": true,
            "names": {"branches": true, "agents": false},
        });
        let typed = json!({
            "on": false,
            "endpoint": "http://localhost:4318",
            "names": {"agents": true},
        });
        assert_eq!(
            laid_over(raw, &typed),
            json!({
                "header": "x",
                "on": false,
                "endpoint": "http://localhost:4318",
                "names": {"branches": true, "agents": true},
            })
        );
    }

    #[test]
    fn the_status_line_says_each_state() {
        let now = at(14, 5, 20);
        let off = TelemetryStatus {
            state: "off".into(),
            ..Default::default()
        };
        assert_eq!(status_line(&off, now), "Off. Nothing is sent.");
        assert_eq!(
            status_line(&sent("ok"), now),
            "Last sent 14:05:10 \u{b7} 212 figures \u{b7} the collector said 200"
        );
        let fresh = TelemetryStatus {
            state: "ok".into(),
            ..Default::default()
        };
        assert_eq!(status_line(&fresh, now), "On. Nothing was sent yet.");
        let mut waiting = sent("waiting");
        waiting.next_try_at = Some(at(14, 6, 10));
        assert_eq!(
            status_line(&waiting, now),
            "Waiting to send again \u{b7} next try 14:06:10 \u{b7} last sent 14:05:10 \
             \u{b7} 212 figures \u{b7} the collector said 200"
        );
        let mut problem = TelemetryStatus {
            state: "problem".into(),
            last_answer: Some("404 page not found".into()),
            ..Default::default()
        };
        assert_eq!(
            status_line(&problem, now),
            "Problem \u{b7} the collector said 404 page not found"
        );
        // A newer word is shown as it came.
        problem.state = "paused".into();
        problem.last_answer = None;
        assert_eq!(status_line(&problem, now), "paused");
        // Another day is named, and a request that lost the names says so.
        let mut old = sent("ok");
        old.without_names = true;
        old.figures = 1;
        assert_eq!(
            status_line(&old, at(14, 5, 20) + chrono::Duration::days(1)),
            "Last sent 2026-12-26 14:05:10 \u{b7} 1 figure \u{b7} the collector said 200 \u{b7} \
             without the names of agents: it was too large"
        );
    }

    #[test]
    fn a_tool_that_sends_its_own_says_what_is_left_out() {
        let tool = |agent: &str, sends_itself, why: &str, leaves: &[&str]| Tool {
            agent: agent.into(),
            sends_itself,
            why: why.into(),
            leaves: leaves.iter().map(|l| l.to_string()).collect(),
        };
        let claude = tool(
            "claude",
            true,
            "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY",
            &["tokens", "cost"],
        );
        assert_eq!(
            tool_lines(&claude),
            (
                "Sends its own (settings.json: CLAUDE_CODE_ENABLE_TELEMETRY)".into(),
                "Tokens and cost left out".into()
            )
        );
        let all = tool("claude", true, "", &["tokens", "cost", "tool_calls"]);
        assert_eq!(
            tool_lines(&all).1,
            "Tokens, cost, tool calls and subagents left out"
        );
        let codex = tool("codex", true, "config.toml: otel", &["tool_calls", "new"]);
        assert_eq!(tool_lines(&codex).1, "Tool calls and new left out");
        assert_eq!(
            tool_lines(&tool("codex", false, "", &[])),
            ("Does not send its own".into(), String::new())
        );
        assert_eq!(
            tool_lines(&tool("codex", true, "", &[])).1,
            "Nothing left out"
        );
        assert_eq!(tool_name("claude"), "Claude Code");
        assert_eq!(tool_name("opencode"), "opencode");
        // A tool of a kind this page does not know does not lose the whole answer.
        let (status, tools) = read_status(json!({
            "state": "ok", "figures": 3,
            "tools": [{"agent": "opencode", "sends_itself": false, "why": "", "leaves": []}],
        }))
        .unwrap();
        assert_eq!((status.figures, tools[0].agent.as_str()), (3, "opencode"));
        // An unknown overrule that is stored stays listed, also after the owner chose another.
        let (choices, at) = own_choices("ask", "ask");
        assert_eq!(choices, ["By itself", "Send anyway", "Leave out", "ask"]);
        assert_eq!(at, 3);
        assert_eq!(own_word(at, "ask", "ask"), "ask");
        let (choices, at) = own_choices("send", "ask");
        assert_eq!(choices, ["By itself", "Send anyway", "Leave out", "ask"]);
        assert_eq!(at, 1);
        assert_eq!(own_word(at, "send", "ask"), "send");
        assert_eq!(own_choices("leave", "leave").1, 2);
        // A word of a newer version that the owner chose is listed too.
        let (choices, at) = own_choices("new", "ask");
        assert_eq!(choices.len(), 5);
        assert_eq!(own_word(at, "new", "ask"), "new");
    }

    #[test]
    fn test_shows_the_answer() {
        let tested = |ok, answer: &str| TelemetryTested {
            ok,
            answer: answer.into(),
        };
        assert_eq!(
            tested_line(&tested(true, "200 {}"), false),
            "Test: the collector said 200 {}"
        );
        assert_eq!(
            tested_line(&tested(false, "Connection refused"), false),
            "The test failed: Connection refused"
        );
        assert_eq!(
            tested_line(&tested(true, "200"), true),
            "Test of what is saved: the collector said 200"
        );
        // A long answer of a collector is cut.
        assert!(said(&"9".repeat(10_000)).chars().count() < 260);
    }
}
