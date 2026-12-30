//! `launcher.query`, for the desktop's search. See "Desktop search" in `docs/api.md`.

use switchyard_proto::{
    clean_text, LauncherEntries, LauncherEntry, LauncherQuery, LauncherSettings, Session,
    SessionState, SourceItem, SourceKind, WaitingReason, KIND_AGENT, KIND_ITEM, KIND_NEW,
    KIND_OPEN, KIND_QUESTIONS, LAUNCHER_LIMIT, LAUNCHER_LIMIT_MOST, LAUNCHER_TITLE_MOST,
};

use super::{store_err, to_value, ApiResult, Engine};

/// What `words` find, in the order in which it is shown. `items` are those the Inbox lists.
pub(crate) fn entries(
    sessions: &[Session],
    items: &[SourceItem],
    settings: &LauncherSettings,
    words: &str,
    limit: usize,
) -> Vec<LauncherEntry> {
    let limit = limit.min(LAUNCHER_LIMIT_MOST as usize);
    if words.chars().filter(|c| !c.is_whitespace()).count() < 2 {
        return Vec::new();
    }
    let typed = words.trim_start();
    let (first, rest) = typed.split_once(char::is_whitespace).unwrap_or((typed, ""));
    let triggered = matches!(first.to_lowercase().as_str(), "yard" | "agent");
    let text = clean_text(if triggered { rest } else { "" });
    let waiting = sessions.iter().filter(|s| waits(s)).count();
    let count = match waiting {
        _ if !settings.agents => String::new(),
        0 => String::new(),
        1 => "1 agent waits".into(),
        n => format!("{n} agents wait"),
    };
    let questions = line(KIND_QUESTIONS, "Questions", count);

    if triggered && text.is_empty() {
        let mut found = vec![
            questions,
            line(KIND_NEW, "New agent", String::new()),
            line(KIND_OPEN, "Open Switchyard", String::new()),
        ];
        // "New agent" is in the answer however short it is.
        if limit == 1 {
            found.remove(0);
        }
        found.truncate(limit);
        return found;
    }

    let search = if triggered { rest } else { typed };
    let search: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let holds = |all: &str| {
        let all = all.to_lowercase();
        search.iter().all(|word| all.contains(word))
    };
    let mut agents: Vec<(&Session, LauncherEntry)> = sessions
        .iter()
        .filter(|_| settings.agents)
        .filter_map(|session| {
            let item = session
                .source_item_id
                .as_ref()
                .and_then(|id| items.iter().find(|item| &item.id == id));
            holds(&searched(session, item)).then(|| (session, agent_entry(session, item)))
        })
        .collect();
    agents.sort_by_key(|(session, entry)| {
        let latest = session.last_event_at.unwrap_or(session.created_at);
        (!entry.waiting, std::cmp::Reverse(latest))
    });
    let ask = if triggered {
        waiting > 0
    } else {
        agents.iter().any(|(_, entry)| entry.waiting)
    };

    let mut found = Vec::new();
    if triggered {
        let title = format!("New agent: {text}");
        found.push(line(KIND_NEW, &title, String::new()));
    }
    // "Questions" keeps a place below the agents, unless there is room for one line only.
    let room = limit.saturating_sub(found.len());
    let kept = usize::from(ask && room > 1);
    found.extend(agents.into_iter().map(|(_, entry)| entry).take(room - kept));
    if ask {
        found.push(questions);
    }
    found.extend(
        items
            .iter()
            .filter(|item| {
                settings.agents && settings.inbox && !item.dismissed && holds(&item.title)
            })
            .map(|item| LauncherEntry {
                id: Some(item.id.clone()),
                ..line(KIND_ITEM, &item.title, source_name(item.source).into())
            }),
    );
    found.truncate(limit);
    found
}

/// An entry without an id; its title and note are made fit to be shown.
fn line(kind: &str, title: &str, note: String) -> LauncherEntry {
    let title: String = clean_text(title)
        .chars()
        .take(LAUNCHER_TITLE_MOST)
        .collect();
    LauncherEntry {
        kind: kind.into(),
        id: None,
        title: title.trim_end().into(),
        note: clean_text(&note),
        waiting: false,
    }
}

/// A turn that ended with nothing asked is listed with those that wait, but the apps do not
/// count it: nobody is asked anything.
fn finished_turn(session: &Session) -> bool {
    session.state == SessionState::WaitingOnMe
        && session.waiting_reason == Some(WaitingReason::Question)
        && session.question.is_none()
}

fn waits(session: &Session) -> bool {
    session.state == SessionState::WaitingOnMe && !finished_turn(session)
}

fn state_word(session: &Session) -> &'static str {
    match session.state {
        _ if finished_turn(session) => "finished",
        SessionState::WaitingOnMe if session.waiting_reason == Some(WaitingReason::Interrupted) => {
            "stopped"
        }
        SessionState::WaitingOnMe => "asks",
        SessionState::Preparing => "preparing",
        SessionState::Review => "review",
        SessionState::Done => "done",
        SessionState::Failed => "failed",
        _ => "running",
    }
}

/// The name of the project's folder; never the folders above it.
fn project(session: &Session) -> Option<&str> {
    let path = session.repo_path.as_deref()?.trim_end_matches('/');
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

/// What names a linked item in the apps' lists: the ticket or pull request, or for a Slack
/// message its channel.
fn item_key(item: &SourceItem) -> String {
    match item.source {
        SourceKind::Jira | SourceKind::Github => item.external_id.clone(),
        SourceKind::Yumdrake => {
            let number = item.external_id.rsplit('/').next().unwrap_or_default();
            format!("#{number}")
        }
        SourceKind::Slack => item
            .detail
            .iter()
            .flat_map(|detail| &detail.facts)
            .find(|fact| fact.label == "Channel")
            .map_or_else(|| "Slack".into(), |fact| fact.text.clone()),
        // Its id holds an account number.
        SourceKind::Aws => source_name(item.source).into(),
    }
}

fn source_name(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Jira => "Jira",
        SourceKind::Github => "GitHub",
        SourceKind::Slack => "Slack",
        SourceKind::Yumdrake => "Yumdrake",
        SourceKind::Aws => "AWS",
    }
}

/// The agent's name as lists show it: without the ids of a Slack message at its start.
fn name<'a>(session: &'a Session, item: Option<&SourceItem>) -> &'a str {
    item.filter(|item| item.source == SourceKind::Slack)
        .and_then(|item| session.name.strip_prefix(&item.external_id))
        .map(|rest| rest.trim_start_matches([' ', ':', '\u{b7}', '-']))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&session.name)
}

/// What the typed words are looked for in.
fn searched(session: &Session, item: Option<&SourceItem>) -> String {
    [
        Some(name(session, item).to_string()),
        item.map(item_key),
        project(session).map(str::to_string),
        session.branch.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
}

fn agent_entry(session: &Session, item: Option<&SourceItem>) -> LauncherEntry {
    let name = name(session, item);
    let title = match item.map(item_key) {
        Some(key) if !name.contains(&key) => format!("{key} {name}"),
        _ => name.into(),
    };
    let note = format!(
        "{} \u{b7} {}",
        state_word(session),
        project(session).unwrap_or("Scratch")
    );
    LauncherEntry {
        id: Some(session.id.clone()),
        waiting: waits(session),
        ..line(KIND_AGENT, &title, note)
    }
}

impl Engine {
    /// Runs at every keystroke: it reads only the store and Core's memory, and asks no service.
    pub(super) async fn launcher_query(&self, query: LauncherQuery) -> ApiResult {
        let settings = self.settings().launcher;
        let mut sessions = self.store.list_sessions().map_err(store_err)?;
        // The question is kept in memory only; without it a finished turn looks like one.
        for session in &mut sessions {
            if session.state == SessionState::WaitingOnMe {
                *session = self.shown(session.clone());
            }
        }
        // For the keys of the agents' names, and with the second switch for their titles.
        let mut items = if settings.agents {
            self.store.list_source_items().map_err(store_err)?
        } else {
            Vec::new()
        };
        if settings.inbox {
            let listed = self.listed();
            // A board's item names its agent here, and is no entry of the Inbox.
            let of_a_board = self.store.board_items().map_err(store_err)?;
            items.retain(|item| of_a_board.contains(&item.id) || listed(item));
            for item in &mut items {
                item.dismissed |= of_a_board.contains(&item.id);
            }
        }
        let limit = query.limit.unwrap_or(LAUNCHER_LIMIT) as usize;
        let entries = entries(&sessions, &items, &settings, &query.words, limit);
        to_value(&LauncherEntries { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// Text that must reach no entry.
    const MARKER: &str = "zz-marker-7c1d";

    fn session_of(id: &str, name: &str, state: &str, minute: u32, more: Value) -> Session {
        let mut all = json!({"id": id, "name": name, "agent": "claude", "host": "local",
            "workspace_kind": "worktree", "path": "/w/a", "repo_path": "/src/webshop",
            "tmux_target": "t", "state": state,
            "created_at": format!("2026-03-04T10:{minute:02}:00Z")});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    fn running(id: &str, name: &str, minute: u32) -> Session {
        session_of(id, name, "running", minute, json!({}))
    }

    fn waiting(id: &str, name: &str, minute: u32) -> Session {
        let more = json!({"waiting_reason": "terminal"});
        session_of(id, name, "waiting_on_me", minute, more)
    }

    fn item(id: &str, source: &str, external_id: &str, title: &str) -> SourceItem {
        serde_json::from_value(
            json!({"id": id, "source": source, "external_id": external_id,
            "url": "https://x.example", "title": title, "body": "", "status": "open",
            "seen": false, "dismissed": false, "updated_at": "2026-03-04T10:00:00Z"}),
        )
        .unwrap()
    }

    const BOTH: LauncherSettings = LauncherSettings {
        agents: true,
        inbox: true,
    };

    fn ask(sessions: &[Session], words: &str) -> Vec<LauncherEntry> {
        entries(sessions, &[], &LauncherSettings::default(), words, 6)
    }

    fn ids(found: &[LauncherEntry]) -> Vec<&str> {
        found.iter().filter_map(|e| e.id.as_deref()).collect()
    }

    fn kinds(found: &[LauncherEntry]) -> Vec<&str> {
        found.iter().map(|e| e.kind.as_str()).collect()
    }

    fn many(count: u32) -> Vec<Session> {
        (0..count)
            .map(|i| running(&format!("s{i}"), "login fix", i))
            .collect()
    }

    #[test]
    fn every_word_must_occur() {
        let all = [
            running("a", "Fix the Login", 1),
            running("b", "login page", 2),
        ];
        assert_eq!(ids(&ask(&all, "LOGIN fix")), ["a"]);
        assert_eq!(ids(&ask(&all, "login")), ["b", "a"]);
        assert!(ask(&all, "login nothing").is_empty());
    }

    #[test]
    fn key_project_and_branch_are_searched() {
        let more = json!({"source_item_id": "jira:DO-4631", "branch": "feat/docdb",
            "repo_path": "/home/me/infra/"});
        let all = [session_of("a", "dev mongo", "running", 1, more)];
        let items = [item("jira:DO-4631", "jira", "DO-4631", "Move the database")];
        for words in ["do-4631", "infra", "feat/docdb", "mongo infra do-46"] {
            let found = entries(&all, &items, &LauncherSettings::default(), words, 6);
            assert_eq!(ids(&found), ["a"], "{words}");
            assert_eq!(found[0].title, "DO-4631 dev mongo");
            assert_eq!(found[0].note, "running \u{b7} infra");
        }
        // Neither the item's title nor the folders above the project.
        for words in ["database", "home"] {
            let found = entries(&all, &items, &LauncherSettings::default(), words, 6);
            assert!(found.is_empty(), "{words}: {found:?}");
        }
    }

    #[test]
    fn the_title_and_the_note_are_as_the_apps_show_them() {
        let slack = item("slack:C1:2.3", "slack", "C1:2.3", "hello");
        let all = [
            session_of(
                "a",
                "DO-1 named after it",
                "review",
                1,
                json!({"source_item_id": "j"}),
            ),
            session_of(
                "b",
                "C1:2.3 answer dana",
                "done",
                2,
                json!({"source_item_id": "slack:C1:2.3", "repo_path": null,
                    "workspace_kind": "scratch"}),
            ),
        ];
        let items = [item("j", "jira", "DO-1", "t"), slack];
        let found = entries(&all, &items, &LauncherSettings::default(), "named", 6);
        assert_eq!(found[0].title, "DO-1 named after it");
        assert_eq!(found[0].note, "review \u{b7} webshop");
        let found = entries(&all, &items, &LauncherSettings::default(), "dana", 6);
        assert_eq!(found[0].title, "Slack answer dana");
        assert_eq!(found[0].note, "done \u{b7} Scratch");
    }

    #[test]
    fn agents_that_wait_come_first_then_the_latest() {
        let finished = json!({"waiting_reason": "question"});
        let later = json!({"last_event_at": "2026-03-04T11:00:00Z"});
        let all = [
            waiting("old-ask", "login", 1),
            running("new-run", "login", 30),
            waiting("new-ask", "login", 2),
            session_of("touched", "login", "running", 0, later),
            session_of("finished", "login", "waiting_on_me", 3, finished),
        ];
        let found = ask(&all, "login");
        assert_eq!(
            ids(&found),
            ["new-ask", "old-ask", "touched", "new-run", "finished"]
        );
        let waits: Vec<bool> = found.iter().map(|e| e.waiting).collect();
        assert_eq!(waits, [true, true, false, false, false, false]);
        assert_eq!(found[0].note, "asks \u{b7} webshop");
        assert_eq!(found[4].note, "finished \u{b7} webshop");
        assert_eq!(found[5].note, "2 agents wait");
    }

    #[test]
    fn six_unless_asked_and_never_more_than_twenty() {
        let all = many(30);
        let none = LauncherSettings::default();
        assert_eq!(ask(&all, "login").len(), 6);
        assert_eq!(entries(&all, &[], &none, "login", 3).len(), 3);
        assert_eq!(entries(&all, &[], &none, "login", 20).len(), 20);
        assert_eq!(entries(&all, &[], &none, "login", 500).len(), 20);
    }

    #[test]
    fn questions_and_new_keep_their_places_in_a_full_answer() {
        let mut all = many(10);
        all.push(waiting("w", "login", 1));
        let found = ask(&all, "login");
        assert_eq!(found.len(), 6);
        assert_eq!(found[5].kind, "questions");
        let found = ask(&all, "agent login");
        assert_eq!(found.len(), 6);
        assert_eq!(found[0].kind, "new");
        assert_eq!(found[5].kind, "questions");
        let none = LauncherSettings::default();
        assert_eq!(kinds(&entries(&all, &[], &none, "agent login", 1)), ["new"]);
        assert_eq!(kinds(&entries(&all, &[], &none, "agent", 1)), ["new"]);
        assert_eq!(
            kinds(&entries(&all, &[], &none, "agent", 2)),
            ["questions", "new"]
        );
    }

    #[test]
    fn one_letter_finds_nothing() {
        let all = [running("a", "a a", 1)];
        for words in ["", "a", "  a  "] {
            assert!(ask(&all, words).is_empty(), "{words:?}");
        }
        assert_eq!(ids(&ask(&all, "a a")), ["a"]);
    }

    #[test]
    fn the_trigger_alone_lists_three_lines() {
        for words in ["yard", "agent", "  Agent ", "YARD"] {
            let found = ask(&[running("a", "yard agent", 1)], words);
            assert_eq!(kinds(&found), ["questions", "new", "open"], "{words:?}");
            let titles: Vec<&str> = found.iter().map(|e| e.title.as_str()).collect();
            assert_eq!(titles, ["Questions", "New agent", "Open Switchyard"]);
            assert!(found.iter().all(|e| e.id.is_none() && !e.waiting));
            assert_eq!(found[0].note, "");
        }
        let found = ask(&[waiting("w", "x", 1)], "yard");
        assert_eq!(found[0].note, "1 agent waits");
    }

    #[test]
    fn new_agent_needs_the_trigger() {
        let all = [running("a", "fix the login", 1)];
        assert_eq!(kinds(&ask(&all, "fix the login")), ["agent"]);
        assert!(ask(&all, "nothing here").is_empty());
        assert_eq!(kinds(&ask(&all, "agent login")), ["new", "agent"]);
        // Only the first word is the trigger.
        assert!(ask(&all, "login agent").is_empty());
    }

    #[test]
    fn new_agent_carries_the_text_cleaned() {
        let found = ask(&[], "  agent  Fix the\tlogin\u{1b} page\n ");
        assert_eq!(kinds(&found), ["new"]);
        assert_eq!(found[0].title, "New agent: Fix the login page");
        let long = format!("yard {}", "x".repeat(180));
        assert_eq!(ask(&[], &long)[0].title.chars().count(), 120);
    }

    #[test]
    fn questions_follow_when_a_found_agent_waits() {
        let all = [waiting("w", "login", 1), running("r", "docs", 2)];
        let found = ask(&all, "login");
        assert_eq!(kinds(&found), ["agent", "questions"]);
        assert_eq!(found[1].note, "1 agent waits");
        assert_eq!(kinds(&ask(&all, "docs")), ["agent"]);
        // After the trigger any agent that waits is enough.
        assert_eq!(
            kinds(&ask(&all, "agent docs")),
            ["new", "agent", "questions"]
        );
        assert_eq!(kinds(&ask(&all[1..], "agent docs")), ["new", "agent"]);
    }

    #[test]
    fn names_off_gives_no_agent_and_no_count() {
        let off = LauncherSettings {
            agents: false,
            inbox: false,
        };
        let more = json!({"waiting_reason": "terminal", "branch": "secretbranch",
            "repo_path": "/src/secretproject"});
        let all = [session_of("w", "secretname", "waiting_on_me", 1, more)];
        for limit in [6, 20] {
            for words in ["secretname", "secretbranch", "secretproject"] {
                assert!(entries(&all, &[], &off, words, limit).is_empty());
            }
            let typed = entries(&all, &[], &off, "agent secretname", limit);
            assert_eq!(kinds(&typed), ["new", "questions"]);
            assert_eq!(typed[1].note, "");
            let alone = entries(&all, &[], &off, "yard", limit);
            assert_eq!(kinds(&alone), ["questions", "new", "open"]);
            assert_eq!(alone[0].note, "");
        }
    }

    #[test]
    fn inbox_titles_only_with_their_switch() {
        let mut gone = item("g", "jira", "DO-3", "Login is gone");
        gone.dismissed = true;
        let items = [
            item("github:acme/web#1", "github", "acme/web#1", "Login breaks"),
            gone,
            item("jira:DO-2", "jira", "DO-2", "Something else"),
        ];
        let all = [running("a", "login", 1)];
        let found = entries(&all, &items, &BOTH, "login", 6);
        assert_eq!(kinds(&found), ["agent", "item"]);
        assert_eq!(found[1].id.as_deref(), Some("github:acme/web#1"));
        assert_eq!(found[1].title, "Login breaks");
        assert_eq!(found[1].note, "GitHub");
        // Only the title is searched.
        assert!(entries(&[], &items, &BOTH, "do-2", 6).is_empty());
        assert_eq!(kinds(&ask(&all, "login")), ["agent"]);
        // With names off nothing of the Inbox shows either.
        let only_inbox = LauncherSettings {
            agents: false,
            inbox: true,
        };
        assert!(entries(&all, &items, &only_inbox, "login", 6).is_empty());
        let none = LauncherSettings::default();
        assert!(entries(&all, &items, &none, "breaks", 6).is_empty());
    }

    #[test]
    fn a_removed_agent_is_not_found() {
        // A removed agent is no session of the list any more; freeing its copy is not removing it.
        let freed = json!({"copy_removed_at": "2026-03-04T11:00:00Z"});
        let all = [session_of("a", "login", "done", 1, freed)];
        assert_eq!(ids(&ask(&all, "login")), ["a"]);
        assert!(ask(&[], "login").is_empty());
    }

    #[test]
    fn nothing_of_a_question_is_in_any_entry() {
        let more = json!({
            "waiting_reason": "terminal",
            "source_item_id": "jira:DO-1",
            "path": format!("/w/{MARKER}"),
            "repo_path": format!("/home/{MARKER}/webshop"),
            "tmux_target": MARKER,
            "failure_reason": MARKER,
            "last_message": MARKER,
            "question": {"id": "q", "kind": "permission", "title": MARKER, "text": MARKER,
                "detail": MARKER, "yes_no": true, "position": 1, "count": 1,
                "asked_at": "2026-03-04T10:00:00Z"},
        });
        let all = [session_of("a", "login", "waiting_on_me", 1, more)];
        assert!(all[0].question.is_some());
        let mut linked = item("jira:DO-1", "jira", "DO-1", "login");
        linked.body = MARKER.into();
        linked.url = format!("https://x.example/{MARKER}");
        linked.changes = vec![MARKER.into()];
        linked.status = MARKER.into();
        for words in ["login", "agent login", "yard"] {
            let found = entries(&all, std::slice::from_ref(&linked), &BOTH, words, 20);
            assert!(!found.is_empty(), "{words}");
            let whole = serde_json::to_string(&LauncherEntries { entries: found }).unwrap();
            assert!(!whole.contains(MARKER), "{whole}");
        }
        assert!(entries(&all, &[linked], &BOTH, MARKER, 20).is_empty());
    }

    #[test]
    fn a_long_name_is_cut_at_120() {
        let name = format!("long\n\u{7}{}", "é".repeat(300));
        let all = [running("a", &name, 1)];
        let items = [item("i", "slack", "C:1", &name)];
        let found = entries(&all, &items, &BOTH, "long", 6);
        assert_eq!(found.len(), 2);
        for entry in found {
            assert_eq!(entry.title.chars().count(), 120);
            assert!(entry.title.starts_with("long é"), "{}", entry.title);
            assert!(!entry.note.chars().any(char::is_control));
        }
    }
}
