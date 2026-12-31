//! Reading Jira boards through the Agile API, on the client and login of `JiraSource`, and the
//! rules of where a ticket stands and how it gets to "In Progress".

use crate::error::IntakeError;
use crate::http::{percent_encode, Method};
use crate::jira::{
    is_issue_key, parse_jira_time, status_chip, type_label, JiraSource, TicketStatus,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashSet;
use switchyard_proto::model::{ItemChip, ItemDetail, SourceItem, SourceKind, Tone};

const SERVICE: &str = "jira";
const BOARDS_A_PAGE: usize = 50;
const TICKETS_A_PAGE: u32 = 100;
const MOST_TICKETS: usize = 500;
const MAX_PAGES: usize = 100;
/// What a card shows, and when it changed.
const FIELDS: &str = "summary,status,issuetype,priority,assignee,updated";
/// Finished tickets only of the last two weeks.
const SHOWN: &str = "statusCategory != Done OR statusCategoryChangedDate >= -14d";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub id: i64,
    pub name: String,
    /// `scrum`, `kanban` or `simple`.
    pub kind: String,
    /// The key of the project the board belongs to; a board of a person has none.
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub status_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
    pub name: String,
    pub kind: String,
    pub columns: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub key: String,
    pub title: String,
    pub url: String,
    pub status_id: String,
    pub status: String,
    /// The key of the status category (`new`, `indeterminate`, `done`), in every language.
    pub category: String,
    pub type_label: String,
    pub priority: Option<String>,
    pub assignee: Option<String>,
    pub assignee_id: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Ticket {
    /// The Inbox item of this ticket, as the search would make it, without its description.
    pub fn item(&self) -> SourceItem {
        let status = json!({"name": self.status, "statusCategory": {"key": self.category}});
        let priority = self.priority.clone().map(|text| ItemChip {
            text,
            tone: Tone::Neutral,
        });
        SourceItem {
            id: format!("jira:{}", self.key),
            source: SourceKind::Jira,
            external_id: self.key.clone(),
            url: self.url.clone(),
            title: self.title.clone(),
            body: String::new(),
            status: self.status.clone(),
            seen: false,
            dismissed: false,
            changes: Vec::new(),
            session_id: None,
            detail: Some(ItemDetail {
                type_label: self.type_label.clone(),
                chips: status_chip(&status).into_iter().chain(priority).collect(),
                ..Default::default()
            }),
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardTickets {
    /// The active sprints by name; `None` for a board without one.
    pub sprint: Option<String>,
    pub tickets: Vec<Ticket>,
    /// There are more than are answered.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub id: String,
    pub name: String,
    /// The key of the status category.
    pub category: String,
}

impl Status {
    pub fn of_an_item(&self) -> TicketStatus {
        let status = json!({"name": self.name, "statusCategory": {"key": self.category}});
        // It has a name, so it can be read.
        TicketStatus::read(&status).expect("a status with a name")
    }
}

/// A move that Jira offers for a ticket now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    /// What `move_ticket` takes.
    pub id: String,
    pub name: String,
    pub to: Status,
    /// Jira wants a field filled that Switchyard does not fill.
    pub asks_for_fields: bool,
}

/// What gets a ticket to "In Progress".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    AlreadyThere,
    /// The id of the move to make.
    Move(String),
    /// Several moves would do: the owner has to name the status for the board.
    Choose,
    NoSuchMove,
    AsksForFields,
}

/// What gets a ticket to one of several statuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    /// The move to make.
    Move(Move),
    /// Moves lead to several of the statuses: the owner has to choose.
    Choose(Vec<Status>),
    NoSuchMove,
    AsksForFields,
}

/// `to` holds the ids of the statuses that would do.
pub fn way_to(moves: &[Move], to: &[String]) -> Way {
    let fitting: Vec<&Move> = moves.iter().filter(|m| to.contains(&m.to.id)).collect();
    let mut possible: Vec<&Move> = Vec::new();
    for m in fitting.iter().filter(|m| !m.asks_for_fields) {
        if !possible.iter().any(|known| known.to.id == m.to.id) {
            possible.push(m);
        }
    }
    match possible.as_slice() {
        [] if fitting.is_empty() => Way::NoSuchMove,
        [] => Way::AsksForFields,
        [one] => Way::Move((*one).clone()),
        several => Way::Choose(several.iter().map(|m| m.to.clone()).collect()),
    }
}

/// The tickets of each column, in the order of `columns`. A ticket whose status is in no column
/// is left out.
pub fn sorted_into(columns: &[Column], tickets: &[Ticket]) -> Vec<Vec<Ticket>> {
    let of = |column: &Column| {
        let here = |ticket: &&Ticket| column.status_ids.contains(&ticket.status_id);
        tickets.iter().filter(here).cloned().collect()
    };
    columns.iter().map(of).collect()
}

/// `wanted` is the id of the status the board names as "In Progress", if it names one.
pub fn move_to_progress(current: &Status, moves: &[Move], wanted: Option<&str>) -> Progress {
    let there = match wanted {
        Some(status) => current.id == status,
        None => current.category == "indeterminate",
    };
    if there {
        return Progress::AlreadyThere;
    }
    let mut fitting: Vec<&Move> = moves
        .iter()
        .filter(|m| match wanted {
            Some(status) => m.to.id == status,
            None => m.to.category == "indeterminate",
        })
        .collect();
    // Several moves to one status are no choice; of several statuses the one called so is meant.
    let one_target = |all: &[&Move]| all.windows(2).all(|two| two[0].to.id == two[1].to.id);
    if !one_target(&fitting) {
        fitting.retain(|m| m.to.name.eq_ignore_ascii_case("In Progress"));
        if fitting.is_empty() || !one_target(&fitting) {
            return Progress::Choose;
        }
    }
    match fitting.iter().find(|m| !m.asks_for_fields) {
        Some(found) => Progress::Move(found.id.clone()),
        None if fitting.is_empty() => Progress::NoSuchMove,
        None => Progress::AsksForFields,
    }
}

impl JiraSource {
    /// A ticket of an answer about a board.
    fn ticket(&self, issue: &Value) -> Result<Ticket, IntakeError> {
        let key = issue["key"]
            .as_str()
            .filter(|k| is_issue_key(k))
            .ok_or_else(|| bad("issue without a valid key"))?;
        let fields = &issue["fields"];
        let status = status_in(&fields["status"]);
        let name = |value: &Value, field: &str| value[field].as_str().map(str::to_string);
        Ok(Ticket {
            key: key.to_string(),
            title: name(fields, "summary").unwrap_or_default(),
            url: format!("{}/browse/{key}", self.base_url),
            status_id: status.id,
            status: status.name,
            category: status.category,
            type_label: type_label(fields),
            priority: name(&fields["priority"], "name"),
            assignee: name(&fields["assignee"], "displayName"),
            assignee_id: name(&fields["assignee"], "accountId"),
            updated_at: fields["updated"]
                .as_str()
                .and_then(parse_jira_time)
                .unwrap_or_else(Utc::now),
        })
    }

    /// A page of the boards the login can see whose name matches `query`, and whether there are
    /// more.
    pub async fn boards(&self, query: &str) -> Result<(Vec<Board>, bool), IntakeError> {
        let mut url = format!(
            "{}/rest/agile/1.0/board?startAt=0&maxResults={BOARDS_A_PAGE}",
            self.base_url
        );
        if !query.is_empty() {
            url.push_str(&format!("&name={}", percent_encode(query)));
        }
        let page = self.get(&url).await?;
        let found = values(&page)?;
        let more = !page["isLast"]
            .as_bool()
            .unwrap_or(found.len() < BOARDS_A_PAGE);
        let boards = found
            .iter()
            .filter_map(|board| {
                Some(Board {
                    id: board["id"].as_i64()?,
                    name: board["name"].as_str()?.to_string(),
                    kind: board["type"].as_str().unwrap_or("").to_string(),
                    project: board["location"]["projectKey"].as_str().map(str::to_string),
                })
            })
            .collect();
        Ok((boards, more))
    }

    pub async fn configuration(&self, board: i64) -> Result<Configuration, IntakeError> {
        let url = format!(
            "{}/rest/agile/1.0/board/{board}/configuration",
            self.base_url
        );
        let read = self.get(&url).await?;
        let columns = read["columnConfig"]["columns"]
            .as_array()
            .ok_or_else(|| bad("a board without columns"))?;
        let column = |column: &Value| Column {
            name: column["name"].as_str().unwrap_or("").to_string(),
            status_ids: column["statuses"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|status| status["id"].as_str().map(str::to_string))
                .collect(),
        };
        Ok(Configuration {
            name: read["name"].as_str().unwrap_or("").to_string(),
            kind: read["type"].as_str().unwrap_or("").to_string(),
            columns: columns.iter().map(column).collect(),
        })
    }

    /// The active sprints as `(id, name)`; `None` when the board has no sprints at all, which
    /// Jira says by refusing the question.
    async fn active_sprints(&self, board: i64) -> Result<Option<Vec<(i64, String)>>, IntakeError> {
        let mut sprints: Vec<(i64, String)> = Vec::new();
        let mut start = 0;
        for _ in 0..MAX_PAGES {
            let url = format!(
                "{}/rest/agile/1.0/board/{board}/sprint?state=active&startAt={start}",
                self.base_url
            );
            let page = match self.get(&url).await {
                Ok(page) => page,
                Err(
                    IntakeError::Refused { status: 400, .. }
                    | IntakeError::Status { status: 400, .. },
                ) => return Ok(None),
                Err(other) => return Err(other),
            };
            let found = values(&page)?;
            let before = sprints.len();
            for sprint in found {
                let Some(id) = sprint["id"].as_i64() else {
                    continue;
                };
                if !sprints.iter().any(|(known, _)| *known == id) {
                    let name = sprint["name"].as_str().unwrap_or("").to_string();
                    sprints.push((id, name));
                }
            }
            // A page with nothing new would be asked for again and again.
            if page["isLast"].as_bool().unwrap_or(true) || sprints.len() == before {
                break;
            }
            start += found.len();
        }
        Ok(Some(sprints))
    }

    /// The tickets a board shows now: of its active sprints, or all of a board without sprints.
    pub async fn tickets(&self, board: i64) -> Result<BoardTickets, IntakeError> {
        let base = format!("{}/rest/software/1.0/board/{board}", self.base_url);
        let (sprint, lists) = match self.active_sprints(board).await? {
            None => (None, vec![format!("{base}/issue")]),
            Some(sprints) => {
                let names: Vec<&str> = sprints.iter().map(|(_, name)| name.as_str()).collect();
                let lists = sprints
                    .iter()
                    .map(|(id, _)| format!("{base}/sprint/{id}/issue"))
                    .collect();
                ((!names.is_empty()).then(|| names.join(", ")), lists)
            }
        };
        let mut tickets = Vec::new();
        let mut seen = HashSet::new();
        let mut more = false;
        for list in lists {
            self.read_list(&list, &mut tickets, &mut seen, &mut more)
                .await?;
        }
        more |= tickets.len() > MOST_TICKETS;
        tickets.truncate(MOST_TICKETS);
        Ok(BoardTickets {
            sprint,
            tickets,
            more,
        })
    }

    /// Adds the tickets of one list, page by page, until there is one more than are shown.
    async fn read_list(
        &self,
        list: &str,
        tickets: &mut Vec<Ticket>,
        seen: &mut HashSet<String>,
        more: &mut bool,
    ) -> Result<(), IntakeError> {
        let mut token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            if tickets.len() > MOST_TICKETS {
                return Ok(());
            }
            let mut url = format!(
                "{list}?maxResults={TICKETS_A_PAGE}&fields={FIELDS}&jql={}",
                percent_encode(SHOWN)
            );
            if let Some(token) = &token {
                url.push_str(&format!("&nextPageToken={}", percent_encode(token)));
            }
            let page = self.get(&url).await?;
            let issues = page["issues"]
                .as_array()
                .ok_or_else(|| bad("no list of issues"))?;
            for issue in issues {
                let ticket = self.ticket(issue)?;
                if seen.insert(ticket.key.clone()) {
                    tickets.push(ticket);
                }
            }
            let next = page["nextPageToken"].as_str().map(str::to_string);
            // A repeated token would loop forever; treat it as the end.
            if page["isLast"].as_bool() == Some(true) || next.is_none() || next == token {
                return Ok(());
            }
            token = next;
        }
        *more = true;
        Ok(())
    }

    /// The statuses of the board's columns, as `(id, name)`, in the order of the columns.
    pub async fn statuses(&self, board: i64) -> Result<Vec<(String, String)>, IntakeError> {
        let columns = self.configuration(board).await?.columns;
        // The list of the site: the one by ids is only for administrators.
        let all = self
            .get(&format!("{}/rest/api/3/status", self.base_url))
            .await?;
        let all = all.as_array().ok_or_else(|| bad("no list of statuses"))?;
        let named = |id: String| {
            let status = all.iter().find(|status| status["id"] == id.as_str())?;
            Some((id, status["name"].as_str()?.to_string()))
        };
        let ids = columns.into_iter().flat_map(|column| column.status_ids);
        Ok(ids.filter_map(named).collect())
    }

    /// Where the ticket stands now.
    pub async fn status_of(&self, key: &str) -> Result<Status, IntakeError> {
        let url = format!(
            "{}/rest/api/3/issue/{}?fields=status",
            self.base_url,
            checked(key)?
        );
        let read = self.get(&url).await?;
        let status = status_in(&read["fields"]["status"]);
        match status.id.is_empty() {
            true => Err(bad("an issue without a status")),
            false => Ok(status),
        }
    }

    /// The moves that are possible for the ticket now.
    pub async fn moves(&self, key: &str) -> Result<Vec<Move>, IntakeError> {
        let url = format!(
            "{}/rest/api/3/issue/{}/transitions?expand=transitions.fields",
            self.base_url,
            checked(key)?
        );
        let listed = self.get(&url).await?;
        let all = listed["transitions"].as_array().into_iter().flatten();
        Ok(all
            .filter(|t| t["isAvailable"] != false)
            .filter_map(|t| {
                let mut fields = t["fields"].as_object().into_iter().flatten();
                Some(Move {
                    id: t["id"].as_str()?.to_string(),
                    name: t["name"].as_str()?.to_string(),
                    to: status_in(&t["to"]),
                    asks_for_fields: fields
                        .any(|(_, f)| f["required"] == true && f["hasDefaultValue"] != true),
                })
            })
            .collect())
    }

    /// Makes one of `moves`, once.
    pub async fn move_ticket(&self, key: &str, move_id: &str) -> Result<(), IntakeError> {
        let body = json!({"transition": {"id": move_id}});
        self.write(Method::Post, checked(key)?, "transitions", &body)
            .await
    }
}

/// A key that may be put into an address.
fn checked(key: &str) -> Result<&str, IntakeError> {
    match is_issue_key(key) {
        true => Ok(key),
        false => Err(IntakeError::Invalid(format!("not a Jira issue key: {key}"))),
    }
}

fn bad(message: &str) -> IntakeError {
    IntakeError::BadResponse {
        service: SERVICE,
        message: message.into(),
    }
}

/// The entries of a page of the Agile API.
fn values(page: &Value) -> Result<&Vec<Value>, IntakeError> {
    page["values"].as_array().ok_or_else(|| bad("no list"))
}

fn status_in(status: &Value) -> Status {
    let text = |value: &Value| value.as_str().unwrap_or("").to_string();
    Status {
        id: text(&status["id"]),
        name: text(&status["name"]),
        category: text(&status["statusCategory"]["key"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpRequest, HttpResponse, Method};
    use crate::source::Token;
    use base64::Engine;
    use serde_json::{json, Value};
    use std::sync::Arc;

    const SITE: &str = "https://example.atlassian.net";

    fn jira(
        answer: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> (Arc<FakeHttp>, JiraSource) {
        let fake = Arc::new(FakeHttp::new(answer));
        let token = Token::new("tok-secret");
        let jira = JiraSource::new(fake.clone(), SITE, "bo@example.com", token, "").unwrap();
        (fake, jira)
    }

    fn ok(body: Value) -> HttpResponse {
        HttpResponse::json(200, &body)
    }

    /// The value of one part of the query of an address, as it was written.
    fn asked<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
        let (_, query) = request.url.split_once('?')?;
        query
            .split('&')
            .filter_map(|part| part.split_once('='))
            .find_map(|(n, value)| (n == name).then_some(value))
    }

    fn path(request: &HttpRequest) -> &str {
        let url = request.url.strip_prefix(SITE).unwrap();
        url.split('?').next().unwrap()
    }

    fn issue(number: usize, status_id: &str) -> Value {
        json!({"key": format!("FIX-{number}"), "fields": {
            "summary": format!("Fix {number}"),
            "status": {"id": status_id, "name": "To Do", "statusCategory": {"key": "new"}},
            "issuetype": {"name": "Task"},
            "priority": {"name": "High"},
            "assignee": {"displayName": "Bo Example"},
            "updated": "2026-12-01T10:00:00.000+0200"}})
    }

    fn issues(numbers: std::ops::Range<usize>, next: Option<&str>) -> HttpResponse {
        let all: Vec<Value> = numbers.map(|n| issue(n, "1")).collect();
        let mut page = json!({"issues": all, "isLast": next.is_none()});
        if let Some(next) = next {
            page["nextPageToken"] = json!(next);
        }
        ok(page)
    }

    fn no_sprints() -> HttpResponse {
        let words = json!({"errorMessages": ["The board does not support sprints"]});
        HttpResponse::json(400, &words)
    }

    fn keys(tickets: &[Ticket]) -> Vec<&str> {
        tickets.iter().map(|t| t.key.as_str()).collect()
    }

    #[tokio::test]
    async fn the_boards_to_choose_from_are_one_page_and_whether_there_are_more() {
        let (fake, jira) = jira(|_| {
            ok(json!({"isLast": false, "values": [
                {"id": 7, "name": "Platform board", "type": "scrum",
                 "location": {"projectKey": "FIX"}},
                {"id": 9, "name": "Mine", "type": "kanban"}]}))
        });
        let (boards, more) = jira.boards("plat form").await.unwrap();
        assert!(more);
        assert_eq!((boards[0].id, boards[0].kind.as_str()), (7, "scrum"));
        assert_eq!(boards[0].project.as_deref(), Some("FIX"));
        assert_eq!(boards[1].project, None);
        let request = &fake.requests()[0];
        assert_eq!(path(request), "/rest/agile/1.0/board");
        assert_eq!(asked(request, "maxResults"), Some("50"));
        assert_eq!(asked(request, "name"), Some("plat%20form"));
    }

    #[tokio::test]
    async fn the_columns_of_a_board_name_their_statuses() {
        let (_, jira) = jira(|request| {
            if path(request) == "/rest/api/3/status" {
                return ok(json!([
                    {"id": "1", "name": "To Do"}, {"id": "3", "name": "Doing"},
                    {"id": "9", "name": "Elsewhere"}]));
            }
            ok(
                json!({"name": "Platform board", "type": "kanban", "columnConfig": {"columns": [
                {"name": "Backlog", "statuses": []},
                {"name": "Work", "statuses": [{"id": "3"}, {"id": "1"}, {"id": "404"}]}]}}),
            )
        });
        let configuration = jira.configuration(7).await.unwrap();
        assert_eq!(configuration.kind, "kanban");
        assert_eq!(configuration.columns[1].name, "Work");
        assert_eq!(configuration.columns[1].status_ids, ["3", "1", "404"]);
        let statuses = jira.statuses(7).await.unwrap();
        let expected = [("3", "Doing"), ("1", "To Do")];
        assert_eq!(statuses, expected.map(|(i, n)| (i.into(), n.into())));
    }

    #[tokio::test]
    async fn a_board_with_two_active_sprints_shows_the_tickets_of_both() {
        let (fake, jira) = jira(|request| match path(request) {
            "/rest/agile/1.0/board/7/sprint" => match asked(request, "startAt") {
                Some("0") => ok(json!({"isLast": false,
                    "values": [{"id": 41, "name": "Sprint 41"}]})),
                _ => ok(json!({"isLast": true,
                    "values": [{"id": 42, "name": "Sprint 42"}]})),
            },
            "/rest/software/1.0/board/7/sprint/41/issue" => match asked(request, "nextPageToken") {
                None => issues(1..3, Some("p2")),
                _ => issues(3..4, None),
            },
            // A ticket of both sprints is shown once.
            "/rest/software/1.0/board/7/sprint/42/issue" => issues(3..5, None),
            other => panic!("{other}"),
        });
        let board = jira.tickets(7).await.unwrap();
        assert_eq!(board.sprint.as_deref(), Some("Sprint 41, Sprint 42"));
        assert_eq!(keys(&board.tickets), ["FIX-1", "FIX-2", "FIX-3", "FIX-4"]);
        assert!(!board.more);
        let first = &board.tickets[0];
        assert_eq!(first.url, format!("{SITE}/browse/FIX-1"));
        assert_eq!(
            (first.status_id.as_str(), first.category.as_str()),
            ("1", "new")
        );
        assert_eq!(first.priority.as_deref(), Some("High"));
        assert_eq!(first.assignee.as_deref(), Some("Bo Example"));
        let requests = fake.requests();
        assert_eq!(asked(&requests[0], "state"), Some("active"));
        let last = requests.last().unwrap();
        assert_eq!(
            asked(last, "fields"),
            Some("summary,status,issuetype,priority,assignee,updated")
        );
        // Only the finished tickets of the last two weeks.
        assert_eq!(
            asked(last, "jql"),
            Some("statusCategory%20%21%3D%20Done%20OR%20statusCategoryChangedDate%20%3E%3D%20-14d")
        );
    }

    #[tokio::test]
    async fn a_board_that_refuses_the_question_for_sprints_shows_its_tickets() {
        let (_, jira) = jira(|request| match path(request) {
            "/rest/agile/1.0/board/7/sprint" => no_sprints(),
            "/rest/software/1.0/board/7/issue" => issues(1..3, None),
            other => panic!("{other}"),
        });
        let board = jira.tickets(7).await.unwrap();
        assert_eq!(board.sprint, None);
        assert_eq!(keys(&board.tickets), ["FIX-1", "FIX-2"]);
    }

    #[tokio::test]
    async fn a_board_between_sprints_is_empty_and_another_refusal_is_an_error() {
        let (fake, between) = jira(|_| ok(json!({"isLast": true, "values": []})));
        let board = between.tickets(7).await.unwrap();
        assert!(board.tickets.is_empty() && board.sprint.is_none());
        assert_eq!(fake.requests().len(), 1);
        let (_, forbidden) = jira(|_| HttpResponse::json(403, &json!({})));
        assert!(forbidden.tickets(7).await.is_err());
    }

    #[tokio::test]
    async fn pages_that_repeat_themselves_end() {
        let (fake, repeating) = jira(|request| match path(request) {
            // Never says that it is the last, and answers the same sprint again.
            "/rest/agile/1.0/board/7/sprint" => {
                ok(json!({"isLast": false, "values": [{"id": 41, "name": "Sprint 41"}]}))
            }
            _ => issues(1..3, Some("same")),
        });
        let board = repeating.tickets(7).await.unwrap();
        assert_eq!(keys(&board.tickets), ["FIX-1", "FIX-2"]);
        assert_eq!(board.sprint.as_deref(), Some("Sprint 41"));
        assert_eq!(fake.requests().len(), 4);
    }

    #[tokio::test]
    async fn a_board_shows_at_most_500_tickets_and_says_when_there_are_more() {
        for (count, more) in [(500, false), (501, true)] {
            let (_, jira) = jira(move |request| {
                if path(request).ends_with("/sprint") {
                    return no_sprints();
                }
                let from: usize = asked(request, "nextPageToken").map_or(0, |t| t.parse().unwrap());
                let to = count.min(from + 100);
                let next = (to < count).then(|| to.to_string());
                issues(from..to, next.as_deref())
            });
            let board = jira.tickets(7).await.unwrap();
            assert_eq!((board.tickets.len(), board.more), (500, more), "{count}");
        }
    }

    #[test]
    fn a_ticket_stands_in_the_column_of_its_status() {
        let column = |name: &str, ids: &[&str]| Column {
            name: name.into(),
            status_ids: ids.iter().map(|id| id.to_string()).collect(),
        };
        let columns = [column("To Do", &["1", "2"]), column("Done", &["5"])];
        let ticket = |key: &str, status: &str| Ticket {
            key: key.into(),
            title: String::new(),
            url: String::new(),
            status_id: status.into(),
            status: String::new(),
            category: String::new(),
            type_label: String::new(),
            priority: None,
            assignee: None,
            assignee_id: None,
            updated_at: chrono::Utc::now(),
        };
        let tickets = [
            ticket("FIX-1", "5"),
            ticket("FIX-2", "2"),
            ticket("FIX-3", "8"),
            ticket("FIX-4", "1"),
        ];
        let sorted = sorted_into(&columns, &tickets);
        assert_eq!(keys(&sorted[0]), ["FIX-2", "FIX-4"]);
        assert_eq!(keys(&sorted[1]), ["FIX-1"]);
    }

    #[test]
    fn a_ticket_makes_the_inbox_item_the_search_would_make() {
        let (_, jira) = jira(|_| ok(json!({})));
        let item = jira.ticket(&issue(1, "1")).unwrap().item();
        assert_eq!(
            (item.id.as_str(), item.external_id.as_str()),
            ("jira:FIX-1", "FIX-1")
        );
        assert_eq!(
            (item.title.as_str(), item.status.as_str()),
            ("Fix 1", "To Do")
        );
        assert_eq!(item.url, format!("{SITE}/browse/FIX-1"));
        assert_eq!(item.detail.unwrap().type_label, "Task");
    }

    fn status(id: &str, name: &str, category: &str) -> Status {
        Status {
            id: id.into(),
            name: name.into(),
            category: category.into(),
        }
    }

    fn to(id: &str, status_id: &str, name: &str, category: &str) -> Move {
        Move {
            id: id.into(),
            name: format!("move {id}"),
            to: status(status_id, name, category),
            asks_for_fields: false,
        }
    }

    fn asking(mut a_move: Move) -> Move {
        a_move.asks_for_fields = true;
        a_move
    }

    #[test]
    fn the_way_to_a_column() {
        let review = to("21", "3", "In Review", "indeterminate");
        let again = to("22", "3", "In Review", "indeterminate");
        let testing = to("31", "4", "Testing", "indeterminate");
        let column = ["3".to_string(), "4".to_string()];
        let way = |moves: &[Move]| way_to(moves, &column);
        assert_eq!(way(&[to("51", "6", "Done", "done")]), Way::NoSuchMove);
        assert_eq!(way(&[asking(review.clone())]), Way::AsksForFields);
        // Two moves to one status are no choice, and one that asks for a field is not offered.
        assert_eq!(way(&[review.clone(), again]), Way::Move(review.clone()));
        let one = way(&[asking(testing.clone()), review.clone()]);
        assert_eq!(one, Way::Move(review.clone()));
        let both = Way::Choose(vec![review.to.clone(), testing.to.clone()]);
        assert_eq!(way(&[review, testing]), both);
    }

    #[test]
    fn which_move_is_in_progress() {
        use Progress::*;
        let open = status("1", "Offen", "new");
        let review = status("4", "Revue", "indeterminate");
        // A site in another language: only the key of the category is the same.
        let doing = to("21", "3", "In Arbeit", "indeterminate");
        let checking = to("31", "4", "Revue", "indeterminate");
        let english = to("41", "5", "in progress", "indeterminate");
        let close = to("51", "6", "Fertig", "done");
        let go = |id: &str| Move(id.into());
        type Case<'a> = (
            &'a str,
            &'a Status,
            Vec<super::Move>,
            Option<&'a str>,
            Progress,
        );
        let cases: Vec<Case> = vec![
            ("named and there", &review, vec![], Some("4"), AlreadyThere),
            (
                "named",
                &open,
                vec![doing.clone(), checking.clone()],
                Some("4"),
                go("31"),
            ),
            (
                "named, from another status in progress",
                &review,
                vec![doing.clone()],
                Some("3"),
                go("21"),
            ),
            (
                "named, no such move",
                &open,
                vec![doing.clone()],
                Some("4"),
                NoSuchMove,
            ),
            (
                "named, asks",
                &open,
                vec![asking(doing.clone())],
                Some("3"),
                AsksForFields,
            ),
            (
                "in progress already",
                &review,
                vec![doing.clone()],
                None,
                AlreadyThere,
            ),
            (
                "one move",
                &open,
                vec![close.clone(), doing.clone()],
                None,
                go("21"),
            ),
            ("none", &open, vec![close.clone()], None, NoSuchMove),
            (
                "the one called so",
                &open,
                vec![doing.clone(), english.clone()],
                None,
                go("41"),
            ),
            (
                "several",
                &open,
                vec![doing.clone(), checking.clone()],
                None,
                Choose,
            ),
            (
                "one that asks",
                &open,
                vec![asking(doing.clone())],
                None,
                AsksForFields,
            ),
            (
                "two ways to one status",
                &open,
                vec![
                    asking(doing.clone()),
                    to("22", "3", "In Arbeit", "indeterminate"),
                ],
                None,
                go("22"),
            ),
        ];
        for (what, current, moves, wanted, expected) in cases {
            assert_eq!(
                move_to_progress(current, &moves, wanted),
                expected,
                "{what}"
            );
        }
    }

    #[tokio::test]
    async fn a_ticket_is_read_and_moved() {
        let (fake, jira) = jira(|request| match (request.method, path(request)) {
            (Method::Get, "/rest/api/3/issue/FIX-1") => ok(json!({"fields": {"status":
                {"id": "1", "name": "To Do", "statusCategory": {"key": "new"}}}})),
            (Method::Get, "/rest/api/3/issue/FIX-1/transitions") => ok(json!({"transitions": [
                {"id": "21", "name": "Start", "to": {"id": "3", "name": "In Progress",
                    "statusCategory": {"key": "indeterminate"}},
                 "fields": {"a": {"required": true, "hasDefaultValue": true}}},
                {"id": "31", "name": "Close", "to": {"id": "6", "name": "Done"},
                 "fields": {"resolution": {"required": true}}},
                {"id": "41", "name": "Never", "isAvailable": false}]})),
            (Method::Post, "/rest/api/3/issue/FIX-1/transitions") => ok(json!({})),
            other => panic!("{other:?}"),
        });
        assert_eq!(
            jira.status_of("FIX-1").await.unwrap(),
            status("1", "To Do", "new")
        );
        let moves = jira.moves("FIX-1").await.unwrap();
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].to, status("3", "In Progress", "indeterminate"));
        assert!(!moves[0].asks_for_fields && moves[1].asks_for_fields);
        jira.move_ticket("FIX-1", "21").await.unwrap();
        let sent = fake.requests().pop().unwrap().body_json().unwrap();
        assert_eq!(sent, json!({"transition": {"id": "21"}}));
        // Nothing else than a key goes into the address.
        let before = fake.requests().len();
        assert!(jira.status_of("FIX-1/../x").await.is_err());
        assert!(jira.moves("x?y").await.is_err());
        assert!(jira.move_ticket("../x", "21").await.is_err());
        assert_eq!(fake.requests().len(), before);
    }

    #[tokio::test]
    async fn no_error_shows_the_token() {
        let encoded = base64::engine::general_purpose::STANDARD.encode("bo@example.com:tok-secret");
        for code in [200, 401, 403, 500] {
            let (_, jira) = jira(move |_| HttpResponse {
                status: code,
                headers: Vec::new(),
                body: b"not JSON".to_vec(),
            });
            let mut errors = vec![
                jira.boards("x").await.map(drop),
                jira.configuration(7).await.map(drop),
                jira.tickets(7).await.map(drop),
                jira.statuses(7).await.map(drop),
                jira.status_of("FIX-1").await.map(drop),
                jira.moves("FIX-1").await.map(drop),
            ];
            if code != 200 {
                errors.push(jira.move_ticket("FIX-1", "21").await);
            }
            for error in errors {
                let error = error.unwrap_err();
                let shown = format!("{error} {error:?}");
                assert!(
                    !shown.contains("tok-secret") && !shown.contains(&encoded),
                    "{shown}"
                );
            }
        }
    }
}
