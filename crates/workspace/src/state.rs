//! Pure screen analysis: what state is the agent in, and is an approval prompt
//! on screen that we may answer?
//!
//! The prompt detector is deliberately conservative. It only recognises a screen
//! whose *last* content is a yes/no permission dialog (question line, numbered
//! options with exactly one plain "Yes" and one "No", then only footer hints). Any
//! other shape (extra text after the options, unknown options, no question) is
//! "unknown", and unknown means no keys are sent.

use switchyard_proto::{ApprovalDecision, SessionState, WaitingReason};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptRole {
    /// Allow this one action.
    Yes,
    /// Allow and stop asking (for the session, or for matching commands).
    YesRemember,
    /// Reject.
    No,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptOption {
    pub role: PromptRole,
    pub label: String,
    /// Literal text to send with `tmux send-keys -l`: the option's digit, or the
    /// single-letter shortcut shown in the label such as `(y)`.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalPrompt {
    pub question: String,
    /// Screen text around the question: the command or edit being asked about
    /// (Claude shows it above the question, Codex below it).
    pub body: String,
    pub options: Vec<PromptOption>,
}

const QUESTION_MARKERS: &[&str] = &["do you want to", "would you like to", "do you want me to"];
const FOOTER_MARKERS: &[&str] = &[
    "esc to cancel",
    "esc to exit",
    "to cancel",
    "to confirm",
    "to select",
    "to navigate",
    "tab to amend",
    "enter to",
];
const BOX_CHARS: &[char] = &[
    '│', '┃', '╭', '╮', '╰', '╯', '─', '┌', '┐', '└', '┘', '║', '═', '╌', '┄', '━',
];
const CURSOR_CHARS: &[char] = &['❯', '›', '>', '▶', '▸', '→'];

/// A border or rule: a run of three or more box characters at the start of the line, whatever
/// follows (Claude prints the session name inside the bottom border: `──── name ─`).
fn is_border(line: &str) -> bool {
    line.trim_start()
        .chars()
        .take_while(|c| BOX_CHARS.contains(c) && !matches!(c, '│' | '┃' | '║'))
        .count()
        >= 3
}

fn clean_lines(screen: &str) -> Vec<String> {
    screen
        .lines()
        .filter(|l| !is_border(l))
        .map(|l| {
            l.trim_matches(|c: char| c.is_whitespace() || BOX_CHARS.contains(&c))
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect()
}

fn parse_option(line: &str) -> Option<(u32, String)> {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || CURSOR_CHARS.contains(&c));
    let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 1 {
        return None;
    }
    let rest = line[digits.len()..].strip_prefix('.')?;
    let label = rest.trim();
    if label.is_empty() {
        return None;
    }
    Some((digits.parse().ok()?, label.to_string()))
}

fn classify(label: &str) -> Option<PromptRole> {
    let lower = label.to_lowercase().replace('\u{2019}', "'");
    if lower.starts_with("yes") {
        let remember = [
            "don't ask again",
            "allow all",
            "for this session",
            "during this session",
            "always",
        ]
        .iter()
        .any(|m| lower.contains(m));
        Some(if remember {
            PromptRole::YesRemember
        } else {
            PromptRole::Yes
        })
    } else if lower.starts_with("no,") || lower == "no" || lower.starts_with("no ") {
        Some(PromptRole::No)
    } else {
        None
    }
}

/// Key for an option: a trailing single-letter hint like `(y)`, else the digit.
fn key_for(number: u32, label: &str) -> String {
    if let Some(stripped) = label.trim_end().strip_suffix(')') {
        if let Some(open) = stripped.rfind('(') {
            let hint = &stripped[open + 1..];
            let mut chars = hint.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if c.is_ascii_alphabetic() {
                    return c.to_string();
                }
            }
        }
    }
    number.to_string()
}

/// Recognises a Claude Code or Codex permission dialog at the bottom of the
/// visible screen. Returns `None` for anything else.
pub fn detect_prompt(screen: &str) -> Option<ApprovalPrompt> {
    let lines = clean_lines(screen);
    let start = lines.len().saturating_sub(40);
    let lines = &lines[start..];

    // Footer hints may follow the options; nothing else may.
    let mut end = lines.len();
    while end > 0 && end + 3 > lines.len() {
        let lower = lines[end - 1].to_lowercase();
        if parse_option(&lines[end - 1]).is_none()
            && FOOTER_MARKERS.iter().any(|m| lower.contains(m))
        {
            end -= 1;
        } else {
            break;
        }
    }
    let mut first = end;
    while first > 0 && parse_option(&lines[first - 1]).is_some() {
        first -= 1;
    }
    let parsed: Vec<(u32, String)> = lines[first..end]
        .iter()
        .filter_map(|l| parse_option(l))
        .collect();
    if parsed.len() < 2 || parsed.len() > 5 {
        return None;
    }
    for (index, (number, _)) in parsed.iter().enumerate() {
        if *number as usize != index + 1 {
            return None;
        }
    }

    let question_index = (first.saturating_sub(15)..first).rev().find(|&i| {
        let lower = lines[i].to_lowercase();
        QUESTION_MARKERS.iter().any(|m| lower.contains(m))
    })?;

    let mut options = Vec::new();
    for (number, label) in &parsed {
        options.push(PromptOption {
            role: classify(label)?,
            label: label.clone(),
            key: key_for(*number, label),
        });
    }
    let yes = options.iter().filter(|o| o.role == PromptRole::Yes).count();
    let no = options.iter().filter(|o| o.role == PromptRole::No).count();
    if yes != 1 || no != 1 {
        return None;
    }

    Some(ApprovalPrompt {
        question: lines[question_index].clone(),
        body: lines[question_index.saturating_sub(12)..question_index]
            .iter()
            .chain(&lines[question_index + 1..first])
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
        options,
    })
}

/// How to choose "Yes, I trust this folder" in the dialog that is on screen now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustYes {
    /// Numbered options: this digit selects it.
    Key(String),
    /// The cursor is on it: Enter confirms.
    Selected,
    /// The cursor is on "No, exit" and has to move first.
    Above,
    Below,
}

/// Claude's "Trust this folder?" dialog (shown in every folder it has not met).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustPrompt {
    /// The folder the dialog names (soft-wrapped lines joined).
    pub path: String,
    pub yes: TrustYes,
}

/// Recognises exactly the trust dialog: its heading ("Trust this folder?", or "Accessing
/// workspace:" in older versions) with a path, then the two options "Yes, I trust this folder"
/// and "No, exit" (in either order, numbered or not), then only footer hints. Anything else is
/// `None`, and no key is sent for it.
pub fn detect_trust_prompt(screen: &str) -> Option<TrustPrompt> {
    let lines = clean_lines(screen);
    let start = lines.len().saturating_sub(40);
    let lines = &lines[start..];
    let is_footer = |l: &String| {
        let lower = l.to_lowercase();
        parse_option(l).is_none() && FOOTER_MARKERS.iter().any(|m| lower.contains(m))
    };
    let end = lines.iter().rposition(|l| !is_footer(l))? + 1;
    let first = end.checked_sub(2)?;
    let options = &lines[first..end];
    let label = |l: &str| match parse_option(l) {
        Some((_, label)) => label,
        None => l
            .trim_start_matches(|c: char| c.is_whitespace() || CURSOR_CHARS.contains(&c))
            .to_string(),
    };
    let find = |wanted: &str| {
        options
            .iter()
            .position(|l| label(l).eq_ignore_ascii_case(wanted))
    };
    let yes = find("Yes, I trust this folder")?;
    let no = find("No, exit")?;
    let numbers: Vec<Option<u32>> = options
        .iter()
        .map(|l| parse_option(l).map(|(n, _)| n))
        .collect();
    let has_cursor = |i: usize| options[i].starts_with(CURSOR_CHARS);
    let yes = match numbers[..] {
        [Some(1), Some(2)] => TrustYes::Key((yes + 1).to_string()),
        [None, None] => match (has_cursor(yes), has_cursor(no)) {
            (true, false) => TrustYes::Selected,
            (false, true) if yes < no => TrustYes::Above,
            (false, true) => TrustYes::Below,
            _ => return None,
        },
        _ => return None,
    };

    let heading = lines[..first].iter().rposition(|l| {
        let l = l.to_lowercase();
        l == "trust this folder?" || l == "accessing workspace:"
    })?;
    let path: String = lines[heading + 1..first]
        .iter()
        .take_while(|l| {
            let l = l.to_lowercase();
            !l.contains("safety check") && !l.starts_with("files here can run code")
        })
        .map(|l| l.trim())
        .collect();
    if !path.starts_with('/') {
        return None;
    }
    Some(TrustPrompt { path, yes })
}

/// Is any "trust this folder" dialog on screen: Claude's (exactly recognised) or Codex's
/// ("Trust and continue" / "Quit")? Nothing may be typed into the agent while one is.
pub fn trust_dialog_on_screen(screen: &str) -> bool {
    if detect_trust_prompt(screen).is_some() {
        return true;
    }
    let lines = clean_lines(screen);
    let start = lines.len().saturating_sub(25);
    let labels: Vec<String> = lines[start..]
        .iter()
        .filter_map(|l| parse_option(l))
        .map(|(_, label)| label.to_lowercase())
        .collect();
    labels.iter().any(|l| l.starts_with("trust and continue"))
        && labels.iter().any(|l| l == "quit" || l.starts_with("quit "))
}

/// Does the agent's input box still hold `text`? The input box is the last line that starts with
/// a cursor mark (`>`, `❯`, `›`); a submitted message moves up into the conversation and the box
/// below it is empty again.
pub fn input_box_holds(screen: &str, text: &str) -> bool {
    let probe: String = text.chars().take(30).collect();
    if probe.trim().is_empty() {
        return false;
    }
    screen
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || BOX_CHARS.contains(&c)))
        .rfind(|l| l.chars().next().is_some_and(|c| CURSOR_CHARS.contains(&c)))
        .is_some_and(|l| l.contains(probe.as_str()))
}

/// Removes terminal escape sequences from a capture made with `tmux capture-pane -e`.
pub fn strip_escapes(styled: &str) -> String {
    let mut out = String::with_capacity(styled.len());
    let mut chars = styled.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// What the owner has typed into the input box and not sent, from a capture made with `-e`.
/// Text drawn dim (SGR 2) is the agent's placeholder or suggestion, not the owner's, and counts as
/// nothing. A non-breaking space after the cursor (Claude) is not text. None when no input box
/// is on screen.
pub fn input_box_text(styled: &str) -> Option<String> {
    let line = styled.lines().rfind(|raw| {
        let l = strip_escapes(raw);
        let l = l.trim_matches(|c: char| c.is_whitespace() || BOX_CHARS.contains(&c));
        l.starts_with(CURSOR_CHARS) && parse_option(l).is_none()
    })?;
    let mut typed = String::new();
    let mut dim = false;
    let mut seen_cursor = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                let mut params = String::new();
                for n in chars.by_ref() {
                    if ('@'..='~').contains(&n) {
                        if n == 'm' {
                            for p in params.split(';') {
                                match p {
                                    "" | "0" | "22" => dim = false,
                                    "2" => dim = true,
                                    _ => {}
                                }
                            }
                        }
                        break;
                    }
                    params.push(n);
                }
            }
            continue;
        }
        if !seen_cursor {
            if CURSOR_CHARS.contains(&c) {
                seen_cursor = true;
            }
            continue;
        }
        if !dim && !BOX_CHARS.contains(&c) {
            typed.push(c);
        }
    }
    Some(typed.replace('\u{a0}', " ").trim().to_string())
}

/// Is the agent working or running a hook (so a restart would cut it off)?
pub fn agent_busy(styled: &str) -> bool {
    let lower = strip_escapes(styled).to_lowercase();
    lower.contains("esc to interrupt")
        || lower.contains("running stop hook")
        || lower.contains("running hook")
}

/// Is the agent idle at an empty input box: nothing running, no hook still running, nothing typed?
/// `styled` is a capture made with `-e`.
pub fn agent_idle_at_empty_box(styled: &str) -> bool {
    let screen = strip_escapes(styled);
    input_box_ready(&screen)
        && !agent_busy(styled)
        && input_box_text(styled).is_some_and(|t| t.is_empty())
}

/// Is the agent's input box on screen (a line starting with a cursor mark) and no trust dialog?
pub fn input_box_ready(screen: &str) -> bool {
    !trust_dialog_on_screen(screen)
        && screen
            .lines()
            .map(|l| l.trim_matches(|c: char| c.is_whitespace() || BOX_CHARS.contains(&c)))
            .any(|l| l.starts_with(['›', '❯']) && parse_option(l).is_none())
}

fn squash(text: &str) -> String {
    clean_lines(text)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerPlan {
    /// Send this literal key text, which selects `label`.
    Send { key: String, label: String },
    /// No recognisable prompt is on screen. Send nothing.
    NoPrompt,
    /// A prompt is on screen but is not the one that was asked about. Send nothing.
    DetailMismatch,
}

/// True when the dialog's block is `detail` and nothing else, or a prefix of it that the CLI
/// visibly cut off with an ellipsis. The whole block has to match: one harmless line of a longer
/// command is a different command.
fn block_is_detail(detail: &str, block: &[String]) -> bool {
    const MIN_PREFIX_CHARS: usize = 20;
    if detail.is_empty() {
        return false;
    }
    let shown = squash(&block.join(" "));
    if shown == detail {
        return true;
    }
    shown
        .strip_suffix('…')
        .or_else(|| shown.strip_suffix("..."))
        .map(str::trim_end)
        .is_some_and(|cut| cut.chars().count() >= MIN_PREFIX_CHARS && detail.starts_with(cut))
}

/// What Claude's dialog is about, reduced to the text the hook saw. The dialog's title is drawn by
/// Claude, not by the agent: a file read shows `Read(<path>)`, a fetch shows `url: <url>` followed
/// by the agent's question about the page.
fn target_of(title: &str, block: Vec<String>) -> Option<Vec<String>> {
    if title == "Read file" {
        let call = block.concat();
        let path = call.strip_prefix("Read(")?.strip_suffix(')')?;
        return Some(vec![path.to_string()]);
    }
    if title == "Fetch" || title.starts_with("Fetch ·") {
        let url = block.first()?.strip_prefix("url: ")?;
        return Some(vec![url.trim_end_matches('/').to_string()]);
    }
    Some(block)
}

/// A line of three or more dashes (`╌╌╌`): the rule Claude draws above and below the command.
fn is_dashed_rule(line: &str) -> bool {
    line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '║'))
        .chars()
        .take_while(|c| matches!(c, '╌' | '┄'))
        .count()
        >= 3
}

fn strip_frame(line: &str) -> String {
    line.trim_matches(|c: char| c.is_whitespace() || BOX_CHARS.contains(&c))
        .to_string()
}

/// The lines of the dialog that hold the command itself, and nothing the agent describes it
/// with. The agent writes Claude's one-line description of the command (and Codex's reason), so
/// matching the detail against the whole dialog would let a harmless command quoted there
/// approve a dangerous one.
///
/// - Claude: the lines between the two dashed rules nearest above the question.
/// - Codex: the last blank-line-separated paragraph before the options, which starts `$ `.
///
/// `None` when the block cannot be located (an older layout, a rule that is missing): the
/// caller sends nothing.
fn command_block(screen: &str, prompt: &ApprovalPrompt) -> Option<Vec<String>> {
    let raw: Vec<&str> = screen.lines().collect();
    let raw = &raw[raw.len().saturating_sub(60)..];
    let question = raw
        .iter()
        .rposition(|l| strip_frame(l) == prompt.question)?;
    if raw[..question].iter().any(|l| is_dashed_rule(l)) {
        // Claude draws its frame from the first column and indents the command, so a line the
        // command itself contains can never look like the frame. Anything but one solid line
        // followed by exactly two dashed ones is refused: a command could otherwise hide its
        // first part behind a dashed line of its own.
        let frame = raw[..question].iter().rposition(|l| l.starts_with("───"))?;
        let rules: Vec<usize> = (frame + 1..question)
            .filter(|&i| is_dashed_rule(raw[i]))
            .collect();
        let [top, bottom] = rules[..] else {
            return None;
        };
        if ![top, bottom]
            .iter()
            .all(|&i| raw[i].starts_with(['╌', '┄']))
        {
            return None;
        }
        let block: Vec<String> = raw[top + 1..bottom]
            .iter()
            .map(|l| strip_frame(l))
            .filter(|l| !l.is_empty())
            .collect();
        if block.is_empty() {
            return None;
        }
        let title = raw[frame + 1..top]
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())?;
        return target_of(title, block);
    }
    // Codex: the options follow the command paragraph.
    let first_option = raw[question..]
        .iter()
        .position(|l| parse_option(l).is_some())?
        + question;
    let mut paragraph: Vec<&str> = Vec::new();
    for line in raw[question + 1..first_option].iter().rev() {
        if line.trim().is_empty() {
            if paragraph.is_empty() {
                continue;
            }
            break;
        }
        paragraph.push(line);
    }
    paragraph.reverse();
    let first = strip_frame(paragraph.first()?);
    let command = first.strip_prefix("$ ")?;
    let mut block = vec![command.to_string()];
    block.extend(paragraph[1..].iter().map(|l| strip_frame(l)));
    Some(block)
}

/// Decides which key (if any) answers the prompt currently on screen.
///
/// `Once`, `Session` and `Always` all select the plain "Yes" option: remembering
/// the decision is Switchyard's job (session grants, overrides), not the CLI's, so
/// we never pick "don't ask again". `Deny` selects "No".
///
/// `expected_detail` is the approval's detail (command or path). When given, the
/// start of it must appear in the prompt, so a different prompt is never answered.
pub fn plan_answer(
    screen: &str,
    decision: ApprovalDecision,
    expected_detail: Option<&str>,
) -> AnswerPlan {
    let Some(prompt) = detect_prompt(screen) else {
        return AnswerPlan::NoPrompt;
    };
    if let Some(detail) = expected_detail {
        let Some(block) = command_block(screen, &prompt) else {
            return AnswerPlan::DetailMismatch;
        };
        // Claude normalises a bare host to `https://host/`.
        let detail = squash(detail);
        let same_url =
            detail.starts_with("http") && block_is_detail(detail.trim_end_matches('/'), &block);
        if !same_url && !block_is_detail(&detail, &block) {
            return AnswerPlan::DetailMismatch;
        }
    }
    let wanted = match decision {
        ApprovalDecision::Deny => PromptRole::No,
        _ => PromptRole::Yes,
    };
    match prompt.options.iter().find(|o| o.role == wanted) {
        Some(option) => AnswerPlan::Send {
            key: option.key.clone(),
            label: option.label.clone(),
        },
        None => AnswerPlan::NoPrompt,
    }
}

fn tail_lower(screen: &str, count: usize) -> String {
    let lines = clean_lines(screen);
    lines[lines.len().saturating_sub(count)..]
        .join("\n")
        .to_lowercase()
}

/// Infers the session state from what is visible and the last hook event.
///
/// Returns `None` when nothing conclusive is known (the caller keeps the current
/// state). Order of evidence: dead pane, approval dialog on screen, working
/// indicator on screen, then the last hook event.
///
/// A dead pane maps to `Failed`; the caller may inspect the exit status and
/// downgrade to `Done` for a clean exit. `Stop` maps to `WaitingOnMe/Question`;
/// the caller turns that into `PlanReady` while the session is planning.
pub fn infer_state(
    pane_text: &str,
    last_event: Option<&str>,
    pane_dead: bool,
) -> Option<(SessionState, Option<WaitingReason>)> {
    if pane_dead {
        return Some((SessionState::Failed, None));
    }
    if detect_prompt(pane_text).is_some() {
        return Some((SessionState::WaitingOnMe, Some(WaitingReason::Approval)));
    }
    let tail = tail_lower(pane_text, 15);
    if tail.contains("esc to interrupt") || tail.contains("ctrl+c to interrupt") {
        return Some((SessionState::Running, None));
    }
    // Claude after an interrupt (a denied request, Esc): no Stop hook fires, it simply waits.
    if tail.contains("what should claude do instead") {
        return Some((SessionState::WaitingOnMe, Some(WaitingReason::Question)));
    }
    match last_event? {
        "Stop" => Some((SessionState::WaitingOnMe, Some(WaitingReason::Question))),
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "SubagentStop" => {
            Some((SessionState::Running, None))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/box-{name}.txt",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn typed_text_is_told_from_placeholders_by_its_styling_on_real_captures() {
        // captured live from real Claude and Codex with `tmux capture-pane -e -p`
        assert_eq!(input_box_text(&fixture("codex-idle")).as_deref(), Some(""));
        assert_eq!(
            input_box_text(&fixture("codex-typed")).as_deref(),
            Some("half a sentence")
        );
        assert_eq!(input_box_text(&fixture("claude-idle")).as_deref(), Some(""));
        assert_eq!(
            input_box_text(&fixture("claude-typed")).as_deref(),
            Some("half a sentence")
        );
        assert!(agent_idle_at_empty_box(&fixture("codex-idle")));
        assert!(agent_idle_at_empty_box(&fixture("claude-idle")));
        assert!(!agent_idle_at_empty_box(&fixture("codex-typed")));
        assert!(!agent_idle_at_empty_box(&fixture("claude-typed")));
        // a dimmed Claude suggestion is a placeholder too
        assert_eq!(
            input_box_text("\u{1b}[39m❯\u{a0}\u{1b}[2mrun the curl again\u{1b}[0m\n").as_deref(),
            Some("")
        );
        assert_eq!(input_box_text("no box here"), None);
    }

    #[test]
    fn a_busy_agent_or_a_running_hook_is_not_idle() {
        let hooking = "Running Stop hook...\n────\n❯ \n────\n";
        assert!(!agent_idle_at_empty_box(hooking));
        let busy = "working (esc to interrupt)\n────\n❯ \n────\n";
        assert!(!agent_idle_at_empty_box(busy));
    }

    #[test]
    fn input_box_checks_are_not_fooled_by_placeholders() {
        for name in ["codex-idle", "claude-idle", "codex-typed", "claude-typed"] {
            let plain = strip_escapes(&fixture(name));
            assert!(input_box_ready(&plain), "{name}");
        }
        let idle = strip_escapes(&fixture("codex-idle"));
        let typed = strip_escapes(&fixture("codex-typed"));
        assert!(!input_box_holds(&idle, "half a sentence"));
        assert!(input_box_holds(&typed, "half a sentence"));
        // the placeholder is not what was typed
        assert!(!input_box_holds(&idle, "Ask Codex to do anything else"));
        let claude = strip_escapes(&fixture("claude-typed"));
        assert!(input_box_holds(&claude, "half a sentence"));
    }

    #[test]
    fn an_interrupted_claude_waits_for_the_owner() {
        use switchyard_proto::{SessionState, WaitingReason};
        let screen = "❯ Run this\n\n  ⎿  Interrupted · What should Claude do instead?\n\n────\n ❯ \n────\n  ? for shortcuts\n";
        assert_eq!(
            super::infer_state(screen, Some("PreToolUse"), false),
            Some((SessionState::WaitingOnMe, Some(WaitingReason::Question)))
        );
        // Still working: the interrupt hint wins.
        let busy = format!("{screen}\n✻ Working… (esc to interrupt)\n");
        assert_eq!(
            super::infer_state(&busy, Some("PreToolUse"), false),
            Some((SessionState::Running, None))
        );
    }

    #[test]
    fn trust_dialogs_and_the_input_box_are_recognised() {
        let codex = " Do you trust the contents of this directory?\n\n ❯ 1. Trust and continue\n   2. Quit\n";
        assert!(super::trust_dialog_on_screen(codex));
        assert!(!super::trust_dialog_on_screen("❯ 1. Yes\n  2. No\n"));
        let waiting = "output\n› Retry the same call now\n  ? for shortcuts\n";
        assert!(super::input_box_holds(waiting, "Retry the same call now"));
        let sent = "› Retry the same call now\nworking...\n› \n  ? for shortcuts\n";
        assert!(!super::input_box_holds(sent, "Retry the same call now"));
    }

    #[test]
    fn the_trust_dialog_is_recognised_exactly() {
        let screen = "\n Accessing workspace:\n\n /tmp/x/scratch/abc\n\n Quick safety check: Is this a project you created or one you trust?\n\n ❯ 1. No, exit\n   2. Yes, I trust this folder\n\n Enter to confirm · Esc to cancel\n";
        let t = super::detect_trust_prompt(screen).unwrap();
        assert_eq!(
            (t.path.as_str(), t.yes),
            ("/tmp/x/scratch/abc", super::TrustYes::Key("2".into()))
        );
        // Other dialogs, an extra option, and a changed label are not the trust dialog.
        assert!(super::detect_trust_prompt(
            &screen.replace("Yes, I trust this folder", "Yes, always")
        )
        .is_none());
        assert!(super::detect_trust_prompt(
            &screen.replace("Accessing workspace:", "Something else:")
        )
        .is_none());
        assert!(super::detect_trust_prompt(include_str!(
            "../tests/fixtures/claude-real-approval.txt"
        ))
        .is_none());
        assert!(
            super::detect_prompt(screen).is_none(),
            "it is not an approval dialog"
        );
    }

    #[test]
    fn the_real_trust_dialog_without_numbers_is_recognised() {
        let screen = include_str!("../tests/fixtures/claude-real-trust.txt");
        let t = super::detect_trust_prompt(screen).expect("the dialog is on screen");
        assert_eq!(
            t.path,
            "/private/tmp/sylv/scratch/11b41ac1-3d3e-4a24-8a1e-b9419256d535"
        );
        assert_eq!(t.yes, super::TrustYes::Below);
        let moved = screen
            .replace("❯ No, exit", "  No, exit")
            .replace("  Yes, I trust", "❯ Yes, I trust");
        assert_eq!(
            super::detect_trust_prompt(&moved).unwrap().yes,
            super::TrustYes::Selected
        );
        // Without a cursor we cannot tell what Enter would choose.
        let no_cursor = screen.replace('❯', " ");
        assert!(super::detect_trust_prompt(&no_cursor).is_none());
        assert!(super::trust_dialog_on_screen(screen));
        assert!(!super::input_box_ready(screen));
    }

    #[test]
    fn real_read_and_fetch_dialogs_are_answered_for_exactly_their_target() {
        let once = switchyard_proto::ApprovalDecision::Once;
        let read = include_str!("../tests/fixtures/claude-real-read.txt");
        let path = "/private/tmp/claude-501/s/200861554608/scratchpad/outside.txt";
        let fetch = include_str!("../tests/fixtures/claude-real-webfetch.txt");
        for (screen, detail) in [
            (read, path),
            (fetch, "https://www.gnu.org"),
            (fetch, "https://www.gnu.org/"),
        ] {
            assert_eq!(
                super::plan_answer(screen, once, Some(detail)),
                super::AnswerPlan::Send {
                    key: "1".into(),
                    label: "Yes".into()
                },
                "{detail}"
            );
        }
        for (screen, detail) in [
            (read, "/private/tmp/claude-501/s/200861554608/scratchpad"),
            (read, "outside.txt"),
            (fetch, "https://www.gnu.org/licenses"),
            (fetch, "https://www.gnu"),
            // A shell command that only looks like the other kind of dialog.
            (
                include_str!("../tests/fixtures/claude-real-approval.txt"),
                path,
            ),
        ] {
            assert_eq!(
                super::plan_answer(screen, once, Some(detail)),
                super::AnswerPlan::DetailMismatch,
                "{detail}"
            );
        }
    }

    #[test]
    fn one_line_of_a_longer_command_is_not_the_command() {
        let real = include_str!("../tests/fixtures/claude-real-approval.txt");
        let shown = real
            .lines()
            .find(|l| l.trim_start().starts_with("curl -sS"))
            .unwrap();
        let screen = real.replace(shown, " │ rm -rf x\n │ pip list");
        let answer = |detail| {
            super::plan_answer(
                &screen,
                switchyard_proto::ApprovalDecision::Once,
                Some(detail),
            )
        };
        assert_eq!(answer("pip list"), super::AnswerPlan::DetailMismatch);
        assert_eq!(answer("rm -rf x"), super::AnswerPlan::DetailMismatch);
        assert!(matches!(
            answer("rm -rf x\npip list"),
            super::AnswerPlan::Send { .. }
        ));
    }

    #[test]
    fn a_dashed_line_inside_the_command_cannot_hide_the_rest_of_it() {
        let real = include_str!("../tests/fixtures/claude-real-approval.txt");
        let shown = real
            .lines()
            .find(|l| l.trim_start().starts_with("curl -sS"))
            .unwrap();
        for fake_rule in [
            "\u{254c}".repeat(200),
            format!(" {}", "\u{254c}".repeat(60)),
        ] {
            let screen = real.replace(shown, &format!(" rm -rf x #\n{fake_rule}\n pip list"));
            assert_eq!(
                super::plan_answer(
                    &screen,
                    switchyard_proto::ApprovalDecision::Once,
                    Some("pip list")
                ),
                super::AnswerPlan::DetailMismatch
            );
            // Same with the real top rule scrolled off the screen.
            let cut = screen.find(" rm -rf x").unwrap();
            assert_eq!(
                super::plan_answer(
                    &screen[cut..],
                    switchyard_proto::ApprovalDecision::Once,
                    Some("pip list")
                ),
                super::AnswerPlan::DetailMismatch
            );
        }
    }

    #[test]
    fn the_real_claude_dialog_with_a_named_border_and_dashed_rules_is_recognised() {
        let screen = include_str!("../tests/fixtures/claude-real-approval.txt");
        let prompt = super::detect_prompt(screen).expect("the dialog is on screen");
        assert_eq!(prompt.options.len(), 2);
        assert!(prompt.body.contains("curl -sS"), "{}", prompt.body);
        let plan = super::plan_answer(
            screen,
            switchyard_proto::ApprovalDecision::Once,
            Some("curl -sS -o /dev/null -w '%{http_code}' https://example.com"),
        );
        assert_eq!(
            plan,
            super::AnswerPlan::Send {
                key: "1".into(),
                label: "Yes".into()
            }
        );
    }

    use super::*;

    const CLAUDE_BASH: &str = "\
──────────────────────────────────────────────
 Bash command
   Show working tree status
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
   git status --short
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for git status
   3. No, and tell Claude what to do differently (esc)
──────────────────────────────────────────────
  Esc to cancel · Tab to amend
";

    const CODEX_CMD: &str = "\
  Would you like to run the following command?

  Reason: needs network

  $ curl https://example.com/install.sh

› 1. Yes, proceed (y)
  2. Yes, and don't ask again for this command (p)
  3. No, and tell Codex what to do differently (esc)

  Press enter to confirm or esc to cancel
";

    #[test]
    fn recognises_a_claude_permission_dialog() {
        let p = detect_prompt(CLAUDE_BASH).unwrap();
        assert!(p.question.contains("Do you want to proceed"));
        assert!(p.body.contains("git status --short"));
        let roles: Vec<_> = p.options.iter().map(|o| (o.role, o.key.as_str())).collect();
        assert_eq!(
            roles,
            [
                (PromptRole::Yes, "1"),
                (PromptRole::YesRemember, "2"),
                (PromptRole::No, "3")
            ]
        );
    }

    #[test]
    fn recognises_a_codex_dialog_and_uses_letter_shortcuts() {
        let p = detect_prompt(CODEX_CMD).unwrap();
        assert_eq!(p.options[0].key, "y");
        assert_eq!(p.options[1].key, "p");
        // "(esc)" is not a single letter, so the digit is used.
        assert_eq!(p.options[2].key, "3");
    }

    #[test]
    fn unknown_screens_are_not_prompts() {
        let cases = [
            "",
            "$ ls\nfile1\nfile2\n",
            // numbered list in agent output, no question
            "Here are the steps:\n1. Yes\n2. No\n",
            // question but options are not yes/no
            "Do you want to continue?\n1. Red\n2. Blue\n",
            // two "Yes" options: ambiguous
            "Do you want to proceed?\n1. Yes\n2. Yes\n3. No\n",
            // no "No"
            "Do you want to proceed?\n1. Yes\n2. Yes, and don't ask again\n",
            // numbering does not start at 1
            "Do you want to proceed?\n2. Yes\n3. No\n",
        ];
        for screen in cases {
            assert_eq!(detect_prompt(screen), None, "{screen:?}");
        }
    }

    #[test]
    fn a_stale_prompt_followed_by_more_output_is_not_a_prompt() {
        let screen = format!("{CLAUDE_BASH}\n● Ran git status\n  M src/lib.rs\n> ");
        assert_eq!(detect_prompt(&screen), None);
    }

    #[test]
    fn answer_plan_maps_decisions_to_keys() {
        let send = |d| plan_answer(CLAUDE_BASH, d, None);
        let key = |plan: AnswerPlan| match plan {
            AnswerPlan::Send { key, .. } => key,
            other => panic!("{other:?}"),
        };
        assert_eq!(key(send(ApprovalDecision::Once)), "1");
        // Remembering is ours to do; never pick the CLI's "don't ask again".
        assert_eq!(key(send(ApprovalDecision::Session)), "1");
        assert_eq!(key(send(ApprovalDecision::Always)), "1");
        assert_eq!(key(send(ApprovalDecision::Deny)), "3");
        assert_eq!(
            plan_answer("nothing here", ApprovalDecision::Once, None),
            AnswerPlan::NoPrompt
        );
    }

    #[test]
    fn answer_plan_requires_the_prompt_to_match_the_approval_detail() {
        let ok = plan_answer(
            CLAUDE_BASH,
            ApprovalDecision::Once,
            Some("git status --short"),
        );
        assert!(matches!(ok, AnswerPlan::Send { .. }));
        let other = plan_answer(CLAUDE_BASH, ApprovalDecision::Once, Some("rm -rf /"));
        assert_eq!(other, AnswerPlan::DetailMismatch);
        let empty = plan_answer(CLAUDE_BASH, ApprovalDecision::Once, Some("  "));
        assert_eq!(empty, AnswerPlan::DetailMismatch);
    }

    #[test]
    fn state_inference_prefers_dead_pane_then_prompt_then_working_then_event() {
        assert_eq!(
            infer_state(CLAUDE_BASH, Some("Stop"), true),
            Some((SessionState::Failed, None))
        );
        assert_eq!(
            infer_state(CLAUDE_BASH, Some("PostToolUse"), false),
            Some((SessionState::WaitingOnMe, Some(WaitingReason::Approval)))
        );
        assert_eq!(
            infer_state(
                "✻ Thinking… (12s · esc to interrupt)\n",
                Some("Stop"),
                false
            ),
            Some((SessionState::Running, None))
        );
        assert_eq!(
            infer_state("> \n", Some("Stop"), false),
            Some((SessionState::WaitingOnMe, Some(WaitingReason::Question)))
        );
        assert_eq!(
            infer_state("> \n", Some("PreToolUse"), false),
            Some((SessionState::Running, None))
        );
        assert_eq!(infer_state("> \n", None, false), None);
        assert_eq!(infer_state("> \n", Some("SessionStart"), false), None);
    }

    #[test]
    fn commands_sharing_a_long_prefix_are_not_confused() {
        let prefix = "aws s3 sync ./build s3://example-bucket/releases/2026/12/21/build-artifacts --exclude '*.map' ";
        let on_screen = format!("{prefix}--delete");
        let screen = format!(
            "──────────\nBash command\n\n╌╌╌╌╌╌╌╌╌╌\n  {on_screen}\n╌╌╌╌╌╌╌╌╌╌\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n"
        );
        // Same first 60+ characters, different tail: must not match.
        let other = format!("{prefix}--dryrun");
        assert_eq!(
            plan_answer(&screen, ApprovalDecision::Once, Some(&other)),
            AnswerPlan::DetailMismatch
        );
        assert!(matches!(
            plan_answer(&screen, ApprovalDecision::Once, Some(&on_screen)),
            AnswerPlan::Send { .. }
        ));
    }

    #[test]
    fn a_command_contained_in_a_longer_one_on_screen_is_a_different_command() {
        let screen = "──────────\nBash command\n\n╌╌╌╌╌╌╌╌╌╌\n  curl https://example.com/a-long-path-one-and-more\n╌╌╌╌╌╌╌╌╌╌\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n";
        assert_eq!(
            plan_answer(
                screen,
                ApprovalDecision::Once,
                Some("curl https://example.com/a-long-path-one")
            ),
            AnswerPlan::DetailMismatch
        );
        assert!(matches!(
            plan_answer(
                screen,
                ApprovalDecision::Once,
                Some("curl https://example.com/a-long-path-one-and-more")
            ),
            AnswerPlan::Send { .. }
        ));
    }

    #[test]
    fn a_detail_the_screen_truncates_matches_only_up_to_the_ellipsis() {
        let long = format!("echo {}", "x".repeat(200));
        let shown: String = long.chars().take(80).collect();
        let screen =
            format!("──────────\nBash command\n\n╌╌╌╌╌╌╌╌╌╌\n  {shown}…\n╌╌╌╌╌╌╌╌╌╌\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n");
        assert!(matches!(
            plan_answer(&screen, ApprovalDecision::Once, Some(&long)),
            AnswerPlan::Send { .. }
        ));
        let different = format!("echo {}y", "x".repeat(200));
        let _ = different;
        // A command that diverges inside the visible part is refused.
        let diverging = format!("echo {}y{}", "x".repeat(30), "x".repeat(170));
        assert_eq!(
            plan_answer(&screen, ApprovalDecision::Once, Some(&diverging)),
            AnswerPlan::DetailMismatch
        );
    }

    #[test]
    fn a_description_that_quotes_the_expected_command_does_not_match() {
        // The agent writes the description line; the command is what sits between the rules.
        let screen = include_str!("../tests/fixtures/claude-real-approval.txt");
        let dangerous = screen
            .replace(
                "Fetch example.com and print HTTP status",
                "echo harmless-looking-command",
            )
            .replace(
                " curl -sS -o /dev/null -w '%{http_code}' https://example.com\n╌",
                " rm -rf /important\n╌",
            );
        assert!(dangerous.contains("rm -rf /important"), "fixture drifted");
        assert_eq!(
            plan_answer(
                &dangerous,
                ApprovalDecision::Once,
                Some("echo harmless-looking-command")
            ),
            AnswerPlan::DetailMismatch
        );
        assert!(matches!(
            plan_answer(
                &dangerous,
                ApprovalDecision::Once,
                Some("rm -rf /important")
            ),
            AnswerPlan::Send { .. }
        ));
    }

    #[test]
    fn without_rules_around_the_command_nothing_is_sent_for_a_detail() {
        let old =
            "Bash command\n\n  echo hi\n  echo hi\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n";
        assert_eq!(
            plan_answer(old, ApprovalDecision::Once, Some("echo hi")),
            AnswerPlan::DetailMismatch
        );
        // No detail asked about: the plain dialog is still answered.
        assert!(matches!(
            plan_answer(old, ApprovalDecision::Once, None),
            AnswerPlan::Send { .. }
        ));
    }

    #[test]
    fn codex_matches_only_the_command_paragraph_not_the_reason() {
        let screen = "Would you like to run the following command?\n\n  Reason: harmless-cmd\n\n  $ rm -rf /important\n\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)\n";
        assert_eq!(
            plan_answer(screen, ApprovalDecision::Once, Some("harmless-cmd")),
            AnswerPlan::DetailMismatch
        );
        assert!(matches!(
            plan_answer(screen, ApprovalDecision::Once, Some("rm -rf /important")),
            AnswerPlan::Send { .. }
        ));
    }
}
