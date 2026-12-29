//! The limits of the plans (docs/api.md, "Limits"): what the card says, and when the line after a
//! reset may be typed. A figure that no tool told is not known: nothing here estimates one. No GTK.

use crate::agent_kinds::Kind;
use crate::state::AppState;
use chrono::{DateTime, Local, Utc};
use switchyard_proto::*;

pub const CONTINUE_SWITCH: &str = "Continue by itself when the limit resets";
pub const SUGGEST_SWITCH: &str = "Suggest the tool with more left for new agents";

pub fn supported(state: &AppState) -> bool {
    state.capabilities.iter().any(|c| c == CAPABILITY_LIMITS)
}

/// "14:00" today, "Sunday 14:00" within the week, else the date.
pub fn clock(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    let days = (at.date_naive() - now.date_naive()).num_days();
    let format = match days {
        0 => "%H:%M",
        -6..=6 => "%A %H:%M",
        _ => "%-d %b %H:%M",
    };
    at.format(format).to_string()
}

pub fn tool_name(tool: &ToolLimits) -> String {
    on_host(
        crate::viewmodel::agent_kind_label(tool.agent),
        tool,
        " on ",
        "",
    )
}

/// "5 hours", "week", or what the minutes say.
pub fn length(window: &LimitWindow) -> String {
    match (window.id, window.minutes) {
        (LimitWindowId::FiveHours, _) => "5 hours".into(),
        (LimitWindowId::Week, _) => "week".into(),
        // A stop that names no window.
        (_, 0) => "other window".into(),
        (_, m) if m % 1440 == 0 => plural(m / 1440, "day"),
        (_, m) if m % 60 == 0 => plural(m / 60, "hour"),
        (_, m) => plural(m, "minute"),
    }
}

/// The figure to show; None when none is known, or its time has passed.
pub fn used(window: &LimitWindow, now: DateTime<Utc>) -> Option<f64> {
    window
        .used_percent
        .filter(|_| window.resets_at.is_none_or(|at| at > now))
}

/// The line under a window's bar, with its age when the figure is older than 5 minutes.
pub fn line(window: &LimitWindow, now: DateTime<Utc>) -> String {
    let resets = window.resets_at.map(|at| clock(at, now));
    let new_at = || {
        resets
            .as_ref()
            .map_or("not told".to_string(), |at| format!("new at {at}"))
    };
    let mut text = if window.resets_at.is_some_and(|at| at <= now) {
        format!("new since {}", resets.as_deref().unwrap_or_default())
    } else if window.reached {
        match &resets {
            Some(at) => format!("limit reached, new at {at}"),
            None => "limit reached".into(),
        }
    } else if window.used_percent.is_none() {
        new_at()
    } else {
        // A time that has passed is not said.
        match (window.outlook, window.full_at.filter(|at| *at > now)) {
            (LimitOutlook::FullBeforeReset, Some(full)) => match &resets {
                Some(at) => format!("at this speed full at {}, new at {at}", clock(full, now)),
                None => format!("at this speed full at {}", clock(full, now)),
            },
            (LimitOutlook::Enough, _) => match &resets {
                Some(at) => format!("enough until {at}"),
                None => "enough".into(),
            },
            _ => new_at(),
        }
    };
    if now - window.as_of > chrono::Duration::minutes(5) {
        text.push_str(&format!(" · as of {}", clock(window.as_of, now)));
    }
    text
}

/// Whether the bar is shown as one that runs out.
pub fn tone(window: &LimitWindow, now: DateTime<Utc>) -> &'static str {
    let over = window.resets_at.is_some_and(|at| at <= now);
    let full_soon = window.outlook == LimitOutlook::FullBeforeReset
        && window.full_at.is_some_and(|at| at > now);
    let high = used(window, now).is_some_and(|used| used >= 90.0);
    if !over && (window.reached || full_soon || high) {
        "attention"
    } else {
        ""
    }
}

pub fn stop_line(stop: &LimitStop, now: DateTime<Utc>) -> String {
    let mut text = match stop.resets_at {
        None => "Limit reached; no reset time is known".to_string(),
        Some(at) if at > now => format!("Limit reached, new at {}", clock(at, now)),
        Some(at) => format!("Limit reached; it reset at {}", clock(at, now)),
    };
    // Core types no more after three times.
    if stop.continued >= 3 {
        text.push_str(&format!(
            ". Continued {} times; nothing more is typed",
            stop.continued
        ));
    }
    text
}

/// Under "Continue by itself": who waits.
pub fn waiting_line(limits: &Limits, now: DateTime<Utc>, on: bool) -> String {
    let times: Vec<DateTime<Utc>> = limits
        .waiting
        .iter()
        .filter_map(|w| w.continues_at)
        .collect();
    let unknown = limits.waiting.len() - times.len();
    let mut parts = vec![];
    if let Some(first) = times.iter().min() {
        let due = *first <= now;
        let at = clock(*first, now);
        parts.push(match (times.len(), on) {
            (1, true) => format!("1 agent goes on at {at}"),
            (1, false) => format!("1 agent would go on at {at}"),
            (n, true) => format!("{n} agents go on from {at}"),
            (n, false) => format!("{n} agents would go on from {at}"),
        });
        // A time that has passed is not said.
        if due {
            let text = parts.pop().unwrap_or_default();
            let text = text.replace(&format!("on at {at}"), "on now");
            parts.push(text.replace(&format!("on from {at}"), "on now"));
        }
    }
    if unknown > 0 {
        let agents = plural(unknown as u32, "agent");
        parts.push(match (times.is_empty(), on) {
            (false, false) => format!(
                "{unknown} {} no known reset time",
                if unknown == 1 { "has" } else { "have" }
            ),
            (true, false) => format!("{agents} stopped with no known reset time"),
            (_, true) => format!("{agents} stopped with no known reset time: nothing is typed"),
        });
    }
    if parts.is_empty() {
        return "No agent waits for a limit.".into();
    }
    parts.join(". ")
}

/// The foot of the sidebar: the fullest window of each tool that told something.
pub fn summary(limits: &Limits, now: DateTime<Utc>) -> String {
    let told = |tool: &ToolLimits| {
        let full = tool
            .windows
            .iter()
            .any(|w| w.reached && w.resets_at.is_none_or(|at| at > now));
        if full {
            return Some("full".to_string());
        }
        tool.windows
            .iter()
            .filter_map(|w| used(w, now))
            .reduce(f64::max)
            .map(|most| format!("{:.0}%", most.floor()))
    };
    let name = |tool: &ToolLimits| {
        let short = match tool.agent {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Opencode => switchyard_proto::kinds::of(tool.agent).name,
        };
        on_host(short, tool, " (", ")")
    };
    let known: Vec<String> = limits
        .tools
        .iter()
        .filter_map(|tool| told(tool).map(|figure| format!("{} {figure}", name(tool))))
        .collect();
    if !known.is_empty() {
        return known.join(" · ");
    }
    let unknown: Vec<String> = limits
        .tools
        .iter()
        .map(|t| format!("{} ?", name(t)))
        .collect();
    unknown.join(" · ")
}

/// The tool the New agent form starts with, when the owner asked for the suggestion.
pub fn suggested(state: &AppState) -> Option<AgentKind> {
    let asked = state.settings.as_ref()?.suggest_agent_by_limits;
    state
        .limits
        .as_ref()?
        .suggested_agent
        .filter(|_| asked && supported(state))
}

fn plural(n: u32, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// The tool's name, with the computer when it is not this one.
fn on_host(name: &str, tool: &ToolLimits, before: &str, after: &str) -> String {
    match tool.host.as_deref().filter(|h| *h != LOCAL_HOST) {
        Some(host) => format!("{name}{before}{}{after}", crate::pulls::cut(host, 60)),
        None => name.to_string(),
    }
}

/// What the terminal answers by itself, and what the mouse does.
fn is_report(sequence: &str) -> bool {
    sequence.starts_with(['?', '>', '<'])
        || matches!(sequence, "I" | "O")
        || sequence.ends_with(['R', 'c', 'n', 'y', 't', 'M', 'm'])
}

// ----- typing after a reset -----

/// What a `terminal_type` asks of this app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeReason {
    /// The limit has reset: the line goes after the mark of the limit.
    LimitReset,
    /// The agent finishes its turn, then its engine is switched: there is no limit to mark.
    WindDown,
    /// Only an answer, whether the line is empty: nothing is typed.
    CheckEmpty,
}

impl TypeReason {
    /// The reason of a request, or None for one this app does not know.
    pub fn parse(word: &str) -> Option<TypeReason> {
        match word {
            TYPE_LIMIT_RESET => Some(TypeReason::LimitReset),
            TYPE_WIND_DOWN => Some(TypeReason::WindDown),
            TYPE_CHECK_EMPTY => Some(TypeReason::CheckEmpty),
            _ => None,
        }
    }

    /// Only the reset is typed after a limit, so only it needs the limit's mark.
    pub fn needs_limit_mark(self) -> bool {
        self == TypeReason::LimitReset
    }
}

/// Core's `terminal_type` for this app.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeRequest {
    pub type_id: String,
    pub session_id: String,
    pub steps: Vec<Step>,
    /// When the agent last took a message; None: not known.
    pub submitted_at: Option<DateTime<Utc>>,
    pub reason: TypeReason,
}

/// A wind-down is typed only while the switch waits for the agent to finish; a phase that is not
/// known leaves no switch here.
pub fn wind_down_starts(phase: Option<SwitchPhase>) -> Result<(), NotTyped> {
    match phase {
        Some(SwitchPhase::Finishing) => Ok(()),
        _ => Err(NotTyped::Failed),
    }
}

/// The check of a wind-down before each step. It stops when the engine is no longer the one it
/// started with, or when the switch is past waiting for the agent to finish.
pub fn wind_down_holds(
    started: Kind,
    now: Option<Kind>,
    phase: Option<SwitchPhase>,
) -> Result<(), NotTyped> {
    let moving = matches!(
        phase,
        Some(SwitchPhase::Stopping | SwitchPhase::Reading | SwitchPhase::Starting)
    );
    if now != Some(started) || moving {
        return Err(NotTyped::Failed);
    }
    Ok(())
}

/// `terminals.typed`, `reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotTyped {
    OwnerInput,
    NoMark,
    NoTerminal,
    Failed,
}

impl NotTyped {
    pub fn word(self) -> &'static str {
        match self {
            NotTyped::OwnerInput => "owner_input",
            NotTyped::NoMark => "no_mark",
            NotTyped::NoTerminal => "no_terminal",
            NotTyped::Failed => "failed",
        }
    }
}

/// What a terminal sends to its program because of the owner: whether it ends with a Return. None
/// for what the terminal answers by itself and for mouse reports.
pub fn owner_commit(data: &str) -> Option<bool> {
    let mut rest = data.chars().peekable();
    let mut pasting = false;
    // Of the last input: whether it was a Return.
    let mut last = None;
    let mut before = None;
    while let Some(c) = rest.next() {
        match c {
            '\x1b' => match rest.next() {
                Some('[') => {
                    let mut sequence = String::new();
                    for c in rest.by_ref() {
                        sequence.push(c);
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                    match sequence.as_str() {
                        "200~" => pasting = true,
                        "201~" => pasting = false,
                        "M" => rest.by_ref().take(3).for_each(drop),
                        keys if is_report(keys) => continue,
                        _ => {}
                    }
                    last = Some(false);
                }
                // A string that the terminal reports.
                Some(']' | 'P' | '_' | '^') => {
                    while let Some(c) = rest.next() {
                        if c == '\x07' || (c == '\x1b' && rest.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                // A key with Alt, a key of the keypad, or Escape itself.
                Some('O') => {
                    rest.next();
                    last = Some(false);
                }
                _ => last = Some(false),
            },
            // A backslash before it makes a new line of the same message.
            '\r' => last = Some(!pasting && before != Some('\\')),
            _ => last = Some(false),
        }
        before = Some(c);
    }
    last
}

/// What is known of the prompt line of one terminal, from the start of its program.
#[derive(Debug, Clone)]
pub struct PromptInput {
    started: DateTime<Utc>,
    /// The last input of the owner: when, and whether it was a Return.
    last: Option<(DateTime<Utc>, bool)>,
    /// Text that the app pasted and has not sent with a Return.
    pasted: bool,
    count: u64,
    /// The last input ended with a backslash: a Return after it makes a new line.
    backslash: bool,
}

impl PromptInput {
    pub fn new(started: DateTime<Utc>) -> PromptInput {
        PromptInput {
            started,
            last: None,
            pasted: false,
            count: 0,
            backslash: false,
        }
    }

    /// A key of the owner that is not Return; Return is known by what it sends.
    pub fn key(&mut self, at: DateTime<Utc>) {
        self.last = Some((at, false));
        self.count += 1;
    }

    /// Bytes that go to the program and that the app did not type. `dialog`: a question or a
    /// dialog of the agent is open, so a Return answers that and sends no line.
    pub fn commit(&mut self, at: DateTime<Utc>, data: &str, dialog: bool) {
        let Some(returned) = owner_commit(data) else {
            return;
        };
        let returned = returned && !dialog && !(self.backslash && data == "\r");
        self.backslash = data.ends_with('\\');
        self.last = Some((at, returned));
        self.count += 1;
        // Sent with the owner's own words.
        self.pasted &= !returned;
    }

    pub fn app_pasted(&mut self) {
        self.pasted = true;
        self.count += 1;
    }

    pub fn app_returned(&mut self) {
        self.pasted = false;
    }

    /// Changes with every input of the owner and every paste of the app.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Whether the line after a reset may be typed. `ours`: its own paste is in the prompt line.
    pub fn may_type(
        &self,
        submitted_at: Option<DateTime<Utc>>,
        dialog: bool,
        ours: bool,
    ) -> Result<(), NotTyped> {
        let over_words = match self.last {
            Some((at, returned)) => !returned || submitted_at.is_some_and(|sent| at >= sent),
            None => false,
        };
        if over_words || (self.pasted && !ours) {
            return Err(NotTyped::OwnerInput);
        }
        // Without the time of the last message, whether the program shows its prompt cannot be told.
        if dialog || submitted_at.is_none_or(|sent| self.started >= sent) {
            return Err(NotTyped::Failed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn noon() -> DateTime<Utc> {
        Local
            .with_ymd_and_hms(2026, 12, 23, 12, 0, 0)
            .unwrap()
            .to_utc()
    }

    fn window(used: Option<f64>) -> LimitWindow {
        LimitWindow {
            id: LimitWindowId::FiveHours,
            minutes: 300,
            used_percent: used,
            resets_at: Some(noon() + Duration::hours(2)),
            as_of: noon(),
            full_at: None,
            outlook: LimitOutlook::Unknown,
            reached: false,
        }
    }

    #[test]
    fn a_window_says_only_what_was_told() {
        let now = noon();
        let mut w = window(Some(78.0));
        w.outlook = LimitOutlook::FullBeforeReset;
        w.full_at = Some(now + Duration::minutes(40));
        assert_eq!(line(&w, now), "at this speed full at 12:40, new at 14:00");
        assert_eq!(tone(&w, now), "attention");
        // A time that has passed is not said.
        w.full_at = Some(now - Duration::minutes(1));
        assert_eq!(line(&w, now), "new at 14:00");
        w.outlook = LimitOutlook::Enough;
        w.as_of = now - Duration::minutes(6);
        assert_eq!(line(&w, now), "enough until 14:00 · as of 11:54");
        w.reached = true;
        w.as_of = now;
        assert_eq!(line(&w, now), "limit reached, new at 14:00");
        assert_eq!(used(&w, now), Some(78.0));
        let later = now + Duration::hours(3);
        assert_eq!(used(&w, later), None, "the figure of a window that is over");
        assert!(line(&w, later).starts_with("new since 14:00"));
        let mut unknown = window(None);
        unknown.resets_at = None;
        assert_eq!(line(&unknown, now), "not told");
        unknown.id = LimitWindowId::Other;
        unknown.minutes = 2880;
        assert_eq!(
            (length(&unknown), length(&w)),
            ("2 days".into(), "5 hours".into())
        );
        unknown.minutes = 0;
        assert_eq!(length(&unknown), "other window");
        assert_eq!(clock(now + Duration::days(4), now), "Sunday 12:00");
        assert_eq!(clock(now + Duration::days(20), now), "12 Jan 12:00");
    }

    #[test]
    fn the_foot_and_the_waiting_line_say_who_and_when() {
        let now = noon();
        let tool = |agent, windows| ToolLimits {
            agent,
            host: None,
            plan: None,
            source: LimitSource::Log,
            problem: None,
            credits: None,
            continues_itself: false,
            windows,
        };
        let mut limits = Limits {
            tools: vec![
                tool(
                    AgentKind::Claude,
                    vec![window(Some(46.0)), window(Some(78.4))],
                ),
                tool(AgentKind::Codex, vec![window(Some(21.0))]),
            ],
            ..Limits::default()
        };
        assert_eq!(summary(&limits, now), "Claude 78% · Codex 21%");
        limits.tools[0].windows[0].reached = true;
        limits.tools[1].windows = vec![window(None)];
        assert_eq!(summary(&limits, now), "Claude full");
        limits.tools[0].windows.clear();
        limits.tools[1].host = Some("studio".into());
        assert_eq!(summary(&limits, now), "Claude ? · Codex (studio) ?");
        assert_eq!(
            waiting_line(&limits, now, true),
            "No agent waits for a limit."
        );
        let wait = |id: &str, at| LimitWait {
            session_id: id.into(),
            continues_at: at,
        };
        limits.waiting = vec![wait("a", Some(now + Duration::hours(1))), wait("b", None)];
        assert_eq!(
            waiting_line(&limits, now, false),
            "1 agent would go on at 13:00. 1 has no known reset time"
        );
        limits.waiting = vec![wait("b", None)];
        assert_eq!(
            waiting_line(&limits, now, true),
            "1 agent stopped with no known reset time: nothing is typed"
        );
        let mut stop = LimitStop {
            agent: AgentKind::Claude,
            window: None,
            resets_at: Some(now + Duration::hours(1)),
            continued: 0,
        };
        assert_eq!(stop_line(&stop, now), "Limit reached, new at 13:00");
        stop.resets_at = Some(now - Duration::hours(1));
        stop.continued = 3;
        assert_eq!(
            stop_line(&stop, now),
            "Limit reached; it reset at 11:00. Continued 3 times; nothing more is typed"
        );
    }

    #[test]
    fn what_the_terminal_says_by_itself_is_not_the_owner() {
        for reply in [
            "\x1b[I",
            "\x1b[O",
            "\x1b[12;4R",
            "\x1b[?62;22c",
            "\x1b[>65;1;9c",
            "\x1b]11;rgb:0/0/0\x07",
            "\x1bP>|VTE\x1b\\",
            "\x1b[<0;3;4M",
        ] {
            assert_eq!(owner_commit(reply), None, "{reply:?}");
        }
        assert_eq!(owner_commit("\r"), Some(true));
        assert_eq!(owner_commit("fix it\r"), Some(true));
        for text in [
            "a",
            "\x1b[A",
            "\x1bOB",
            "\x1b\r",
            "\n",
            "\x03",
            "\x1b",
            "\r more",
            "\x1b[200~x\r\x1b[201~",
        ] {
            assert_eq!(owner_commit(text), Some(false), "{text:?}");
        }
    }

    #[test]
    fn the_line_is_typed_only_into_a_prompt_line_that_holds_nothing() {
        let start = noon();
        let at = |seconds| start + Duration::seconds(seconds);
        let submitted = Some(at(100));
        let fresh = PromptInput::new(start);
        assert_eq!(fresh.may_type(submitted, false, false), Ok(()));
        // Without it, when the agent last took a message cannot be told.
        assert_eq!(fresh.may_type(None, false, false), Err(NotTyped::Failed));
        assert_eq!(
            fresh.may_type(submitted, true, false),
            Err(NotTyped::Failed),
            "a dialog"
        );
        // The program started after the last message: what it shows is not known.
        let late = PromptInput::new(at(200));
        assert_eq!(
            late.may_type(submitted, false, false),
            Err(NotTyped::Failed)
        );
        let mut line = PromptInput::new(start);
        line.commit(at(10), "do it\r", false);
        assert_eq!(line.may_type(submitted, false, false), Ok(()));
        assert_eq!(line.may_type(None, false, false), Err(NotTyped::Failed));
        // Half a sentence typed after a queued message is older than `submitted_at` and still there.
        line.commit(at(20), "and al", false);
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput)
        );
        line.commit(at(150), "\r", false);
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput),
            "after it"
        );
        // A key that sends nothing counts too.
        let mut line = PromptInput::new(start);
        line.key(at(10));
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput)
        );
        // The app's own paste is in the line until its Return, and whoever types sees that it came.
        let mut line = PromptInput::new(start);
        let before = line.count();
        line.app_pasted();
        assert_ne!(line.count(), before);
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput)
        );
        assert_eq!(line.may_type(submitted, false, true), Ok(()));
        line.app_returned();
        assert_eq!(line.may_type(submitted, false, false), Ok(()));
        // A Return at a question or a dialog answers it: the line was not sent.
        let mut line = PromptInput::new(start);
        line.commit(at(10), "\r", true);
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput)
        );
        // A backslash before it makes a new line, also when it came by itself.
        let mut line = PromptInput::new(start);
        line.commit(at(10), "\\", false);
        line.commit(at(11), "\r", false);
        assert_eq!(
            line.may_type(submitted, false, false),
            Err(NotTyped::OwnerInput)
        );
    }

    #[test]
    fn an_agent_whose_time_has_passed_goes_on_now() {
        let limits = Limits {
            waiting: vec![LimitWait {
                session_id: "a".into(),
                continues_at: Some(noon() - Duration::minutes(5)),
            }],
            ..Limits::default()
        };
        assert_eq!(waiting_line(&limits, noon(), true), "1 agent goes on now");
    }
}
