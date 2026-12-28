//! Starting several agents (docs/api.md, "Starting several agents"): which tickets are picked, one
//! line per ticket with what its agent gets, and what became of each. No GTK and no I/O.

use crate::agent_kinds::{self, Defaults, Kind};
use crate::api_types::Template;
use crate::forms::WorkspaceChoice;
use crate::templates::{branch_for_item, folder_after_pick, Fill};
use crate::RpcError;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::*;

/// The tickets picked in the Inbox.
#[derive(Debug, Default)]
pub struct Picks {
    ids: BTreeSet<String>,
    anchor: Option<String>,
}

impl Picks {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    /// The check box and Space: this one only.
    pub fn toggle(&mut self, id: &str) {
        if !self.ids.remove(id) {
            self.ids.insert(id.to_string());
        }
        self.anchor = Some(id.to_string());
    }

    /// Ctrl click. With nothing picked yet, the item on screen counts as picked.
    pub fn ctrl(&mut self, id: &str, current: Option<&str>) {
        if self.ids.is_empty() {
            if let Some(current) = current.filter(|c| *c != id) {
                self.ids.insert(current.to_string());
            }
        }
        self.toggle(id);
    }

    /// Shift click: everything from where the picking started to here.
    pub fn shift(&mut self, id: &str, current: Option<&str>, listed: &[String]) {
        let from = self.anchor.clone().or(current.map(str::to_string));
        let place = |id: &str| listed.iter().position(|l| l == id);
        let (Some(a), Some(b)) = (from.as_deref().and_then(place), place(id)) else {
            return self.toggle(id);
        };
        self.ids.extend(listed[a.min(b)..=a.max(b)].iter().cloned());
        self.anchor = from;
    }

    /// What is not listed any more is not picked any more.
    pub fn prune(&mut self, listed: &[String]) {
        self.ids.retain(|id| listed.contains(id));
    }

    /// In the order of the list.
    pub fn ordered(&self, listed: &[String]) -> Vec<String> {
        listed
            .iter()
            .filter(|id| self.contains(id))
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LineState {
    Waiting,
    Starting,
    Started(String),
    Failed(String),
}

/// What the owner chose for one line; None follows the template and the defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choices {
    pub repo: Option<String>,
    pub agent: Option<Kind>,
    pub host: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub item: SourceItem,
    pub choices: Choices,
    pub left_out: bool,
    pub state: LineState,
    /// An agent that failed after it was made: "Try again" starts that one again.
    pub retry: Option<String>,
    suggested: Option<String>,
    asked: bool,
    answered: bool,
    /// The agents this ticket had when the start was sent.
    before: Vec<String>,
    /// What was sent, shown while it starts and after.
    sent: Option<LineView>,
}

impl Line {
    /// The agent of this line; one that failed after it was made is started again, not anew.
    fn became(&mut self, session: &Session) {
        if session.state == SessionState::Failed {
            self.retry = Some(session.id.clone());
            let reason = session.failure_reason.clone();
            self.state = LineState::Failed(reason.unwrap_or_else(|| "It did not start.".into()));
        } else {
            self.state = LineState::Started(session.id.clone());
        }
    }
}

/// What an agent of a line gets, and what the sheet shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct LineView {
    pub repo: String,
    pub agent: Kind,
    pub host: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub item: String,
    pub retry: Option<String>,
    pub request: CreateSession,
    /// The kind of `request`, which the request itself may not be able to name.
    pub agent: Kind,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub lines: Vec<Line>,
    /// The saved template for all lines.
    pub template: Option<Template>,
    /// What is typed into the blanks, also of a template chosen before.
    pub values: BTreeMap<String, String>,
    /// Where all the agents work; a template sets it, the owner changes it after.
    pub place: WorkspaceChoice,
    /// The folder of "Existing folder", which all the agents share.
    pub folder: String,
    /// The folder the template put there: not the owner's typing, and gone with the template.
    folder_from_template: Option<String>,
    settings: Settings,
    repos: Vec<RepoConfig>,
    /// The default agents `settings` and `repos` cannot name.
    pub defaults: Defaults,
}

/// How many repositories are asked for at once.
const ASKS: usize = 2;

impl Plan {
    pub fn new(items: Vec<SourceItem>, settings: Settings, repos: Vec<RepoConfig>) -> Plan {
        let lines = items
            .into_iter()
            .map(|item| Line {
                left_out: item.session_id.is_some(),
                item,
                choices: Choices::default(),
                state: LineState::Waiting,
                retry: None,
                suggested: None,
                asked: false,
                answered: false,
                before: vec![],
                sent: None,
            })
            .collect();
        Plan {
            lines,
            template: None,
            values: BTreeMap::new(),
            place: WorkspaceChoice::RepoWorktree,
            folder: String::new(),
            folder_from_template: None,
            settings,
            repos,
            defaults: Defaults::default(),
        }
    }

    /// The template for all: its place is the place now.
    pub fn choose_template(&mut self, template: Option<Template>) {
        if let Some(t) = &template {
            self.place = t.workspace.into();
        }
        let (folder, from) = folder_after_pick(
            &self.folder,
            self.folder_from_template.as_deref(),
            template.as_ref(),
        );
        self.folder = folder;
        self.folder_from_template = from;
        self.template = template;
    }

    /// The folder the owner typed or chose with a file dialog: it is theirs from now on, even when it is
    /// the folder a template named, and no later template takes it away.
    pub fn set_folder(&mut self, folder: String) {
        self.folder = folder;
        self.folder_from_template = None;
    }

    pub fn fill(&self, at: usize) -> Option<Fill> {
        let template = self.template.as_ref()?;
        let mut fill = Fill::new(template, Some(&self.lines[at].item), None);
        fill.values = self.values.clone();
        Some(fill)
    }

    /// The blanks some line still needs from the owner.
    pub fn blanks(&self) -> Vec<String> {
        let mut all: Vec<String> = vec![];
        for at in (0..self.lines.len()).filter(|at| self.will_start(*at)) {
            for blank in self.fill(at).map(|f| f.blanks()).unwrap_or_default() {
                if !all.contains(&blank) {
                    all.push(blank);
                }
            }
        }
        all
    }

    pub fn view(&self, at: usize) -> LineView {
        let line = &self.lines[at];
        if matches!(line.state, LineState::Starting | LineState::Started(_)) {
            if let Some(sent) = &line.sent {
                return sent.clone();
            }
        }
        let template = self.template.as_ref();
        let fixed = self.fixed_repo();
        let repo = line
            .choices
            .repo
            .clone()
            .or(fixed)
            .or_else(|| line.suggested.clone())
            .or_else(|| self.repos.first().map(|r| r.path.clone()))
            .unwrap_or_default();
        let agent = line
            .choices
            .agent
            .or(template.and_then(|t| t.agent))
            .or_else(|| {
                // The kind of a repository that is not used does not count.
                let known = self.repos.iter().find(|r| r.path == repo);
                known
                    .filter(|_| self.place == WorkspaceChoice::RepoWorktree)
                    .map(|r| self.defaults.of_repo(r))
            })
            .unwrap_or_else(|| self.defaults.of_settings(&self.settings));
        let host = line
            .choices
            .host
            .clone()
            .or_else(|| template.and_then(|t| t.host.clone()))
            .unwrap_or_else(|| LOCAL_HOST.to_string());
        let branch = line.choices.branch.clone().unwrap_or_else(|| {
            let patterned = self.fill(at).and_then(|f| f.branch());
            patterned.unwrap_or_else(|| branch_for_item(&line.item))
        });
        LineView {
            repo,
            agent,
            host,
            branch,
        }
    }

    /// The repository a template of worktrees names for all.
    fn fixed_repo(&self) -> Option<String> {
        let template = self.template.as_ref();
        template
            .filter(|t| t.workspace == WorkspaceKind::Worktree)
            .and_then(|t| t.repo_path.clone())
            .filter(|p| !p.is_empty())
    }

    pub fn needs_folder(&self) -> bool {
        self.place == WorkspaceChoice::ExistingFolder
    }

    /// How many agents "Start" makes now.
    pub fn count(&self) -> usize {
        (0..self.lines.len())
            .filter(|at| self.will_start(*at))
            .count()
    }

    /// Why "Start" cannot be pressed.
    pub fn missing(&self) -> Option<String> {
        if self.count() == 0 {
            let starting = self.lines.iter().any(|l| l.state == LineState::Starting);
            return (!starting).then(|| "No ticket to start.".to_string());
        }
        let worktree = self.place == WorkspaceChoice::RepoWorktree;
        for at in (0..self.lines.len()).filter(|at| self.will_start(*at)) {
            if let Some(fill) = self.fill(at).filter(|f| !f.is_complete()) {
                let filled = fill.filled();
                let empty = fill.blanks().into_iter().find(|b| !filled.contains_key(b));
                return empty.map(|b| format!("Fill in {{{b}}}."));
            }
            let new = self.lines[at].retry.is_none();
            if worktree && new && self.view(at).repo.is_empty() {
                return Some("Choose a repository for every ticket.".to_string());
            }
        }
        (self.needs_folder() && self.folder.trim().is_empty())
            .then(|| "Choose the folder the agents work in.".to_string())
    }

    pub fn started_any(&self) -> bool {
        self.lines.iter().any(|l| l.state != LineState::Waiting)
    }

    /// The items to ask Core a repository for, now.
    pub fn next_asks(&mut self) -> Vec<String> {
        // Only a worktree needs a repository, and one the template names is not asked for.
        let needed = self.place == WorkspaceChoice::RepoWorktree && self.fixed_repo().is_none();
        let pending = self.lines.iter().filter(|l| l.asked && !l.answered).count();
        let mut asks = vec![];
        if !needed {
            return asks;
        }
        for line in &mut self.lines {
            if pending + asks.len() >= ASKS {
                break;
            }
            let waits = line.state == LineState::Waiting && !line.left_out;
            if waits && !line.asked && line.choices.repo.is_none() {
                line.asked = true;
                asks.push(line.item.id.clone());
            }
        }
        asks
    }

    pub fn suggested(&mut self, item: &str, repo: Option<String>) {
        if let Some(line) = self.line(item) {
            line.answered = true;
            // After the start the line shows what was sent.
            if line.state == LineState::Waiting {
                line.suggested = repo;
            }
        }
    }

    /// What to send. `sessions`: the agents there are, to tell a new one later.
    pub fn launch(&mut self, sessions: &[Session]) -> Vec<Work> {
        self.launch_where(sessions, |_| true)
    }

    /// "Try again" of one line.
    pub fn launch_one(&mut self, item: &str, sessions: &[Session]) -> Vec<Work> {
        self.launch_where(sessions, |id| id == item)
    }

    fn launch_where(&mut self, sessions: &[Session], wanted: impl Fn(&str) -> bool) -> Vec<Work> {
        let mut work = vec![];
        for at in 0..self.lines.len() {
            if !self.will_start(at) || !wanted(&self.lines[at].item.id) {
                continue;
            }
            let view = self.view(at);
            let fill = self.fill(at);
            let template = self.template.as_ref();
            let line = &self.lines[at];
            let item = &line.item;
            let name = match item.source {
                SourceKind::Slack | SourceKind::Aws => item.title.clone(),
                _ => format!("{} {}", crate::viewmodel::readable_id(item), item.title),
            };
            let request = CreateSession {
                attachments: Vec::new(),
                bundles: Vec::new(),
                name: Some(name),
                workspace: self.place.request(
                    &view.repo,
                    &view.branch,
                    template
                        .and_then(|t| t.base_branch.as_deref())
                        .unwrap_or(""),
                    &self.folder,
                ),
                source_item_id: Some(item.id.clone()),
                agent: view.agent.shared(),
                host: Some(view.host.clone()),
                first_prompt: fill.map(|f| f.message()).filter(|m| !m.trim().is_empty()),
                remote_control: template
                    .and_then(|t| t.remote_control)
                    .filter(|_| agent_kinds::can(view.agent, "remote_control")),
            };
            work.push(Work {
                item: item.id.clone(),
                retry: line.retry.clone(),
                request,
                agent: view.agent,
            });
        }
        let worktree = self.place == WorkspaceChoice::RepoWorktree;
        for w in &work {
            let at = self.lines.iter().position(|l| l.item.id == w.item);
            let shown = at.map(|at| self.view(at));
            let before = sessions
                .iter()
                .filter(|s| s.source_item_id.as_deref() == Some(w.item.as_str()))
                .map(|s| s.id.clone())
                .collect();
            if let Some(line) = self.line(&w.item) {
                // What was sent is what the line shows from now on. Outside a worktree no repository was
                // sent, so none is kept for the line either.
                line.sent = shown.map(|mut v| {
                    if !worktree {
                        v.repo.clear();
                        v.branch.clear();
                    }
                    v
                });
                line.state = LineState::Starting;
                line.before = before;
            }
        }
        work
    }

    pub fn answered(&mut self, item: &str, result: Result<&Session, &RpcError>) {
        let Some(line) = self.line(item) else {
            return;
        };
        match result {
            Ok(session) => line.became(session),
            Err(RpcError::Disconnected | RpcError::TimedOut) => line.state = LineState::Failed(
                "Not sure whether it started. \u{201c}Try again\u{201d} looks for the agent first."
                    .to_string(),
            ),
            Err(e) => line.state = LineState::Failed(e.user_message()),
        }
    }

    /// Takes over an agent that appeared for a line although its start was not confirmed.
    pub fn settle(&mut self, sessions: &[Session]) -> Vec<(String, String)> {
        let mut taken = vec![];
        for line in &mut self.lines {
            let unsure = matches!(line.state, LineState::Failed(_)) && line.retry.is_none();
            let new = sessions.iter().find(|s| {
                s.source_item_id.as_deref() == Some(line.item.id.as_str())
                    && !line.before.contains(&s.id)
            });
            if let Some(session) = new.filter(|_| unsure) {
                line.became(session);
                taken.push((line.item.id.clone(), session.id.clone()));
            }
        }
        taken
    }

    /// Core answers a start at once and sets the agent up afterwards: a line goes on following
    /// its agent. True: a line says something else now.
    pub fn follow(&mut self, sessions: &[Session]) -> bool {
        let mut changed = false;
        for line in &mut self.lines {
            let (id, failed) = match (&line.state, &line.retry) {
                (LineState::Started(id), _) => (id, false),
                (LineState::Failed(_), Some(id)) => (id, true),
                _ => continue,
            };
            let session = sessions.iter().find(|s| &s.id == id);
            if let Some(s) = session.filter(|s| (s.state == SessionState::Failed) != failed) {
                line.became(s);
                changed = true;
            }
        }
        changed
    }

    fn will_start(&self, at: usize) -> bool {
        let line = &self.lines[at];
        !line.left_out && matches!(line.state, LineState::Waiting | LineState::Failed(_))
    }

    fn line(&mut self, item: &str) -> Option<&mut Line> {
        self.lines.iter_mut().find(|l| l.item.id == item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::blank_template;
    use crate::testing::sample_data;

    fn tickets() -> Vec<SourceItem> {
        let data = sample_data();
        ["item-do-4710", "item-gh-231", "item-gh-240"]
            .iter()
            .map(|id| data.inbox.iter().find(|i| &i.id == id).unwrap().clone())
            .collect()
    }

    fn repo(path: &str) -> RepoConfig {
        RepoConfig {
            path: path.into(),
            default_base_branch: "main".into(),
            default_agent: AgentKind::Claude,
            worktree_root: format!("{path}-worktrees"),
        }
    }

    fn plan() -> Plan {
        let mut items = tickets();
        for item in &mut items {
            item.session_id = None;
        }
        Plan::new(items, Settings::default(), vec![repo("/code/first")])
    }

    fn session(id: &str, item: &str, state: SessionState) -> Session {
        let mut session = sample_data().sessions[0].clone();
        session.id = id.into();
        session.source_item_id = Some(item.into());
        session.state = state;
        session.failure_reason = (state == SessionState::Failed).then(|| "no tmux".into());
        session
    }

    fn template(prompt: &str) -> Template {
        Template {
            id: "t".into(),
            name: "T".into(),
            first_prompt: prompt.into(),
            ..blank_template()
        }
    }

    #[test]
    fn ctrl_and_shift_pick_like_a_list_does() {
        let listed: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let mut picks = Picks::default();
        picks.ctrl("c", Some("a"));
        assert_eq!(picks.ordered(&listed), ["a", "c"]);
        picks.ctrl("a", Some("a"));
        assert_eq!(picks.ordered(&listed), ["c"]);
        picks.clear();
        picks.shift("d", Some("b"), &listed);
        assert_eq!(picks.ordered(&listed), ["b", "c", "d"]);
        picks.clear();
        picks.toggle("b");
        assert_eq!(picks.len(), 1);
        picks.prune(&listed[2..]);
        assert!(picks.is_empty());
    }

    #[test]
    fn typed_words_fill_only_what_a_ticket_does_not_say_and_tickets_stay_apart() {
        let mut plan = plan();
        plan.template = Some(template("{ticket} {area}"));
        assert_eq!(plan.blanks(), ["area"]);
        assert!(plan.missing().unwrap().contains("area"));
        plan.values.insert("area".into(), "dns".into());
        plan.values.insert("ticket".into(), "OTHER".into());
        assert_eq!(plan.missing(), None);
        let sent = plan.launch(&[]);
        let messages: Vec<_> = sent
            .iter()
            .map(|w| w.request.first_prompt.clone().unwrap())
            .collect();
        assert_eq!(messages[0], "DO-4710 dns");
        assert!(messages[1].ends_with("#231 dns"), "{messages:?}");
    }

    #[test]
    fn a_choice_wins_over_the_template_and_the_template_over_a_suggestion() {
        let mut plan = plan();
        assert_eq!(plan.view(0).repo, "/code/first");
        assert!(plan.view(0).branch.starts_with("DO-4710-"));
        assert_eq!(plan.next_asks(), ["item-do-4710", "item-gh-231"]);
        assert!(plan.next_asks().is_empty(), "two at a time");
        plan.suggested("item-do-4710", Some("/code/suggested".into()));
        assert_eq!(plan.next_asks(), ["item-gh-240"]);
        assert_eq!(plan.view(0).repo, "/code/suggested");
        let mut t = template("x");
        t.repo_path = Some("/code/template".into());
        t.agent = Some(Kind::CODEX);
        t.host = Some("gone".into());
        plan.template = Some(t);
        assert_eq!(plan.view(0).repo, "/code/template");
        assert_eq!(plan.view(0).host, "gone");
        plan.lines[0].choices.repo = Some("/code/mine".into());
        plan.lines[0].choices.agent = Some(Kind::CLAUDE);
        assert_eq!(plan.view(0).repo, "/code/mine");
        assert_eq!(plan.view(0).agent, Kind::CLAUDE);
        assert_eq!(plan.view(1).agent, Kind::CODEX);
        // What is shown is what is sent; a late answer changes nothing.
        let sent = plan.launch(&[]);
        plan.suggested("item-gh-231", Some("/code/late".into()));
        assert_eq!(plan.view(1).repo, "/code/template");
        assert_eq!(sent[0].request.host.as_deref(), Some("gone"));
    }

    #[test]
    fn a_ticket_with_an_agent_is_left_out_unless_chosen() {
        let mut items = tickets();
        items[0].session_id = Some("s-1".into());
        items[1].session_id = None;
        items[2].session_id = None;
        let mut plan = Plan::new(items, Settings::default(), vec![repo("/r")]);
        assert!(plan.lines[0].left_out);
        assert_eq!(plan.count(), 2);
        plan.lines[0].left_out = false;
        assert_eq!(plan.launch(&[]).len(), 3);
    }

    #[test]
    fn a_failed_line_is_sent_again_and_a_started_one_is_not() {
        let mut plan = plan();
        assert_eq!(plan.launch(&[]).len(), 3);
        assert!(plan.launch(&[]).is_empty(), "nothing twice");
        plan.answered(
            "item-do-4710",
            Ok(&session("a", "item-do-4710", SessionState::Preparing)),
        );
        plan.answered(
            "item-gh-231",
            Ok(&session("b", "item-gh-231", SessionState::Failed)),
        );
        plan.answered(
            "item-gh-240",
            Err(&RpcError::Rpc {
                code: -32000,
                message: "no worktree".into(),
            }),
        );
        assert_eq!(plan.lines[0].state, LineState::Started("a".into()));
        assert_eq!(plan.lines[1].state, LineState::Failed("no tmux".into()));
        assert!(matches!(&plan.lines[2].state, LineState::Failed(m) if m.contains("no worktree")));
        let one = plan.clone().launch_one("item-gh-240", &[]);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].item, "item-gh-240");
        let again = plan.launch(&[]);
        assert_eq!(again.len(), 2);
        assert_eq!(again[0].retry.as_deref(), Some("b"));
        assert_eq!(again[1].retry, None);
    }

    #[test]
    fn an_agent_that_appeared_meanwhile_is_taken_instead_of_a_second_one() {
        let mut plan = plan();
        let old = session("old", "item-do-4710", SessionState::Done);
        plan.launch(std::slice::from_ref(&old));
        plan.answered("item-do-4710", Err(&RpcError::Disconnected));
        assert!(matches!(&plan.lines[0].state, LineState::Failed(m) if m.contains("Not sure")));
        assert!(plan.settle(std::slice::from_ref(&old)).is_empty());
        let new = session("new", "item-do-4710", SessionState::Running);
        assert_eq!(
            plan.settle(&[old, new]),
            [("item-do-4710".to_string(), "new".to_string())]
        );
        assert_eq!(plan.lines[0].state, LineState::Started("new".into()));
    }

    #[test]
    fn nothing_is_missing_while_the_lines_are_starting() {
        let mut plan = plan();
        plan.launch(&[]);
        assert_eq!(plan.missing(), None);
    }

    #[test]
    fn a_line_follows_its_agent_after_the_start_was_answered() {
        let mut plan = plan();
        plan.launch(&[]);
        let made = session("a", "item-do-4710", SessionState::Preparing);
        plan.answered("item-do-4710", Ok(&made));
        assert!(!plan.follow(std::slice::from_ref(&made)));
        let failed = session("a", "item-do-4710", SessionState::Failed);
        assert!(plan.follow(std::slice::from_ref(&failed)));
        assert_eq!(plan.lines[0].state, LineState::Failed("no tmux".into()));
        assert_eq!(plan.lines[0].retry.as_deref(), Some("a"));
        assert!(
            plan.follow(std::slice::from_ref(&made)),
            "retried elsewhere"
        );
        assert_eq!(plan.lines[0].state, LineState::Started("a".into()));
    }

    #[test]
    fn a_folder_template_without_a_folder_waits_for_one() {
        let mut plan = plan();
        let mut t = template("x");
        t.workspace = WorkspaceKind::Folder;
        plan.choose_template(Some(t));
        assert!(plan.needs_folder());
        assert!(plan.missing().unwrap().contains("folder"));
        plan.folder = "/srv/x".into();
        assert_eq!(
            plan.launch(&[])[0].request.workspace,
            WorkspaceRequest::Folder {
                path: "/srv/x".into()
            }
        );
    }

    #[test]
    fn a_folder_template_that_names_one_brings_it() {
        let mut plan = plan();
        let mut t = template("x");
        t.workspace = WorkspaceKind::Folder;
        t.repo_path = Some("/srv/named".into());
        plan.choose_template(Some(t));
        assert_eq!(plan.missing(), None);
        assert_eq!(
            plan.launch(&[])[0].request.workspace,
            WorkspaceRequest::Folder {
                path: "/srv/named".into()
            }
        );
    }

    #[test]
    fn a_scratch_folder_needs_no_repository_and_every_item_stays_linked() {
        // No repository is known, and none is asked for.
        let mut items = tickets();
        for item in &mut items {
            item.session_id = None;
        }
        let mut plan = Plan::new(items, Settings::default(), vec![]);
        assert!(plan.missing().unwrap().contains("repository"));
        plan.place = WorkspaceChoice::EmptyScratch;
        assert_eq!(plan.missing(), None);
        assert!(plan.next_asks().is_empty(), "nothing to suggest");
        let sent = plan.launch(&[]);
        assert_eq!(sent.len(), 3);
        for work in &sent {
            assert_eq!(work.request.workspace, WorkspaceRequest::Scratch);
            assert_eq!(
                work.request.source_item_id.as_deref(),
                Some(work.item.as_str())
            );
        }
    }

    #[test]
    fn an_existing_folder_is_one_for_all_and_blocks_until_it_is_chosen() {
        let mut plan = plan();
        plan.place = WorkspaceChoice::ExistingFolder;
        assert!(plan.missing().unwrap().contains("folder"));
        plan.folder = " /srv/shared ".into();
        assert_eq!(plan.missing(), None);
        let sent = plan.launch(&[]);
        let folder = WorkspaceRequest::Folder {
            path: "/srv/shared".into(),
        };
        assert!(sent.iter().all(|w| w.request.workspace == folder));
    }

    #[test]
    fn the_owner_can_leave_the_place_of_a_template_and_what_was_typed_stays() {
        let mut plan = plan();
        let mut t = template("x");
        t.workspace = WorkspaceKind::Scratch;
        plan.choose_template(Some(t));
        assert_eq!(plan.place, WorkspaceChoice::EmptyScratch);
        plan.lines[0].choices.repo = Some("/code/mine".into());
        plan.place = WorkspaceChoice::RepoWorktree;
        let sent = plan.launch(&[]);
        assert!(matches!(
            &sent[0].request.workspace,
            WorkspaceRequest::Worktree { repo_path, .. } if repo_path == "/code/mine"
        ));
        // A repository chosen for a line, then another place: the repository is not sent.
        let mut again = self::plan();
        again.lines[0].choices.repo = Some("/code/mine".into());
        again.place = WorkspaceChoice::EmptyScratch;
        assert_eq!(
            again.launch(&[])[0].request.workspace,
            WorkspaceRequest::Scratch
        );
    }

    #[test]
    fn a_folder_template_does_not_stand_for_the_repository_and_chosen_ones_stay() {
        let mut plan = plan();
        plan.lines[1].choices.repo = Some("/code/mine".into());
        let mut t = template("x");
        t.workspace = WorkspaceKind::Folder;
        t.repo_path = Some("/srv/named".into());
        plan.choose_template(Some(t));
        plan.place = WorkspaceChoice::RepoWorktree;
        assert_eq!(
            plan.view(0).repo,
            "/code/first",
            "not the folder of the template"
        );
        assert_eq!(plan.view(1).repo, "/code/mine");
        let sent = plan.launch(&[]);
        assert!(matches!(&sent[0].request.workspace,
            WorkspaceRequest::Worktree { repo_path, .. } if repo_path == "/code/first"));
    }

    #[test]
    fn another_place_and_back_neither_ends_the_suggestions_nor_asks_again() {
        let mut plan = plan();
        assert_eq!(plan.next_asks().len(), 2);
        plan.suggested("item-do-4710", Some("/code/suggested".into()));
        plan.place = WorkspaceChoice::EmptyScratch;
        assert!(plan.next_asks().is_empty());
        plan.place = WorkspaceChoice::RepoWorktree;
        // The one still waiting for its answer is not asked twice; the third goes on being asked.
        assert_eq!(plan.next_asks(), ["item-gh-240"]);
        assert!(plan.next_asks().is_empty());
        assert_eq!(plan.view(0).repo, "/code/suggested");
    }

    #[test]
    fn the_folder_of_a_template_goes_when_another_names_none_and_a_typed_one_stays() {
        let mut plan = plan();
        let mut named = template("x");
        named.workspace = WorkspaceKind::Folder;
        named.repo_path = Some("/srv/named".into());
        let mut unnamed = template("y");
        unnamed.workspace = WorkspaceKind::Folder;
        plan.choose_template(Some(named.clone()));
        assert_eq!(plan.folder, "/srv/named");
        plan.choose_template(Some(unnamed.clone()));
        assert_eq!(plan.folder, "");
        assert!(plan.missing().unwrap().contains("folder"));
        plan.folder = "/mine".into();
        plan.choose_template(Some(named));
        plan.folder = "/typed over it".into();
        plan.choose_template(Some(unnamed));
        assert_eq!(plan.folder, "/typed over it");
    }

    #[test]
    fn a_folder_the_owner_chose_stays_even_when_it_is_the_one_a_template_named() {
        let mut plan = plan();
        let mut named = template("x");
        named.workspace = WorkspaceKind::Folder;
        named.repo_path = Some("/srv/named".into());
        let mut unnamed = template("y");
        unnamed.workspace = WorkspaceKind::Folder;
        plan.choose_template(Some(named));
        // The same folder, chosen with the file dialog: it is the owner's now.
        plan.set_folder("/srv/named".into());
        plan.choose_template(Some(unnamed));
        assert_eq!(plan.folder, "/srv/named");
    }

    #[test]
    fn a_start_outside_a_worktree_keeps_no_repository_for_the_line_even_when_it_fails() {
        let mut plan = plan();
        plan.place = WorkspaceChoice::EmptyScratch;
        let item = plan.lines[0].item.id.clone();
        plan.launch(&[]);
        assert_eq!(plan.view(0).repo, "", "what the line shows while it starts");
        plan.answered(
            &item,
            Err(&RpcError::Rpc {
                code: -1,
                message: "no".into(),
            }),
        );
        assert!(plan.lines[0].choices.repo.is_none());
        // Back to a worktree, the line is asked about like any other: nothing was kept from the failure.
        plan.place = WorkspaceChoice::RepoWorktree;
        assert_eq!(plan.view(0).repo, "/code/first");
        assert!(plan.lines[0].suggested.is_none());
    }

    #[test]
    fn an_unused_repository_gives_a_folder_or_scratch_agent_no_kind_and_a_picked_kind_stays() {
        let mut plan = plan();
        plan.defaults = Defaults::default();
        let mut by_repo = repo("/code/first");
        by_repo.default_agent = AgentKind::Codex;
        plan.repos = vec![by_repo];
        assert_eq!(
            plan.view(0).agent,
            Kind::CODEX,
            "a worktree of that repository"
        );
        plan.place = WorkspaceChoice::EmptyScratch;
        assert_eq!(
            plan.view(0).agent,
            Kind::CLAUDE,
            "the default of the settings"
        );
        plan.lines[0].choices.agent = Some(Kind::CODEX);
        assert_eq!(plan.view(0).agent, Kind::CODEX);
    }
}
