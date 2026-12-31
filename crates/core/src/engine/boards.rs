//! Jira boards (`boards.*`): the chosen boards as they were last read, and the sending of a ticket
//! from one to an agent. Each step of a send is stored before it is done, so that a stop of Core
//! at any point leaves either an agent or a sentence that says what happened.

use super::connectors::jira_lacks;
use super::inbox::{failure_words, OPEN_LIMIT};
use super::*;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use switchyard_intake::jira::JiraSource;
use switchyard_intake::jira_boards::{
    move_to_progress, sorted_into, way_to, BoardTickets, Column, Progress, Status, Ticket, Way,
};
use switchyard_intake::{IntakeError, Token};
use switchyard_proto::{
    AvailableBoards, BoardColumn, BoardInfo, BoardKey, BoardSend, BoardStatus, BoardTicket,
    BoardView, BoardsAvailable, CreateSession, JiraBoardChoice, MoveTicket, SendState, SendStep,
    SendTicket, SourceKind, SuggestConfidence, SuggestMethod, TicketMoved, WorkspaceRequest,
    WorkspaceSuggestion, PROBLEM_CHOOSE_IN_PROGRESS,
};
use switchyard_secrets::Secret;
use switchyard_store::StoredSend;
use switchyard_workspace::{expand_tilde, git};

const AGENTS_OPEN_WITH_YARD: &str =
    "An agent opens agents with `yard new`, not from a board. Only the owner sends a ticket.";
const ONLY_THE_OWNER_MOVES: &str = "Only the owner moves a ticket on a board.";
const MOVE_UNCLEAR: &str =
    "Jira did not answer in time. Look where the ticket is before you move it again.";
/// How long an app waits for the move of a ticket to another column.
const OWN_MOVE_LIMIT: Duration = Duration::from_secs(25);
/// Jira's boards show a move a moment after it was made.
const SHOWN_AFTER: Duration = Duration::from_secs(2);
const ASKS_FOR_FIELDS: &str =
    "Jira asks for more to move this ticket. Move it in Jira, then press Retry.";
/// A board that was read longer ago than this is read again when it is looked at.
const STALE: chrono::TimeDelta = chrono::TimeDelta::seconds(30);
/// How long the move of one ticket may take, all its questions together.
const MOVE_LIMIT: Duration = Duration::from_secs(60);
/// How often the agents of sent tickets are looked at.
const FOLLOW: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Boards {
    /// Held while it is decided what becomes of a ticket, one lock for each.
    deciding: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The tickets that a task is busy with.
    working: Mutex<HashSet<String>>,
    reads: Mutex<HashMap<u64, Read>>,
    /// One read of a board at a time.
    reading: Mutex<HashMap<u64, Arc<tokio::sync::Mutex<()>>>>,
}

/// A board as it was last read, kept in memory only.
#[derive(Clone, Default)]
struct Read {
    /// The Jira and login it was read with; another one has other boards under the same number.
    login: String,
    /// The account of that login, once Jira said it.
    me: Option<String>,
    kind: String,
    columns: Vec<Column>,
    tickets: Option<BoardTickets>,
    read_at: Option<DateTime<Utc>>,
    tried_at: Option<DateTime<Utc>>,
    problem: Option<String>,
}

/// The claim of a task on a ticket, given up when the task ends however it ends.
struct Working {
    engine: Arc<Engine>,
    key: String,
}

impl Drop for Working {
    fn drop(&mut self) {
        self.engine.boards.working.lock().unwrap().remove(&self.key);
    }
}

/// What the session of a send says about it.
enum Now {
    Keep,
    Changed,
    /// Its agent started, or is over: nothing of the ticket is on its way.
    Over,
}

fn item_id(key: &str) -> String {
    format!("jira:{key}")
}

fn login_of(settings: &Settings) -> String {
    format!("{} {}", settings.jira_base_url, settings.jira_email)
}

/// The site and the project of a ticket, as a chosen repository is kept for them.
fn project_of(settings: &Settings, key: &str) -> Option<(String, String)> {
    let site = settings.jira_base_url.trim().trim_end_matches('/');
    let (project, _) = key.rsplit_once('-')?;
    Some((site.to_lowercase(), project.to_uppercase()))
}

/// The answer for a ticket that has an agent: the app opens it.
fn has_agent(key: &str, session: &Session) -> BoardSend {
    BoardSend {
        key: key.into(),
        title: session.name.clone(),
        step: SendStep::Start,
        state: SendState::Started,
        problem: None,
        session_id: Some(session.id.clone()),
        suggestion: None,
    }
}

fn fail(stored: &mut StoredSend, words: impl Into<String>) {
    stored.send.state = SendState::Failed;
    stored.send.problem = Some(words.into());
}

impl Engine {
    // ---- the boards ----

    fn chosen_board(&self, id: u64) -> Option<JiraBoardChoice> {
        let boards = self.settings().jira_boards;
        boards.into_iter().find(|board| board.id == id)
    }

    /// Jira with the login of the Inbox. What fails here never marks the connector: a token may
    /// lack the right to read boards while the Inbox works.
    pub(super) async fn boards_jira(&self) -> Result<(JiraSource, Secret), String> {
        let settings = self.settings();
        if let Some(lacks) = jira_lacks(&settings) {
            return Err(format!("Jira: {lacks}"));
        }
        let secret = self.source_token(SourceKind::Jira).await?;
        let source = JiraSource::new(
            self.http.clone(),
            &settings.jira_base_url,
            &settings.jira_email,
            Token::new(secret.expose()),
            &settings.jira_jql,
        )
        .map_err(|e| format!("Jira: {e}"))?;
        Ok((source, secret))
    }

    pub(super) async fn boards_available(&self, p: AvailableBoards) -> ApiResult {
        let (jira, token) = self.boards_jira().await.map_err(conflict)?;
        let (found, more) = jira
            .boards(p.query.as_deref().unwrap_or("").trim())
            .await
            .map_err(|e| conflict(words(&e, &token)))?;
        let boards = found
            .into_iter()
            .filter_map(|board| {
                Some(BoardInfo {
                    id: u64::try_from(board.id).ok()?,
                    name: board.name,
                    kind: board.kind,
                    project: board.project,
                })
            })
            .collect();
        to_value(&BoardsAvailable { boards, more })
    }

    pub(super) async fn boards_statuses(&self, id: u64) -> ApiResult {
        let (jira, token) = self.boards_jira().await.map_err(conflict)?;
        let statuses = jira
            .statuses(id as i64)
            .await
            .map_err(|e| conflict(words(&e, &token)))?;
        let statuses: Vec<BoardStatus> = statuses
            .into_iter()
            .map(|(id, name)| BoardStatus { id, name })
            .collect();
        to_value(&statuses)
    }

    fn read_lock(&self, id: u64) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.boards.reading.lock().unwrap();
        locks.entry(id).or_default().clone()
    }

    /// Reads a chosen board. A failed read keeps the older picture and says why.
    async fn read_board(&self, id: u64) {
        let lock = self.read_lock(id);
        let _one = lock.lock().await;
        self.read_locked(id).await;
    }

    async fn read_locked(&self, id: u64) {
        let login = login_of(&self.settings());
        let known = self.kept_read(id).and_then(|read| read.me);
        let read = async {
            let (jira, token) = self.boards_jira().await?;
            let configuration = jira
                .configuration(id as i64)
                .await
                .map_err(|e| words(&e, &token))?;
            let tickets = jira
                .tickets(id as i64)
                .await
                .map_err(|e| words(&e, &token))?;
            // Only a filter needs it, so a token that may not ask costs the board nothing.
            let me = match known {
                Some(me) => Some(me),
                None => jira.own_account().await.ok(),
            };
            Ok::<_, String>((configuration, tickets, me))
        }
        .await;
        {
            let mut reads = self.boards.reads.lock().unwrap();
            let kept = reads.entry(id).or_default();
            if kept.login != login {
                *kept = Read {
                    login,
                    ..Default::default()
                };
            }
            kept.tried_at = Some(self.now());
            match read {
                Ok((configuration, tickets, me)) => {
                    kept.me = me;
                    kept.kind = configuration.kind;
                    kept.columns = configuration.columns;
                    kept.tickets = Some(tickets);
                    kept.read_at = kept.tried_at;
                    kept.problem = None;
                }
                Err(why) => kept.problem = Some(why),
            }
        }
        self.bus.publish(&Event::BoardsChanged { id });
    }

    fn kept_read(&self, id: u64) -> Option<Read> {
        let login = login_of(&self.settings());
        let reads = self.boards.reads.lock().unwrap();
        reads.get(&id).filter(|read| read.login == login).cloned()
    }

    fn board_view(&self, choice: &JiraBoardChoice) -> Result<BoardView, RpcError> {
        self.boards_follow();
        let read = self.kept_read(choice.id).unwrap_or_default();
        let sessions = self.store.list_sessions().map_err(store_err)?;
        let agent = |key: &str| live_agent_in(&sessions, key).map(|s| s.id.clone());
        let tickets = read.tickets.as_ref();
        let sorted = sorted_into(&read.columns, tickets.map_or(&[], |t| &t.tickets));
        let columns = read
            .columns
            .iter()
            .zip(sorted)
            .map(|(column, tickets)| BoardColumn {
                name: column.name.clone(),
                status_ids: column.status_ids.clone(),
                tickets: tickets
                    .into_iter()
                    .map(|ticket| BoardTicket {
                        session_id: agent(&ticket.key),
                        key: ticket.key,
                        title: ticket.title,
                        url: ticket.url,
                        status: ticket.status,
                        type_label: ticket.type_label,
                        priority: ticket.priority,
                        assignee: ticket.assignee,
                        assignee_id: ticket.assignee_id,
                    })
                    .collect(),
            })
            .collect();
        // What was sent from a board that is no longer chosen shows on the first one: a ticket
        // may be In Progress with nothing but its card to say that it has no agent.
        let chosen = self.settings().jira_boards;
        let first = chosen.first().is_some_and(|board| board.id == choice.id);
        let gone = |id: u64| !chosen.iter().any(|board| board.id == id);
        let sends = self
            .store
            .board_sends()
            .map_err(store_err)?
            .into_iter()
            .filter(|s| s.board_id == choice.id || (first && gone(s.board_id)))
            .filter(|s| s.send.state != SendState::Started)
            .map(|s| s.send)
            .collect();
        Ok(BoardView {
            id: choice.id,
            name: choice.name.clone(),
            kind: read.kind,
            sprint: tickets.and_then(|t| t.sprint.clone()),
            me: read.me.clone(),
            columns,
            sends,
            read_at: read.read_at,
            problem: read.problem,
            more: tickets.is_some_and(|t| t.more),
        })
    }

    /// The boards as they are kept, at once: an app gives up on a slow call. One that was never
    /// read, or long ago, is read behind the answer, and the event brings the apps back.
    pub(super) fn boards_list(&self) -> ApiResult {
        let chosen = self.settings().jira_boards;
        for board in &chosen {
            match self.kept_read(board.id).and_then(|read| read.tried_at) {
                None => self.read_unless_reading(board.id),
                Some(at) if self.now() - at > STALE => self.read_unless_reading(board.id),
                Some(_) => {}
            }
        }
        let views: Result<Vec<_>, _> = chosen.iter().map(|b| self.board_view(b)).collect();
        to_value(&views?)
    }

    pub(super) async fn boards_refresh(&self, id: u64) -> ApiResult {
        let choice = self.chosen_board(id).ok_or_else(|| not_found("board"))?;
        self.read_board(id).await;
        to_value(&self.board_view(&choice)?)
    }

    fn read_unless_reading(&self, id: u64) {
        let Ok(one) = self.read_lock(id).try_lock_owned() else {
            return;
        };
        let engine = self.arc();
        self.boards_spawn(async move {
            let _one = one;
            engine.read_locked(id).await;
        });
    }

    fn read_behind(&self, id: u64) {
        let engine = self.arc();
        self.boards_spawn(async move { engine.read_board(id).await });
    }

    /// A task that ends with Core.
    fn boards_spawn(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|task| !task.is_finished());
        tasks.push(tokio::spawn(task));
    }

    // ---- moving a ticket to another column ----

    pub(super) async fn boards_move(&self, p: MoveTicket) -> ApiResult {
        self.not_an_agent("", ONLY_THE_OWNER_MOVES)?;
        self.chosen_board(p.board_id)
            .ok_or_else(|| not_found("board"))?;
        let _deciding = self.deciding(&p.key).await;
        if self.is_worked_on(&p.key) {
            return Err(conflict(format!("{} is on its way: wait a moment.", p.key)));
        }
        self.ticket_of(p.board_id, &p.key).await?;
        let columns = self.kept_read(p.board_id).unwrap_or_default().columns;
        let column = columns
            .iter()
            .find(|column| p.to.iter().all(|id| column.status_ids.contains(id)))
            .ok_or_else(|| not_found("column of this board"))?;
        let done = tokio::time::timeout(OWN_MOVE_LIMIT, self.move_to_column(&p, &column.name))
            .await
            .unwrap_or_else(|_| Err(MOVE_UNCLEAR.into()));
        // Also after an error: the board then shows where the ticket really is.
        let engine = self.arc();
        self.boards_spawn(async move {
            tokio::time::sleep(SHOWN_AFTER).await;
            engine.read_board(p.board_id).await;
        });
        to_value(&done.map_err(conflict)?)
    }

    async fn move_to_column(&self, p: &MoveTicket, column: &str) -> Result<TicketMoved, String> {
        let (jira, token) = self.boards_jira().await?;
        let said = |e: IntakeError| words(&e, &token);
        let current = jira.status_of(&p.key).await.map_err(said)?;
        let there = match p.to.contains(&current.id) {
            true => current,
            false => {
                let moves = jira.moves(&p.key).await.map_err(said)?;
                match way_to(&moves, &p.to) {
                    Way::Move(one) => {
                        jira.move_ticket(&p.key, &one.id).await.map_err(said)?;
                        one.to
                    }
                    Way::Choose(statuses) => {
                        let status = |s: Status| BoardStatus {
                            id: s.id,
                            name: s.name,
                        };
                        return Ok(TicketMoved {
                            moved: false,
                            choose: statuses.into_iter().map(status).collect(),
                        });
                    }
                    Way::AsksForFields => {
                        return Err(
                            "Jira asks for more to move this ticket. Move it in Jira.".into()
                        )
                    }
                    Way::NoSuchMove => {
                        let from = current.name;
                        return Err(format!("{} cannot go from {from} to {column}.", p.key));
                    }
                }
            }
        };
        self.show_moved(&p.key, &there);
        Ok(TicketMoved {
            moved: true,
            choose: Vec::new(),
        })
    }

    /// Puts the ticket where it stands now on every board that was read.
    fn show_moved(&self, key: &str, status: &Status) {
        let mut shown_on = Vec::new();
        for (id, read) in self.boards.reads.lock().unwrap().iter_mut() {
            let tickets = read.tickets.iter_mut().flat_map(|t| &mut t.tickets);
            for ticket in tickets.filter(|ticket| ticket.key == key) {
                ticket.status_id = status.id.clone();
                ticket.status = status.name.clone();
                ticket.category = status.category.clone();
                shown_on.push(*id);
            }
        }
        for id in shown_on {
            self.bus.publish(&Event::BoardsChanged { id });
        }
        // The Inbox can have the ticket too, and lists none that is over.
        if let Ok(Some(_)) = self.store.get_source_item(&item_id(key)) {
            let status = status.of_an_item();
            let put = self
                .store
                .update_source_item(&item_id(key), |item| status.put_into(item));
            match put {
                Ok(_) => self.publish_unseen(),
                Err(e) => tracing::warn!("the Inbox has the older status of a ticket: {e}"),
            }
        }
    }

    // ---- sending a ticket ----

    fn decision_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.boards.deciding.lock().unwrap();
        locks.entry(key.to_string()).or_default().clone()
    }

    async fn deciding(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.decision_lock(key).lock_owned().await
    }

    fn is_worked_on(&self, key: &str) -> bool {
        self.boards.working.lock().unwrap().contains(key)
    }

    fn claim_ticket(&self, key: &str) -> Working {
        self.boards.working.lock().unwrap().insert(key.into());
        Working {
            engine: self.arc(),
            key: key.into(),
        }
    }

    fn save_send(&self, stored: &StoredSend) -> Result<(), RpcError> {
        self.store.put_board_send(stored).map_err(store_err)?;
        self.bus.publish(&Event::BoardsChanged {
            id: stored.board_id,
        });
        Ok(())
    }

    fn drop_send(&self, board_id: u64, key: &str) -> Result<(), RpcError> {
        self.store.delete_board_send(key).map_err(store_err)?;
        self.bus.publish(&Event::BoardsChanged { id: board_id });
        Ok(())
    }

    /// The agent that has the ticket, from a board or from the Inbox.
    fn agent_of(&self, key: &str) -> Result<Option<Session>, RpcError> {
        let sessions = self.store.list_sessions().map_err(store_err)?;
        Ok(live_agent_in(&sessions, key).cloned())
    }

    /// The ticket as the board shows it, read now when it is not among what was read.
    async fn ticket_of(&self, board: u64, key: &str) -> Result<Ticket, RpcError> {
        let find = || {
            let tickets = self.kept_read(board)?.tickets?;
            tickets.tickets.into_iter().find(|t| t.key == key)
        };
        if let Some(ticket) = find() {
            return Ok(ticket);
        }
        self.read_board(board).await;
        find().ok_or_else(|| {
            let problem = self.kept_read(board).and_then(|read| read.problem);
            problem.map_or_else(|| not_found("ticket of this board"), conflict)
        })
    }

    pub(super) async fn boards_send(&self, p: SendTicket) -> ApiResult {
        self.not_an_agent("", AGENTS_OPEN_WITH_YARD)?;
        self.chosen_board(p.board_id)
            .ok_or_else(|| not_found("board"))?;
        let _deciding = self.deciding(&p.key).await;
        let stored = self.store.board_send(&p.key).map_err(store_err)?;
        if let Some(stored) = stored.as_ref().filter(|_| self.is_worked_on(&p.key)) {
            return to_value(&stored.send);
        }
        if let Some(agent) = self.agent_of(&p.key)? {
            // One that has not started yet may still fail, and the board has to say so.
            if stored.as_ref().is_some_and(|s| {
                s.send.session_id.as_ref() != Some(&agent.id) || agent.agent_started
            }) {
                self.drop_send(p.board_id, &p.key)?;
            }
            return to_value(&has_agent(&p.key, &agent));
        }
        let stored = match stored {
            Some(mut stored) => {
                // Its agent is over: this is a new send, with the choice that comes with it.
                if stored.send.state == SendState::Started {
                    stored.send.step = SendStep::Repository;
                    stored.send.session_id = None;
                    stored.repo_path = None;
                    stored.base_branch = None;
                    stored.branch = None;
                }
                if stored.send.state == SendState::NeedsYou && p.repo_path.is_none() {
                    return to_value(&stored.send);
                }
                stored.board_id = p.board_id;
                let another = p.repo_path.is_some()
                    && (p.repo_path != stored.repo_path || p.base_branch != stored.base_branch);
                if another {
                    stored.repo_path = p.repo_path.clone();
                    stored.base_branch = p.base_branch.clone();
                    // What was made is for the other choice.
                    stored.send.session_id = None;
                    stored.branch = None;
                }
                stored
            }
            None => {
                let ticket = self.ticket_of(p.board_id, &p.key).await?;
                self.store
                    .put_board_item(&ticket.item())
                    .map_err(store_err)?;
                StoredSend {
                    board_id: p.board_id,
                    send: BoardSend {
                        key: p.key.clone(),
                        title: ticket.title,
                        step: SendStep::Repository,
                        state: SendState::Running,
                        problem: None,
                        session_id: None,
                        suggestion: None,
                    },
                    repo_path: p.repo_path.clone(),
                    base_branch: p.base_branch.clone(),
                    branch: None,
                    starting_since: None,
                }
            }
        };
        let answer = self.go_on(stored)?;
        if let Some(path) = &p.repo_path {
            self.remember_choice(&p.key, path);
        }
        Ok(answer)
    }

    /// The owner chose this repository: from now on a ticket of the project may name it.
    fn remember_choice(&self, key: &str, path: &str) {
        let Some((site, project)) = project_of(&self.settings(), key) else {
            return;
        };
        let path = self.real_path(path);
        if let Err(e) = self.store.remember_board_repo(&site, &project, &path) {
            tracing::warn!("the repository chosen for a ticket cannot be remembered: {e}");
        }
    }

    fn was_chosen_before(&self, key: &str, path: &str) -> Result<bool, RpcError> {
        let Some((site, project)) = project_of(&self.settings(), key) else {
            return Ok(false);
        };
        let path = self.real_path(path);
        let chosen = self.store.is_board_repo(&site, &project, &path);
        chosen.map_err(store_err)
    }

    /// One name for a folder that can be written in several ways.
    fn real_path(&self, path: &str) -> String {
        let path = expand_tilde(path, &self.cfg.home);
        let real = std::fs::canonicalize(&path).unwrap_or(path);
        real.to_string_lossy().into_owned()
    }

    pub(super) async fn boards_retry(&self, p: BoardKey) -> ApiResult {
        self.not_an_agent("", AGENTS_OPEN_WITH_YARD)?;
        let _deciding = self.deciding(&p.key).await;
        let stored = self.store.board_send(&p.key).map_err(store_err)?;
        let mut stored = stored.ok_or_else(|| not_found("ticket on its way"))?;
        if self.is_worked_on(&p.key) || stored.send.state == SendState::Started {
            return to_value(&stored.send);
        }
        if let Some(agent) = self.agent_of(&p.key)? {
            self.drop_send(stored.board_id, &p.key)?;
            return to_value(&has_agent(&p.key, &agent));
        }
        // Shown on another board than it was sent from: that one is gone, and this one's choice
        // of In Progress counts.
        if self.chosen_board(stored.board_id).is_none() && self.chosen_board(p.board_id).is_some() {
            stored.board_id = p.board_id;
        }
        self.go_on(stored)
    }

    pub(super) async fn boards_remove(&self, p: BoardKey) -> ApiResult {
        self.not_an_agent("", AGENTS_OPEN_WITH_YARD)?;
        let _deciding = self.deciding(&p.key).await;
        if self.is_worked_on(&p.key) {
            return Err(conflict(format!("{} is on its way: wait a moment.", p.key)));
        }
        self.drop_send(p.board_id, &p.key)?;
        empty()
    }

    /// Stores the send as running and leaves the rest to a task.
    fn go_on(&self, mut stored: StoredSend) -> ApiResult {
        stored.send.state = SendState::Running;
        stored.send.problem = None;
        stored.send.suggestion = None;
        self.save_send(&stored)?;
        let answer = to_value(&stored.send);
        let working = self.claim_ticket(&stored.send.key);
        let engine = self.arc();
        self.boards_spawn(async move {
            let _working = working;
            if let Err(e) = engine.run_send(&mut stored).await {
                engine.broke_off(stored, e);
            }
        });
        answer
    }

    /// A send that an error ended is not left on its way: the card says why.
    fn broke_off(&self, mut stored: StoredSend, error: RpcError) {
        fail(&mut stored, error.message);
        if let Err(e) = self.save_send(&stored) {
            tracing::warn!("a ticket from a board stays where it is: {}", e.message);
        }
    }

    /// From the step of the send to its end. Every step is stored before it is done.
    async fn run_send(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        if stored.send.step == SendStep::Repository {
            if !self.settle_repository(stored).await? {
                return Ok(());
            }
            stored.send.step = SendStep::Move;
            self.save_send(stored)?;
        }
        if stored.send.step == SendStep::Move {
            if let Err(why) = self.move_within_limit(stored).await {
                fail(stored, why);
                return self.save_send(stored);
            }
            self.begin_start(stored)?;
        }
        self.start_agent(stored).await
    }

    fn begin_start(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        stored.send.step = SendStep::Start;
        stored.starting_since = Some(self.now());
        self.save_send(stored)?;
        // The ticket stands in another column now.
        self.read_behind(stored.board_id);
        Ok(())
    }

    /// Takes the owner's repository, or one that is sure and that the owner chose before for this
    /// project; else asks and returns false. The text of a ticket is written by others, so it
    /// may only pick among those.
    async fn settle_repository(&self, stored: &mut StoredSend) -> Result<bool, RpcError> {
        if stored.repo_path.is_some() {
            return Ok(true);
        }
        let id = item_id(&stored.send.key);
        // Read whole first: a link to the repository is often in the description. Jira is only
        // read; nothing there changes before the repository is settled.
        if let Some(item) = self.store.get_source_item(&id).map_err(store_err)? {
            // Without an answer the suggestion is made of what is there.
            let _ = self.read_whole(&item, OPEN_LIMIT).await;
        }
        let params = crate::call::WorkspaceSuggestParams {
            source_item_id: Some(id),
            text: None,
            agent: None,
        };
        let suggestion = self.workspace_suggest(params).await?;
        let suggestion: WorkspaceSuggestion =
            serde_json::from_value(suggestion).map_err(internal)?;
        let sure = suggestion.method == SuggestMethod::Link
            || suggestion.confidence == SuggestConfidence::High;
        let named = suggestion.primary.as_ref().filter(|_| sure);
        let named = named.map(|repo| repo.path.clone());
        match named {
            Some(path) if self.was_chosen_before(&stored.send.key, &path)? => {
                stored.repo_path = Some(path);
                Ok(true)
            }
            _ => {
                stored.send.state = SendState::NeedsYou;
                stored.send.suggestion = Some(suggestion);
                self.save_send(stored)?;
                Ok(false)
            }
        }
    }

    async fn move_within_limit(&self, stored: &StoredSend) -> Result<(), String> {
        tokio::time::timeout(MOVE_LIMIT, self.move_to_in_progress(stored))
            .await
            .unwrap_or_else(|_| Err("Jira did not answer in time".into()))
    }

    async fn move_to_in_progress(&self, stored: &StoredSend) -> Result<(), String> {
        let key = &stored.send.key;
        let wanted = self
            .chosen_board(stored.board_id)
            .and_then(|b| b.in_progress);
        let wanted = wanted.as_deref();
        let (jira, token) = self.boards_jira().await?;
        let said = |e: IntakeError| words(&e, &token);
        let current = jira.status_of(key).await.map_err(said)?;
        if move_to_progress(&current, &[], wanted) == Progress::AlreadyThere {
            return Ok(());
        }
        let moves = jira.moves(key).await.map_err(said)?;
        match move_to_progress(&current, &moves, wanted) {
            Progress::AlreadyThere => Ok(()),
            Progress::Move(id) => jira.move_ticket(key, &id).await.map_err(said),
            Progress::Choose => Err(PROBLEM_CHOOSE_IN_PROGRESS.into()),
            Progress::AsksForFields => Err(ASKS_FOR_FIELDS.into()),
            Progress::NoSuchMove => {
                let mut name = "In Progress".to_string();
                if let Some(id) = wanted {
                    let all = jira.statuses(stored.board_id as i64).await.map_err(said)?;
                    let found = all.into_iter().find(|(status, _)| status == id);
                    name = found.map_or_else(|| name, |(_, name)| name);
                }
                Err(format!("{key} cannot go to {name} from {}.", current.name))
            }
        }
    }

    /// Starts the agent of a ticket that is in progress, and follows the start.
    async fn start_agent(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        let key = stored.send.key.clone();
        // One may have been started meanwhile, from the Inbox.
        if let Some(agent) = self.agent_of(&key)? {
            stored.send.session_id = Some(agent.id);
            return self.follow_start(stored).await;
        }
        // Read whole every time: no poll keeps a board's item up to date, and an agent is not
        // started with an older text or little more than a title.
        let item = self.store.get_source_item(&item_id(&key));
        if let Some(item) = item.map_err(store_err)? {
            if let Err(why) = self.read_whole(&item, OPEN_LIMIT).await {
                fail(stored, why);
                return self.save_send(stored);
            }
        }
        let failed = stored
            .send
            .session_id
            .as_ref()
            .and_then(|id| self.session(id).ok())
            .filter(|s| s.state == SessionState::Failed && !s.agent_started);
        let started = match failed {
            // The session this send made: no second one beside it.
            Some(session) => {
                if session.path.is_empty() {
                    self.give_a_free_branch(stored, &session.id).await?;
                }
                let again = crate::call::RetryParams {
                    id: session.id,
                    start_over: false,
                };
                self.sessions_retry(again).await.map(drop)
            }
            None => {
                stored.send.session_id = None;
                self.save_send(stored)?;
                self.create_for_ticket(stored).await
            }
        };
        if let Err(e) = started {
            fail(stored, e.message);
            return self.save_send(stored);
        }
        self.follow_start(stored).await
    }

    async fn create_for_ticket(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        let Some(repo_path) = stored.repo_path.clone() else {
            return Err(conflict(
                "No repository was chosen. Press Remove and send it again.",
            ));
        };
        let branch = match stored.branch.clone() {
            Some(branch) => branch,
            None => {
                let branch = self.free_branch(&repo_path, &stored.send.key, None).await?;
                stored.branch = Some(branch.clone());
                self.save_send(stored)?;
                branch
            }
        };
        let request: CreateSession = serde_json::from_value(json!({
            "source_item_id": item_id(&stored.send.key),
            "workspace": WorkspaceRequest::Worktree {
                repo_path,
                branch: Some(branch),
                base_branch: stored.base_branch.clone(),
            },
        }))
        .map_err(internal)?;
        // The id is stored with the send before the workspace is made.
        let noted = |id: &str| {
            stored.send.session_id = Some(id.to_string());
            if let Err(e) = self.store.put_board_send(stored) {
                tracing::warn!("the agent of a ticket is not noted: {e}");
            }
        };
        self.sessions_create_noted(request, None, None, noted)
            .await
            .map(drop)
    }

    /// Before a session is prepared again: what a stop of Core left behind can hold the name,
    /// and git makes no second branch of it.
    async fn give_a_free_branch(&self, stored: &mut StoredSend, id: &str) -> Result<(), RpcError> {
        let (Some(repo_path), Some(had)) = (stored.repo_path.clone(), stored.branch.clone()) else {
            return Ok(());
        };
        let free = self
            .free_branch(&repo_path, &stored.send.key, Some(&had))
            .await?;
        if free == had {
            return Ok(());
        }
        let Some(mut request) = self.load_request(id) else {
            return Ok(());
        };
        if let WorkspaceRequest::Worktree { branch, .. } = &mut request.workspace {
            *branch = Some(free.clone());
        }
        self.persist_request(id, &request);
        stored.branch = Some(free);
        self.save_send(stored)
    }

    /// `keep` while it is free; else the branch the Inbox would take for the ticket, or with `-2`, `-3` ... behind it while
    /// that branch or the folder of its worktree is there: an earlier agent of the ticket keeps
    /// both.
    async fn free_branch(
        &self,
        repo_path: &str,
        key: &str,
        keep: Option<&str>,
    ) -> Result<String, RpcError> {
        let item = self
            .store
            .get_source_item(&item_id(key))
            .map_err(store_err)?
            .ok_or_else(|| not_found("inbox item"))?;
        let name = git::branch_name(&item.external_id, &item.title);
        let configured = self.store.get_repo(repo_path).ok().flatten();
        let home = self.cfg.home.clone();
        let root = configured.as_ref().map(|r| r.worktree_root.as_str());
        let root = super::copies::worktree_root(root, repo_path, &home.to_string_lossy());
        let repo = expand_tilde(repo_path, &home);
        let keep = keep.map(str::to_string);
        tokio::task::spawn_blocking(move || {
            let git = git::Git::default();
            let free = |branch: &String| {
                let folder = Path::new(&root).join(branch.replace('/', "-"));
                git.branch_tip(&repo, branch).is_none()
                    && std::fs::symlink_metadata(folder).is_err()
            };
            let numbered = (1..100).map(|n| match n {
                1 => name.clone(),
                _ => format!("{name}-{n}"),
            });
            keep.into_iter()
                .chain(numbered)
                .find(free)
                .ok_or_else(|| conflict(format!("Every branch name for {name} is taken.")))
        })
        .await
        .map_err(internal)?
    }

    async fn follow_start(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        loop {
            match self.look_at_agent(stored) {
                Now::Over => return self.drop_send(stored.board_id, &stored.send.key),
                Now::Changed => self.save_send(stored)?,
                Now::Keep => {}
            }
            if stored.send.state != SendState::Running {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Brings a send up to what its session says. The start has failed when the session failed
    /// before its agent ever ran, however late that is.
    fn look_at_agent(&self, stored: &mut StoredSend) -> Now {
        let Some(id) = &stored.send.session_id else {
            return Now::Keep;
        };
        let was = stored.send.clone();
        match self.store.get_session(id) {
            Err(_) => return Now::Keep,
            Ok(None) => match was.state {
                SendState::Started => return Now::Over,
                SendState::Running => fail(stored, "The agent was removed before it started."),
                _ => {}
            },
            Ok(Some(session)) => {
                let preparing = session.state == SessionState::Preparing;
                let over = matches!(session.state, SessionState::Done | SessionState::Review);
                if over || (session.agent_started && !preparing) {
                    return Now::Over;
                }
                // A failure that is shown keeps its words: a refused retry says more than the
                // session does.
                if session.state == SessionState::Failed && was.state == SendState::Failed {
                    return Now::Keep;
                }
                stored.send.step = SendStep::Start;
                if session.state == SessionState::Failed {
                    let why = session.failure_reason;
                    fail(
                        stored,
                        why.unwrap_or_else(|| "The agent did not start.".into()),
                    );
                } else {
                    stored.send.state = match preparing {
                        true => SendState::Running,
                        false => SendState::Started,
                    };
                    stored.send.problem = None;
                }
            }
        }
        match stored.send == was {
            true => Now::Keep,
            false => Now::Changed,
        }
    }

    /// Looks at the agents of the sent tickets that no task is busy with.
    pub(super) fn boards_follow(&self) {
        for listed in self.store.board_sends().unwrap_or_default() {
            let key = &listed.send.key;
            // One that is being decided about is left, and what was listed may be older by now.
            let lock = self.decision_lock(key);
            let Ok(_deciding) = lock.try_lock() else {
                continue;
            };
            if self.is_worked_on(key) {
                continue;
            }
            let Ok(Some(mut stored)) = self.store.board_send(key) else {
                continue;
            };
            let done = match self.look_at_agent(&mut stored) {
                Now::Keep => Ok(()),
                Now::Changed => self.save_send(&stored),
                Now::Over => self.drop_send(stored.board_id, &stored.send.key),
            };
            if let Err(e) = done {
                tracing::warn!("a ticket from a board stays as it was: {}", e.message);
            }
        }
    }

    /// What the last stop of Core left on its way. Called once the sessions are recovered.
    pub(super) fn boards_recover(&self) {
        for mut stored in self.store.board_sends().unwrap_or_default() {
            if stored.send.state != SendState::Running {
                continue;
            }
            let key = stored.send.key.clone();
            match stored.send.step {
                SendStep::Repository => fail(
                    &mut stored,
                    format!("Switchyard stopped before {key} was sent. Press Retry."),
                ),
                SendStep::Move => {
                    let working = self.claim_ticket(&key);
                    let engine = self.arc();
                    let mut stored = stored.clone();
                    self.boards_spawn(async move {
                        let _working = working;
                        if let Err(e) = engine.recover_move(&mut stored).await {
                            engine.broke_off(stored, e);
                        }
                    });
                    continue;
                }
                SendStep::Start => {
                    if stored.send.session_id.is_none() {
                        stored.send.session_id = self.session_left_by(&stored);
                    }
                    if stored.send.session_id.is_none() {
                        let why = format!(
                            "Switchyard stopped before the agent of {key} was started. Press Retry."
                        );
                        fail(&mut stored, why);
                    }
                }
            }
            if let Err(e) = self.save_send(&stored) {
                tracing::warn!("a ticket from a board stays: {}", e.message);
            }
        }
        self.boards_follow();
    }

    /// The session of the ticket that the stopped start made, or one that has the ticket.
    fn session_left_by(&self, stored: &StoredSend) -> Option<String> {
        let id = item_id(&stored.send.key);
        let since = stored.starting_since?;
        let sessions = self.store.list_sessions().ok()?;
        let made = sessions
            .iter()
            .filter(|s| s.source_item_id.as_ref() == Some(&id) && s.created_at >= since)
            .max_by_key(|s| s.created_at);
        made.or_else(|| live_agent_in(&sessions, &stored.send.key))
            .map(|s| s.id.clone())
    }

    /// A move that a stop cut off: it goes on only when Jira says that the ticket was moved.
    async fn recover_move(&self, stored: &mut StoredSend) -> Result<(), RpcError> {
        let key = stored.send.key.clone();
        let wanted = self
            .chosen_board(stored.board_id)
            .and_then(|b| b.in_progress);
        let current: Result<Status, String> = async {
            let (jira, token) = self.boards_jira().await?;
            jira.status_of(&key).await.map_err(|e| words(&e, &token))
        }
        .await;
        let problem = match current {
            Ok(current) => {
                let there = move_to_progress(&current, &[], wanted.as_deref());
                (there != Progress::AlreadyThere).then(|| {
                    format!("Switchyard stopped while {key} was being moved. Press Retry.")
                })
            }
            Err(why) => Some(why),
        };
        if let Some(why) = problem {
            fail(stored, why);
            return self.save_send(stored);
        }
        self.begin_start(stored)?;
        self.start_agent(stored).await
    }
}

fn words(error: &IntakeError, token: &Secret) -> String {
    failure_words("jira", error, token).1
}

/// The newest session of the ticket that is neither done nor failed; one in review counts.
fn live_agent_in<'a>(sessions: &'a [Session], key: &str) -> Option<&'a Session> {
    let id = item_id(key);
    sessions
        .iter()
        .filter(|s| s.source_item_id.as_ref() == Some(&id))
        .filter(|s| !matches!(s.state, SessionState::Done | SessionState::Failed))
        .max_by_key(|s| s.created_at)
}

pub(super) async fn boards_loop(engine: Arc<Engine>) {
    let mut due = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        tokio::time::sleep(FOLLOW).await;
        engine.boards_follow();
        if tokio::time::Instant::now() < due {
            continue;
        }
        let settings = engine.settings();
        let chosen: HashSet<u64> = settings.jira_boards.iter().map(|b| b.id).collect();
        let kept = |id: &u64| chosen.contains(id);
        engine.boards.reads.lock().unwrap().retain(|id, _| kept(id));
        for board in &settings.jira_boards {
            engine.read_board(board.id).await;
        }
        let interval = Duration::from_secs(settings.poll_interval_seconds.max(30));
        due = tokio::time::Instant::now() + interval;
    }
}
