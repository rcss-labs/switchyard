//! Jira Cloud intake. Uses the enhanced search endpoint
//! `POST /rest/api/3/search/jql` (the old `/rest/api/3/search` was removed)
//! with `nextPageToken` pagination.

use crate::adf;
use crate::error::{first_read, IntakeError};
use crate::http::{
    percent_encode, refusal, send_checked, send_write, HttpClient, HttpRequest, Method, RetryPolicy,
};
use crate::source::{day, ensure_kind, Source, Token};
use async_trait::async_trait;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_proto::model::{
    ActionInput, ActionOption, ItemAction, ItemChip, ItemComment, ItemDetail, ItemFact, ItemLink,
    ItemSection, Person, SourceItem, SourceKind, Tone,
};

const SERVICE: &str = "jira";
const PAGE_SIZE: u32 = 50;
const MAX_PAGES: usize = 100;
const COMMENTS: usize = 20;
const PEOPLE: usize = 20;
/// How many tickets Jira answers in one bulk read.
const BULK: usize = 100;
const SPRINT: &str = "com.pyxis.greenhopper.jira:gh-sprint";

pub struct JiraSource {
    client: Arc<dyn HttpClient>,
    pub(crate) base_url: String,
    email: String,
    token: Token,
    jql: String,
    retry: RetryPolicy,
}

impl JiraSource {
    pub fn new(
        client: Arc<dyn HttpClient>,
        base_url: &str,
        email: &str,
        token: Token,
        jql: &str,
    ) -> Result<Self, IntakeError> {
        let base_url = base_url.trim().trim_end_matches('/').to_string();
        if !base_url.starts_with("https://") {
            return Err(IntakeError::Config(
                "jira base URL must start with https://".into(),
            ));
        }
        Ok(Self {
            client,
            base_url,
            email: email.to_string(),
            token,
            jql: jql.to_string(),
            retry: RetryPolicy::default(),
        })
    }

    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    fn auth_header(&self) -> String {
        let raw = format!("{}:{}", self.email, self.token.expose());
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(raw)
        )
    }
}

#[async_trait]
impl Source for JiraSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Jira
    }

    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let url = format!("{}/rest/api/3/search/jql", self.base_url);
        let mut items = Vec::new();
        let mut page_token: Option<String> = None;
        // Without it a poll would drop the sprint that a whole read has shown.
        let sprint_field = self.sprint_field().await;
        let mut wanted = vec![
            "summary",
            "description",
            "status",
            "updated",
            "issuetype",
            "priority",
            "labels",
        ];
        wanted.extend(sprint_field.as_deref());
        for _ in 0..MAX_PAGES {
            let mut body = json!({
                "jql": self.jql,
                "fields": wanted,
                "maxResults": PAGE_SIZE,
            });
            if let Some(token) = &page_token {
                body["nextPageToken"] = json!(token);
            }
            let request = HttpRequest::post_json(&url, &body)
                .header("Authorization", self.auth_header())
                .header("Accept", "application/json");
            let response = send_checked(self.client.as_ref(), SERVICE, request, &self.retry)
                .await
                .map_err(about_the_query)?;
            let page = response.parse_json(SERVICE)?;
            for issue in page["issues"].as_array().into_iter().flatten() {
                let mut item = self.parse_issue(issue)?;
                if let (Some(field), Some(detail)) = (&sprint_field, &mut item.detail) {
                    let fields = &issue["fields"];
                    detail.chips = chips(fields, active_sprint(&fields[field]));
                }
                items.push(item);
            }
            let next = page["nextPageToken"].as_str().map(str::to_string);
            let is_last = page["isLast"].as_bool().unwrap_or(next.is_none());
            // A repeated token would loop forever; treat it as the end.
            if is_last || next.is_none() || next == page_token {
                if items.is_empty() {
                    self.check_login().await?;
                }
                return Ok(items);
            }
            page_token = next;
        }
        Ok(items)
    }

    async fn detail(&self, item: &SourceItem) -> Result<SourceItem, IntakeError> {
        let key = self.key_of(item)?;
        // The custom fields a site has are not known beforehand, so all fields are asked for
        // but the long ones that are not shown.
        let issue = self
            .get(&format!(
                "{}/rest/api/3/issue/{key}?fields=*all,-worklog,-watches,-votes&expand=names,schema",
                self.base_url
            ))
            .await?;
        let mut read = self.parse_issue(&issue)?;
        let mut detail = self.laid_out(key, &issue).await;
        detail.actions = self.actions(key).await;
        read.id = item.id.clone();
        read.seen = item.seen;
        read.dismissed = item.dismissed;
        read.changes = item.changes.clone();
        read.session_id = item.session_id.clone();
        read.detail = Some(detail);
        Ok(read)
    }

    async fn act(&self, item: &SourceItem, action: &str, value: &str) -> Result<(), IntakeError> {
        let key = self.key_of(item)?;
        let wanted = || match value {
            "" => Err(IntakeError::Invalid(format!("{action} needs a value"))),
            value => Ok(value),
        };
        match action {
            "comment" => self.comment(item, wanted()?).await,
            "status" => {
                let transition = wanted()?;
                self.still_in(key, &item.status).await?;
                self.move_ticket(key, transition).await
            }
            "assign" => {
                let account = match wanted()? {
                    "me" => Some(self.own_account().await?),
                    "nobody" => None,
                    account => Some(account.to_string()),
                };
                let body = json!({ "accountId": account });
                self.write(Method::Put, key, "assignee", &body).await
            }
            _ => Err(IntakeError::Invalid(format!("no such action: {action}"))),
        }
    }

    async fn people(&self, item: &SourceItem, query: &str) -> Result<Vec<Person>, IntakeError> {
        let key = self.key_of(item)?;
        let found = self
            .get(&format!(
                "{}/rest/api/3/user/assignable/search?issueKey={key}&query={}&maxResults={PEOPLE}",
                self.base_url,
                percent_encode(query)
            ))
            .await?;
        let users = found.as_array().into_iter().flatten();
        Ok(users
            .filter(|u| u["active"] != false && u["accountType"] != "app")
            .filter_map(|u| {
                Some(Person {
                    id: u["accountId"].as_str()?.to_string(),
                    name: u["displayName"].as_str()?.to_string(),
                })
            })
            .take(PEOPLE)
            .collect())
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        let key = self.key_of(item)?;
        let body = json!({ "body": adf::from_markdown(body) });
        self.write(Method::Post, key, "comment", &body).await
    }
}

struct Counted<'a> {
    to: &'a mut (dyn std::io::Write + Send),
    bytes: u64,
}

impl std::io::Write for Counted<'_> {
    fn write(&mut self, part: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(part)?;
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

fn about_the_query(error: IntakeError) -> IntakeError {
    match error {
        IntakeError::Refused {
            service,
            status: 400,
            reason,
        } => IntakeError::Refused {
            service,
            status: 400,
            reason: format!(
                "{}. Check the JQL in Settings, Sources.",
                reason.trim_end_matches('.')
            ),
        },
        other => other,
    }
}

impl JiraSource {
    fn key_of<'a>(&self, item: &'a SourceItem) -> Result<&'a str, IntakeError> {
        ensure_kind(item, SourceKind::Jira)?;
        if is_issue_key(&item.external_id) {
            Ok(&item.external_id)
        } else {
            Err(IntakeError::Invalid(format!(
                "not a Jira issue key: {}",
                item.external_id
            )))
        }
    }

    /// Writes the bytes of an attachment to `to`, at most `max` of them.
    pub async fn download_attachment(
        &self,
        id: &str,
        to: &mut (dyn std::io::Write + Send),
        max: u64,
    ) -> Result<u64, IntakeError> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(IntakeError::Invalid("not a Jira attachment".into()));
        }
        // Without a redirect Jira sends the bytes itself: the token goes to no other host.
        let url = format!(
            "{}/rest/api/3/attachment/content/{id}?redirect=false",
            self.base_url
        );
        let request = HttpRequest::get(url).header("Authorization", self.auth_header());
        let mut counted = Counted { to, bytes: 0 };
        let answer = self.client.download(request, &mut counted, max).await?;
        match answer.status {
            200..=299 => Ok(counted.bytes),
            _ => Err(refusal(SERVICE, &answer)),
        }
    }

    pub(crate) async fn get(&self, url: &str) -> Result<Value, IntakeError> {
        let request = HttpRequest::get(url)
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        send_checked(self.client.as_ref(), SERVICE, request, &self.retry)
            .await?
            .parse_json(SERVICE)
    }

    /// The status of these tickets now, by key. One that is gone or may not be seen is left out.
    pub async fn statuses_of(
        &self,
        keys: &[String],
    ) -> Result<Vec<(String, TicketStatus)>, IntakeError> {
        let url = format!("{}/rest/api/3/issue/bulkfetch", self.base_url);
        let mut found = Vec::new();
        for some in keys.chunks(BULK) {
            let body = json!({"issueIdsOrKeys": some, "fields": ["status"]});
            let request = HttpRequest::post_json(&url, &body)
                .header("Authorization", self.auth_header())
                .header("Accept", "application/json");
            let read = send_checked(self.client.as_ref(), SERVICE, request, &self.retry)
                .await?
                .parse_json(SERVICE)?;
            let issues = read["issues"].as_array().into_iter().flatten();
            found.extend(issues.filter_map(|issue| {
                let key = issue["key"].as_str()?.to_string();
                Some((key, TicketStatus::read(&issue["fields"]["status"])?))
            }));
        }
        Ok(found)
    }

    pub(crate) async fn write(
        &self,
        method: Method,
        key: &str,
        part: &str,
        body: &Value,
    ) -> Result<(), IntakeError> {
        let url = format!("{}/rest/api/3/issue/{key}/{part}", self.base_url);
        let request = HttpRequest::json(method, url, body)
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        send_write(self.client.as_ref(), SERVICE, request, &self.retry).await?;
        Ok(())
    }

    /// Fails when somebody moved the ticket since the owner saw it.
    async fn still_in(&self, key: &str, shown: &str) -> Result<(), IntakeError> {
        let url = format!("{}/rest/api/3/issue/{key}?fields=status", self.base_url);
        let now = first_read(self.get(&url)).await?;
        match now["fields"]["status"]["name"].as_str() {
            Some(now) if !shown.is_empty() && now != shown => Err(IntakeError::Declined(format!(
                "{key} was changed to {now} meanwhile. Look at it and choose again."
            ))),
            _ => Ok(()),
        }
    }

    /// The account id of the login.
    pub async fn own_account(&self) -> Result<String, IntakeError> {
        let url = format!("{}/rest/api/3/myself", self.base_url);
        let me = first_read(self.get(&url)).await?;
        me["accountId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| IntakeError::BadResponse {
                service: SERVICE,
                message: "no account id".into(),
            })
    }

    /// What the account may do to this ticket. A right that cannot be asked about is taken as
    /// given: Jira then says no when it is used.
    async fn actions(&self, key: &str) -> Vec<ItemAction> {
        let base = &self.base_url;
        let rights = self
            .get(&format!(
                "{base}/rest/api/3/mypermissions?issueKey={key}\
                 &permissions=TRANSITION_ISSUES,ASSIGN_ISSUES,ADD_COMMENTS"
            ))
            .await
            .unwrap_or_default();
        let blocked = |permission: &str, words: &str| {
            (rights["permissions"][permission]["havePermission"] == false)
                .then(|| format!("Your Jira account may not {words} this ticket."))
        };
        let option = |value: &str, label: &str| ActionOption {
            value: value.into(),
            label: label.into(),
            url: None,
        };
        let action = |id: &str, label: &str, input, blocked| ItemAction {
            id: id.into(),
            label: label.into(),
            input,
            blocked,
            ..Default::default()
        };

        let moves: Vec<ActionOption> = self
            .moves(key)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|found| ActionOption {
                url: found
                    .asks_for_fields
                    .then(|| format!("{base}/browse/{key}")),
                ..option(&found.id, &found.name)
            })
            .collect();

        let mut actions = Vec::new();
        let may_move = blocked("TRANSITION_ISSUES", "change the status of");
        if may_move.is_some() || !moves.is_empty() {
            actions.push(ItemAction {
                options: moves,
                ..action("status", "Status", ActionInput::Choice, may_move)
            });
        }
        let may_assign = blocked("ASSIGN_ISSUES", "assign");
        actions.push(ItemAction {
            options: vec![option("me", "Assign to me"), option("nobody", "Unassigned")],
            ..action("assign", "Assign", ActionInput::Person, may_assign)
        });
        let may_comment = blocked("ADD_COMMENTS", "comment on");
        actions.push(action("comment", "Comment", ActionInput::Text, may_comment));
        actions
    }

    async fn laid_out(&self, key: &str, issue: &Value) -> ItemDetail {
        let fields = &issue["fields"];
        let custom_of = |id: &str| issue["schema"][id]["custom"].as_str().unwrap_or("");
        let custom = fields.as_object();
        let sprint = custom
            .into_iter()
            .flatten()
            .filter(|(id, _)| custom_of(id) == SPRINT)
            .find_map(|(_, value)| active_sprint(value));

        let name = |value: &Value, field: &str| value[field].as_str().unwrap_or("").to_string();
        let names = |value: &Value| {
            let all = value.as_array().into_iter().flatten();
            all.filter_map(|v| v["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let parent = &fields["parent"];
        let facts = [
            ("Assignee", name(&fields["assignee"], "displayName")),
            ("Reporter", name(&fields["reporter"], "displayName")),
            (
                "Parent",
                format!(
                    "{} {}",
                    name(parent, "key"),
                    name(&parent["fields"], "summary")
                )
                .trim()
                .to_string(),
            ),
            ("Due", day(&fields["duedate"])),
            ("Components", names(&fields["components"])),
            ("Fix version", names(&fields["fixVersions"])),
            ("Created", day(&fields["created"])),
            ("Updated", day(&fields["updated"])),
        ]
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(label, text)| ItemFact {
            label: label.into(),
            text,
        })
        .collect();

        let mut sections = Vec::new();
        let mut text_section = |title: &str, value: &Value| {
            let markdown = adf::to_markdown(value);
            if !markdown.is_empty() {
                sections.push(ItemSection {
                    title: title.into(),
                    markdown: Some(markdown),
                    ..Default::default()
                });
            }
        };
        text_section("Description", &fields["description"]);
        for (id, value) in custom.into_iter().flatten() {
            if id.starts_with("customfield_") && value["type"] == "doc" {
                text_section(issue["names"][id].as_str().unwrap_or(id), value);
            }
        }

        let subtasks: Vec<&Value> = fields["subtasks"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        let done = subtasks
            .iter()
            .filter(|t| t["fields"]["status"]["statusCategory"]["key"] == "done")
            .count();
        let count = format!("{done}/{}", subtasks.len());
        let rows = subtasks
            .iter()
            .map(|t| self.issue_link(name(t, "key"), t))
            .collect();
        sections.extend(links_section("Subtasks", count, rows));

        let linked: Vec<ItemLink> = fields["issuelinks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|link| {
                let (issue, way) = match link.get("outwardIssue") {
                    Some(issue) => (issue, "outward"),
                    None => (link.get("inwardIssue")?, "inward"),
                };
                let key = format!("{} {}", name(&link["type"], way), name(issue, "key"));
                Some(self.issue_link(key, issue))
            })
            .collect();
        sections.extend(links_section(
            "Linked issues",
            linked.len().to_string(),
            linked,
        ));

        let files: Vec<ItemLink> = fields["attachment"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|file| ItemLink {
                attachment_id: file["id"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
                    .map(str::to_string),
                key: None,
                title: name(file, "filename"),
                chip: file["size"].as_u64().map(|bytes| ItemChip {
                    text: size(bytes),
                    tone: Tone::Neutral,
                }),
                url: file["content"]
                    .as_str()
                    .filter(|url| is_below(url, &self.base_url))
                    .map(str::to_string),
            })
            .collect();
        sections.extend(links_section("Attachments", files.len().to_string(), files));

        sections.extend(self.comments(key, &fields["comment"]).await);

        ItemDetail {
            type_label: type_label(fields),
            chips: chips(fields, sprint),
            facts,
            sections,
            fetched_at: Some(Utc::now()),
            ..Default::default()
        }
    }

    fn issue_link(&self, shown_key: String, issue: &Value) -> ItemLink {
        let key = issue["key"].as_str().filter(|k| is_issue_key(k));
        ItemLink {
            attachment_id: None,
            title: issue["fields"]["summary"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            chip: status_chip(&issue["fields"]["status"]),
            url: key.map(|key| format!("{}/browse/{key}", self.base_url)),
            key: Some(shown_key),
        }
    }

    /// The newest comments, oldest first. The issue may hold only some of them.
    async fn comments(&self, key: &str, field: &Value) -> Option<ItemSection> {
        let mut all = field["comments"].as_array().cloned().unwrap_or_default();
        let total = field["total"].as_u64().unwrap_or(0).max(all.len() as u64);
        let mut note = None;
        if total > all.len() as u64 {
            let url = format!(
                "{}/rest/api/3/issue/{key}/comment?orderBy=-created&maxResults={COMMENTS}",
                self.base_url
            );
            match self.get(&url).await {
                Ok(page) => {
                    all = page["comments"].as_array().cloned().unwrap_or_default();
                    all.reverse();
                }
                Err(_) => note = Some("The newest comments could not be read".to_string()),
            }
        }
        let comments: Vec<ItemComment> = all[all.len().saturating_sub(COMMENTS)..]
            .iter()
            .map(|comment| ItemComment {
                author: comment["author"]["displayName"]
                    .as_str()
                    .unwrap_or("Unknown")
                    .to_string(),
                at: comment["created"].as_str().and_then(parse_jira_time),
                markdown: adf::to_markdown(&comment["body"]),
                ..Default::default()
            })
            .collect();
        let older = total.saturating_sub(comments.len() as u64);
        if note.is_none() && older > 0 {
            note = Some(match older {
                1 => "1 older comment is in Jira".to_string(),
                older => format!("{older} older comments are in Jira"),
            });
        }
        (total > 0).then(|| ItemSection {
            title: "Comments".into(),
            count: Some(total.to_string()),
            comments,
            note,
            ..Default::default()
        })
    }

    /// The custom field a site keeps its sprints in; `None` when that cannot be told, which the
    /// search then does without.
    async fn sprint_field(&self) -> Option<String> {
        let request = HttpRequest::get(format!("{}/rest/api/3/field", self.base_url))
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        let response = self.client.send(request).await.ok()?;
        let fields = response.parse_json(SERVICE).ok()?;
        let field = fields
            .as_array()?
            .iter()
            .find(|f| f["schema"]["custom"] == SPRINT)?;
        field["id"].as_str().map(str::to_string)
    }

    /// Jira answers a search with a wrong login as one that found nothing.
    async fn check_login(&self) -> Result<(), IntakeError> {
        let request = HttpRequest::get(format!("{}/rest/api/3/myself", self.base_url))
            .header("Authorization", self.auth_header())
            .header("Accept", "application/json");
        match self.client.send(request).await?.status {
            401 => Err(IntakeError::Login { service: SERVICE }),
            _ => Ok(()),
        }
    }

    fn parse_issue(&self, issue: &Value) -> Result<SourceItem, IntakeError> {
        let key = issue["key"]
            .as_str()
            .filter(|k| is_issue_key(k))
            .ok_or_else(|| IntakeError::BadResponse {
                service: SERVICE,
                message: "issue without a valid key".into(),
            })?;
        let fields = &issue["fields"];
        let updated_at = fields["updated"]
            .as_str()
            .and_then(parse_jira_time)
            .unwrap_or_else(Utc::now);
        Ok(SourceItem {
            id: format!("jira:{key}"),
            source: SourceKind::Jira,
            external_id: key.to_string(),
            url: format!("{}/browse/{key}", self.base_url),
            title: fields["summary"].as_str().unwrap_or("").to_string(),
            body: adf::to_markdown(&fields["description"]),
            status: fields["status"]["name"].as_str().unwrap_or("").to_string(),
            seen: false,
            dismissed: false,
            changes: Vec::new(),
            session_id: None,
            detail: Some(ItemDetail {
                type_label: type_label(fields),
                chips: chips(fields, None),
                ..Default::default()
            }),
            updated_at,
        })
    }
}

/// Jira timestamps look like `2024-05-01T10:00:00.000+0200`.
pub(crate) fn parse_jira_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.3f%z")
        .or_else(|_| DateTime::parse_from_rfc3339(text))
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// `PROJ-123`: guards the URL path against injected segments.
pub(crate) fn is_issue_key(key: &str) -> bool {
    let Some((project, number)) = key.rsplit_once('-') else {
        return false;
    };
    !project.is_empty()
        && project
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && project
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

fn active_sprint(sprints: &Value) -> Option<&str> {
    let mut all = sprints.as_array().into_iter().flatten();
    all.find(|sprint| sprint["state"] == "active")?["name"].as_str()
}

/// Whether `url` is on the site of `base`, in whatever case the two are written.
fn is_below(url: &str, base: &str) -> bool {
    url.split_at_checked(base.len())
        .is_some_and(|(start, rest)| start.eq_ignore_ascii_case(base) && rest.starts_with('/'))
}

pub(crate) fn type_label(fields: &Value) -> String {
    fields["issuetype"]["name"]
        .as_str()
        .unwrap_or("Issue")
        .to_string()
}

pub(crate) fn status_chip(status: &Value) -> Option<ItemChip> {
    let tone = match status["statusCategory"]["key"].as_str() {
        Some("indeterminate") => Tone::Info,
        Some("done") => Tone::Good,
        _ => Tone::Neutral,
    };
    let text = status["name"].as_str()?.to_string();
    Some(ItemChip { text, tone })
}

/// The status of a ticket as an item holds it: its name, and the chip that tells the category.
#[derive(Debug, Clone, PartialEq)]
pub struct TicketStatus {
    pub name: String,
    pub chip: ItemChip,
}

impl TicketStatus {
    pub(crate) fn read(status: &Value) -> Option<Self> {
        let chip = status_chip(status)?;
        Some(Self {
            name: chip.text.clone(),
            chip,
        })
    }

    pub fn put_into(&self, item: &mut SourceItem) {
        if let Some(detail) = &mut item.detail {
            detail.chips.retain(|chip| chip.text != item.status);
            detail.chips.insert(0, self.chip.clone());
        }
        item.status = self.name.clone();
    }

    pub fn is_over(&self) -> bool {
        over(&self.name, Some(&self.chip))
    }
}

/// Nothing is left to do for the ticket: its status is of Jira's category "done", which most
/// workflows also give to a cancelled one, or it is called done or cancelled.
pub fn is_over(item: &SourceItem) -> bool {
    let chips = item.detail.iter().flat_map(|detail| &detail.chips);
    let mut of_status = chips.filter(|chip| chip.text == item.status);
    over(&item.status, of_status.next())
}

fn over(name: &str, chip: Option<&ItemChip>) -> bool {
    let called = ["done", "cancelled", "canceled"];
    chip.is_some_and(|chip| chip.tone == Tone::Good)
        || called.iter().any(|word| name.eq_ignore_ascii_case(word))
}

/// Status, priority, sprint and labels.
fn chips(fields: &Value, sprint: Option<&str>) -> Vec<ItemChip> {
    let plain = |text: &str| ItemChip {
        text: text.to_string(),
        tone: Tone::Neutral,
    };
    let labels = fields["labels"].as_array().into_iter().flatten();
    status_chip(&fields["status"])
        .into_iter()
        .chain(fields["priority"]["name"].as_str().map(plain))
        .chain(sprint.map(plain))
        .chain(labels.filter_map(Value::as_str).map(plain))
        .collect()
}

fn links_section(title: &str, count: String, links: Vec<ItemLink>) -> Option<ItemSection> {
    (!links.is_empty()).then(|| ItemSection {
        title: title.into(),
        count: Some(count),
        links,
        ..Default::default()
    })
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        // Above this the kilobytes would round to 1000.
        1_000..999_500 => format!("{:.0} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpResponse};

    #[tokio::test]
    async fn an_attachment_is_read_from_the_site_without_a_redirect_elsewhere() {
        let fake = Arc::new(FakeHttp::new(|req| {
            match req.url.ends_with("/10001?redirect=false") {
                true => HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"the bytes".to_vec(),
                },
                false => {
                    HttpResponse::json(404, &json!({"errorMessages": ["No such attachment."]}))
                }
            }
        }));
        let jira = source(fake.clone());
        let mut bytes = Vec::new();
        let n = jira
            .download_attachment("10001", &mut bytes, 100)
            .await
            .unwrap();
        assert_eq!((n, bytes.as_slice()), (9, &b"the bytes"[..]));
        let asked = &fake.requests()[0];
        assert_eq!(
            asked.url,
            "https://example.atlassian.net/rest/api/3/attachment/content/10001?redirect=false"
        );
        assert!(asked.header_value("Authorization").is_some());

        let too_large = jira.download_attachment("10001", &mut Vec::new(), 8).await;
        assert!(too_large.unwrap_err().to_string().contains("larger"));
        let gone = jira.download_attachment("7", &mut Vec::new(), 100).await;
        assert!(gone
            .unwrap_err()
            .to_string()
            .contains("No such attachment."));
        // Nothing else than a number goes into the address.
        assert!(jira
            .download_attachment("../x", &mut Vec::new(), 100)
            .await
            .is_err());
        assert_eq!(fake.requests().len(), 3);
    }

    fn issue(key: &str, summary: &str) -> Value {
        json!({
            "key": key,
            "fields": {
                "summary": summary,
                "status": {"name": "In Progress"},
                "updated": "2024-05-01T10:00:00.000+0200",
                "description": {"type": "doc", "version": 1, "content": [
                    {"type": "paragraph", "content": [{"type": "text", "text": "first"}]},
                    {"type": "paragraph", "content": [
                        {"type": "text", "text": "second "},
                        {"type": "mention", "attrs": {"text": "@bob"}}]}
                ]}
            }
        })
    }

    fn source(fake: Arc<FakeHttp>) -> JiraSource {
        JiraSource::new(
            fake,
            "https://example.atlassian.net/",
            "me@example.com",
            Token::new("tok-secret"),
            "assignee = currentUser()",
        )
        .unwrap()
    }

    #[tokio::test]
    async fn poll_uses_enhanced_search_and_follows_next_page_token() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.ends_with("/rest/api/3/field") {
                return HttpResponse::json(200, &json!([]));
            }
            let body = req.body_json().unwrap();
            if body.get("nextPageToken").is_none() {
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-1", "one")], "nextPageToken": "p2", "isLast": false}),
                )
            } else {
                assert_eq!(body["nextPageToken"], "p2");
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-2", "two")], "isLast": true}),
                )
            }
        }));
        let items = source(fake.clone()).poll().await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].external_id, "DO-1");
        assert_eq!(items[0].url, "https://example.atlassian.net/browse/DO-1");
        assert_eq!(items[0].status, "In Progress");
        assert_eq!(items[0].body, "first\n\nsecond @bob");
        assert_eq!(
            items[0].updated_at.to_rfc3339(),
            "2024-05-01T08:00:00+00:00"
        );
        let mut requests = fake.requests();
        requests.retain(|r| !r.url.ends_with("/rest/api/3/field"));
        assert!(requests[0].url.ends_with("/rest/api/3/search/jql"));
        assert_eq!(
            requests[0].body_json().unwrap()["jql"],
            "assignee = currentUser()"
        );
        assert!(requests[0].body_json().unwrap()["fields"].is_array());
    }

    #[tokio::test]
    async fn token_only_appears_in_authorization_header() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
        }));
        source(fake.clone()).poll().await.unwrap();
        let request = &fake.requests()[1];
        assert!(!request.url.contains("tok-secret"));
        assert!(!String::from_utf8_lossy(request.body.as_ref().unwrap()).contains("tok-secret"));
        let auth = request.header_value("authorization").unwrap();
        let encoded = auth.strip_prefix("Basic ").unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(decoded, b"me@example.com:tok-secret");
    }

    #[tokio::test]
    async fn repeated_page_token_does_not_loop_forever() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(
                200,
                &json!({"issues": [issue("DO-1", "x")], "nextPageToken": "same", "isLast": false}),
            )
        }));
        let items = source(fake.clone()).poll().await.unwrap();
        assert_eq!(searches(&fake), 2);
        assert_eq!(items.len(), 2);
    }

    #[tokio::test]
    async fn poll_retries_on_429() {
        let first = std::sync::atomic::AtomicBool::new(true);
        let fake = Arc::new(FakeHttp::new(move |req| {
            if req.url.ends_with("/search/jql")
                && first.swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                HttpResponse::json(429, &json!({})).with_header("Retry-After", "0")
            } else {
                HttpResponse::json(
                    200,
                    &json!({"issues": [issue("DO-1", "x")], "isLast": true}),
                )
            }
        }));
        assert_eq!(source(fake.clone()).poll().await.unwrap().len(), 1);
        assert_eq!(searches(&fake), 2);
    }

    fn searches(fake: &FakeHttp) -> usize {
        let requests = fake.requests();
        requests
            .iter()
            .filter(|r| r.url.ends_with("/search/jql"))
            .count()
    }

    #[tokio::test]
    async fn comment_posts_adf_to_issue() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(201, &json!({"id": "1"}))
        }));
        let src = source(fake.clone());
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        src.comment(&item, "done\n\n🤖 via Switchyard")
            .await
            .unwrap();
        let request = &fake.requests()[0];
        assert_eq!(
            request.url,
            "https://example.atlassian.net/rest/api/3/issue/DO-7/comment"
        );
        let body = request.body_json().unwrap();
        assert_eq!(body["body"]["type"], "doc");
        assert_eq!(adf::to_markdown(&body["body"]), "done\n\n🤖 via Switchyard");
    }

    #[tokio::test]
    async fn comment_rejects_keys_that_could_alter_the_path() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(201, &json!({}))));
        let src = source(fake.clone());
        let mut item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        item.external_id = "DO-7/../../x".into();
        assert!(src.comment(&item, "x").await.is_err());
        assert!(fake.requests().is_empty());
    }

    #[tokio::test]
    async fn a_refused_query_says_what_jira_said() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(
                400,
                &json!({"errorMessages": ["Error in the JQL Query: x"]}),
            )
        }));
        let error = source(fake).poll().await.unwrap_err().to_string();
        assert_eq!(
            error,
            "jira returned HTTP 400: Error in the JQL Query: x. Check the JQL in Settings, Sources."
        );
    }

    /// With a wrong login Jira finds nothing and reports no error.
    #[tokio::test]
    async fn an_empty_answer_to_a_wrong_login_is_an_error() {
        let fake = Arc::new(FakeHttp::new(|req| {
            if req.url.ends_with("/rest/api/3/myself") {
                assert!(req.header_value("authorization").is_some());
                HttpResponse::json(401, &json!({}))
            } else {
                HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
            }
        }));
        let error = source(fake).poll().await.unwrap_err().to_string();
        assert!(
            error.contains("did not accept the email or the token"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn an_empty_answer_to_a_good_login_is_no_error() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(200, &json!({"issues": [], "isLast": true}))
        }));
        assert!(source(fake).poll().await.unwrap().is_empty());
    }

    fn paragraph(text: &str) -> Value {
        json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
    }

    fn status(name: &str, category: &str) -> Value {
        json!({"name": name, "statusCategory": {"key": category}})
    }

    fn comment(n: usize) -> Value {
        json!({"author": {"displayName": format!("Person {n}")},
            "created": "2024-05-01T10:00:00.000+0000", "body": paragraph(&format!("comment {n}"))})
    }

    fn full_issue() -> Value {
        let mut issue = issue("DO-7", "Retry uploads");
        let fields = &mut issue["fields"];
        for (name, value) in [
            ("issuetype", json!({"name": "Story"})),
            ("status", status("In Progress", "indeterminate")),
            ("priority", json!({"name": "High"})),
            ("labels", json!(["upload"])),
            ("assignee", json!({"displayName": "Dana"})),
            ("reporter", json!({"displayName": "Noam"})),
            (
                "parent",
                json!({"key": "DO-1", "fields": {"summary": "Uploads"}}),
            ),
            ("duedate", json!("2024-05-09")),
            ("components", json!([{"name": "api"}, {"name": "web"}])),
            ("fixVersions", json!([{"name": "1.4"}])),
            ("created", json!("2024-04-02T10:00:00.000+0000")),
            (
                "customfield_10020",
                json!([
                {"name": "Sprint 1", "state": "closed"}, {"name": "Sprint 2", "state": "active"}]),
            ),
            ("customfield_10030", paragraph("It retries three times.")),
            ("customfield_10031", json!(null)),
            ("customfield_10032", json!("a plain value")),
            (
                "subtasks",
                json!([
                {"key": "DO-8", "fields": {"summary": "Back off", "status": status("Done", "done")}},
                {"key": "DO-9", "fields": {"summary": "Log", "status": status("To Do", "new")}}]),
            ),
            (
                "issuelinks",
                json!([
                {"type": {"outward": "blocks", "inward": "is blocked by"},
                 "outwardIssue": {"key": "DO-130", "fields": {"summary": "Release",
                    "status": status("To Do", "new")}}},
                {"type": {"outward": "blocks", "inward": "is blocked by"},
                 "inwardIssue": {"key": "DO-2", "fields": {"summary": "Storage",
                    "status": status("Done", "done")}}}]),
            ),
            (
                "attachment",
                json!([{"id": "10001", "filename": "trace.log", "size": 12800,
                "content": "https://example.atlassian.net/rest/api/3/attachment/content/1"}]),
            ),
            (
                "comment",
                json!({"total": 2, "comments": [comment(1), comment(2)]}),
            ),
        ] {
            fields[name] = value;
        }
        issue["names"] = json!({"customfield_10020": "Sprint",
            "customfield_10030": "Acceptance criteria", "customfield_10031": "Steps"});
        issue["schema"] = json!({"customfield_10020":
            {"type": "array", "custom": "com.pyxis.greenhopper.jira:gh-sprint"}});
        issue
    }

    async fn read(issue: Value) -> (SourceItem, Arc<FakeHttp>) {
        let fake = Arc::new(FakeHttp::new(move |_| HttpResponse::json(200, &issue)));
        let src = source(fake.clone());
        let item = src
            .parse_issue(&super::tests::issue("DO-7", "old title"))
            .unwrap();
        (src.detail(&item).await.unwrap(), fake)
    }

    fn chip(chip: &ItemChip) -> (&str, Tone) {
        (chip.text.as_str(), chip.tone)
    }

    fn rows(section: &ItemSection) -> Vec<(Option<&str>, &str, Option<&str>)> {
        section
            .links
            .iter()
            .map(|l| {
                (
                    l.key.as_deref(),
                    l.title.as_str(),
                    l.chip.as_ref().map(|c| c.text.as_str()),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn a_ticket_is_laid_out_as_in_jira() {
        let (item, fake) = read(full_issue()).await;
        let url = &fake.requests()[0].url;
        assert!(url.contains("/rest/api/3/issue/DO-7?"), "{url}");
        assert!(url.contains("expand=names,schema"), "{url}");
        assert_eq!(item.title, "Retry uploads");
        assert_eq!(item.status, "In Progress");
        assert_eq!(item.body, "first\n\nsecond @bob");
        let detail = item.detail.unwrap();
        assert_eq!(detail.type_label, "Story");
        assert!(detail.fetched_at.is_some());
        let chips: Vec<_> = detail.chips.iter().map(chip).collect();
        assert_eq!(
            chips,
            [
                ("In Progress", Tone::Info),
                ("High", Tone::Neutral),
                ("Sprint 2", Tone::Neutral),
                ("upload", Tone::Neutral)
            ]
        );
        let facts: Vec<_> = detail
            .facts
            .iter()
            .map(|f| (f.label.as_str(), f.text.as_str()))
            .collect();
        assert_eq!(
            facts,
            [
                ("Assignee", "Dana"),
                ("Reporter", "Noam"),
                ("Parent", "DO-1 Uploads"),
                ("Due", "9 May 2024"),
                ("Components", "api, web"),
                ("Fix version", "1.4"),
                ("Created", "2 Apr 2024"),
                ("Updated", "1 May 2024"),
            ]
        );
        let titles: Vec<_> = detail
            .sections
            .iter()
            .map(|s| (s.title.as_str(), s.count.as_deref()))
            .collect();
        assert_eq!(
            titles,
            [
                ("Description", None),
                ("Acceptance criteria", None),
                ("Subtasks", Some("1/2")),
                ("Linked issues", Some("2")),
                ("Attachments", Some("1")),
                ("Comments", Some("2")),
            ]
        );
        assert_eq!(
            detail.sections[1].markdown.as_deref(),
            Some("It retries three times.")
        );
        assert_eq!(
            rows(&detail.sections[2]),
            [
                (Some("DO-8"), "Back off", Some("Done")),
                (Some("DO-9"), "Log", Some("To Do"))
            ]
        );
        assert_eq!(
            rows(&detail.sections[3]),
            [
                (Some("blocks DO-130"), "Release", Some("To Do")),
                (Some("is blocked by DO-2"), "Storage", Some("Done"))
            ]
        );
        assert_eq!(
            detail.sections[3].links[0].url.as_deref(),
            Some("https://example.atlassian.net/browse/DO-130")
        );
        assert_eq!(
            rows(&detail.sections[4]),
            [(None, "trace.log", Some("13 KB"))]
        );
        assert_eq!(
            detail.sections[4].links[0].attachment_id.as_deref(),
            Some("10001")
        );
        let comments = &detail.sections[5].comments;
        assert_eq!(comments[0].author, "Person 1");
        assert_eq!(comments[1].markdown, "comment 2");
        assert!(detail.sections[5].note.is_none());
    }

    #[tokio::test]
    async fn an_almost_empty_ticket_has_no_empty_parts() {
        let issue = json!({"key": "DO-7", "fields": {"summary": "s", "status": status("To Do", "new"),
            "description": null, "comment": {"total": 0, "comments": []}, "subtasks": []}});
        let (item, _) = read(issue).await;
        assert_eq!(item.body, "");
        let detail = item.detail.unwrap();
        assert_eq!(detail.type_label, "Issue");
        assert_eq!(
            detail.chips.iter().map(chip).collect::<Vec<_>>(),
            [("To Do", Tone::Neutral)]
        );
        assert!(detail
            .facts
            .iter()
            .all(|f| f.label == "Updated" || f.label == "Created"));
        assert!(detail.sections.is_empty(), "{:?}", detail.sections);
    }

    #[tokio::test]
    async fn only_the_last_20_comments_are_shown() {
        let all: Vec<Value> = (1..=25).map(comment).collect();
        let mut whole = issue("DO-7", "t");
        whole["fields"]["comment"] = json!({"total": 25, "comments": all});
        // Jira may answer fewer comments than there are: then the newest are asked for.
        let mut cut = issue("DO-7", "t");
        cut["fields"]["comment"] = json!({"total": 25, "comments": [comment(1)]});
        for answer in [whole, cut] {
            let fake = Arc::new(FakeHttp::new(move |req| {
                if req.url.contains("/comment?") {
                    assert!(req.url.contains("orderBy=-created"), "{}", req.url);
                    let newest: Vec<Value> = (6..=25).rev().map(comment).collect();
                    HttpResponse::json(200, &json!({"comments": newest}))
                } else {
                    HttpResponse::json(200, &answer)
                }
            }));
            let src = source(fake);
            let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
            let detail = src.detail(&item).await.unwrap().detail.unwrap();
            let section = detail.sections.last().unwrap();
            assert_eq!(section.count.as_deref(), Some("25"));
            assert_eq!(
                section.note.as_deref(),
                Some("5 older comments are in Jira")
            );
            assert_eq!(section.comments.len(), 20);
            assert_eq!(section.comments[0].markdown, "comment 6");
            assert_eq!(section.comments[19].markdown, "comment 25");
        }
    }

    #[tokio::test]
    async fn a_poll_already_says_type_status_and_priority() {
        let mut one = issue("DO-1", "one");
        one["fields"]["issuetype"] = json!({"name": "Bug"});
        one["fields"]["status"] = status("Done", "done");
        one["fields"]["priority"] = json!({"name": "Low"});
        let fake = Arc::new(FakeHttp::new(move |_| {
            HttpResponse::json(200, &json!({"issues": [one], "isLast": true}))
        }));
        let item = source(fake.clone()).poll().await.unwrap().remove(0);
        let asked = fake.requests()[1].body_json().unwrap()["fields"].to_string();
        assert!(
            asked.contains("issuetype") && asked.contains("priority"),
            "{asked}"
        );
        let detail = item.detail.unwrap();
        assert_eq!(detail.type_label, "Bug");
        assert!(detail.fetched_at.is_none() && detail.sections.is_empty());
        assert_eq!(
            detail.chips.iter().map(chip).collect::<Vec<_>>(),
            [("Done", Tone::Good), ("Low", Tone::Neutral)]
        );
    }

    fn transition(id: &str, to: &str, fields: Value) -> Value {
        json!({"id": id, "name": to, "isAvailable": true, "to": {"name": to}, "fields": fields})
    }

    fn may(transition: bool, assign: bool, comment: bool) -> Value {
        json!({"permissions": {
            "TRANSITION_ISSUES": {"havePermission": transition},
            "ASSIGN_ISSUES": {"havePermission": assign},
            "ADD_COMMENTS": {"havePermission": comment}}})
    }

    async fn actions(transitions: Value, rights: Value) -> Vec<ItemAction> {
        let fake = Arc::new(FakeHttp::new(move |req| {
            if req.url.contains("/transitions?expand=transitions.fields") {
                HttpResponse::json(200, &json!({"transitions": transitions}))
            } else if req
                .url
                .contains("/mypermissions?issueKey=DO-7&permissions=")
            {
                HttpResponse::json(200, &rights)
            } else {
                HttpResponse::json(200, &issue("DO-7", "t"))
            }
        }));
        let src = source(fake);
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        src.detail(&item).await.unwrap().detail.unwrap().actions
    }

    #[tokio::test]
    async fn a_ticket_offers_its_transitions_assigning_and_commenting() {
        let listed = json!([
            transition("11", "Done", json!({})),
            transition("21", "Blocked", json!({"resolution": {"required": true}})),
            transition(
                "31",
                "Review",
                json!({"x": {"required": true, "hasDefaultValue": true}})
            ),
        ]);
        let found = actions(listed, may(true, true, true)).await;
        let ids: Vec<_> = found.iter().map(|a| (a.id.as_str(), a.input)).collect();
        assert_eq!(
            ids,
            [
                ("status", ActionInput::Choice),
                ("assign", ActionInput::Person),
                ("comment", ActionInput::Text)
            ]
        );
        let options: Vec<_> = found[0]
            .options
            .iter()
            .map(|o| (o.value.as_str(), o.label.as_str(), o.url.as_deref()))
            .collect();
        assert_eq!(
            options,
            [
                ("11", "Done", None),
                (
                    "21",
                    "Blocked",
                    Some("https://example.atlassian.net/browse/DO-7")
                ),
                ("31", "Review", None),
            ]
        );
        let people: Vec<_> = found[1].options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(people, ["me", "nobody"]);
        assert!(found.iter().all(|a| a.blocked.is_none()));
    }

    #[tokio::test]
    async fn what_the_account_may_not_do_is_said_at_the_action() {
        let found = actions(json!([]), may(false, false, true)).await;
        let blocked: Vec<_> = found
            .iter()
            .map(|a| (a.id.as_str(), a.blocked.is_some()))
            .collect();
        assert_eq!(
            blocked,
            [("status", true), ("assign", true), ("comment", false)]
        );
    }

    /// Runs an action on DO-7, whose status at Jira is `now`; answers the writes made.
    async fn act(
        now: &'static str,
        action: &str,
        value: &str,
    ) -> (
        Result<(), IntakeError>,
        Vec<(crate::http::Method, String, Value)>,
    ) {
        let fake = Arc::new(FakeHttp::new(move |req| {
            if req.method != crate::http::Method::Get {
                HttpResponse::json(204, &json!(null))
            } else if req.url.ends_with("/myself") {
                HttpResponse::json(200, &json!({"accountId": "acc-me"}))
            } else {
                HttpResponse::json(200, &json!({"fields": {"status": {"name": now}}}))
            }
        }));
        let src = source(fake.clone());
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        let answer = src.act(&item, action, value).await;
        let writes = fake
            .requests()
            .into_iter()
            .filter(|r| r.method != crate::http::Method::Get)
            .map(|r| {
                let path = r.url.split("/issue/DO-7/").nth(1).unwrap().to_string();
                (r.method, path, r.body_json().unwrap())
            })
            .collect();
        (answer, writes)
    }

    #[tokio::test]
    async fn each_action_writes_once_what_it_says() {
        use crate::http::Method::{Post, Put};
        let (answer, writes) = act("In Progress", "status", "11").await;
        answer.unwrap();
        assert_eq!(
            writes,
            [(
                Post,
                "transitions".into(),
                json!({"transition": {"id": "11"}})
            )]
        );
        for (value, account) in [
            ("me", json!("acc-me")),
            ("nobody", json!(null)),
            ("acc-7", json!("acc-7")),
        ] {
            let (answer, writes) = act("x", "assign", value).await;
            answer.unwrap();
            assert_eq!(
                writes,
                [(Put, "assignee".into(), json!({"accountId": account}))]
            );
        }
        let (answer, writes) = act("x", "comment", "**ok**").await;
        answer.unwrap();
        assert_eq!(
            writes[0].2["body"]["content"][0]["content"][0]["marks"][0]["type"],
            "strong"
        );
    }

    #[tokio::test]
    async fn a_status_somebody_else_changed_meanwhile_is_not_overwritten() {
        let (answer, writes) = act("Done", "status", "11").await;
        let error = answer.unwrap_err().to_string();
        assert!(error.contains("changed to Done"), "{error}");
        assert!(writes.is_empty());
    }

    #[tokio::test]
    async fn people_are_searched_among_the_assignable_without_apps() {
        let fake = Arc::new(FakeHttp::new(|_| {
            HttpResponse::json(
                200,
                &json!([
                    {"accountId": "a1", "displayName": "Dana", "active": true,
                     "accountType": "atlassian"},
                    {"accountId": "a2", "displayName": "Robot", "active": true,
                     "accountType": "app"},
                    {"accountId": "a3", "displayName": "Gone", "active": false}
                ]),
            )
        }));
        let src = source(fake.clone());
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        let found = src.people(&item, "da na&x").await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].id.as_str(), found[0].name.as_str()),
            ("a1", "Dana")
        );
        let url = &fake.requests()[0].url;
        assert!(
            url.contains("/rest/api/3/user/assignable/search?issueKey=DO-7&query=da%20na%26x"),
            "{url}"
        );
    }

    #[test]
    fn rejects_non_https_base_url() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
        assert!(JiraSource::new(fake, "http://x", "a", Token::new("t"), "j").is_err());
    }

    #[tokio::test]
    async fn a_poll_knows_the_sprint_as_the_whole_read_does() {
        let mut one = issue("DO-1", "one");
        one["fields"]["customfield_10020"] = json!([{"name": "Sprint 2", "state": "active"}]);
        let fake = Arc::new(FakeHttp::new(move |req| {
            if req.url.ends_with("/rest/api/3/field") {
                HttpResponse::json(
                    200,
                    &json!([{"id": "summary", "schema": {"type": "string"}},
                        {"id": "customfield_10020",
                         "schema": {"custom": "com.pyxis.greenhopper.jira:gh-sprint"}}]),
                )
            } else {
                let fields = req.body_json().unwrap()["fields"].to_string();
                assert!(fields.contains("customfield_10020"), "{fields}");
                HttpResponse::json(200, &json!({"issues": [one], "isLast": true}))
            }
        }));
        let item = source(fake).poll().await.unwrap().remove(0);
        let chips = item.detail.unwrap().chips;
        assert_eq!(
            chips.iter().map(chip).collect::<Vec<_>>(),
            [("In Progress", Tone::Neutral), ("Sprint 2", Tone::Neutral)]
        );
    }

    #[tokio::test]
    async fn an_attachment_of_the_site_in_other_letters_keeps_its_link() {
        let mut one = issue("DO-7", "t");
        one["fields"]["attachment"] = json!([
            {"filename": "a", "size": 999_999,
             "content": "https://Example.Atlassian.net/rest/api/3/attachment/content/1"},
            {"filename": "b", "size": 999_000,
             "content": "https://example.atlassian.net.evil.test/x"}]);
        let (item, _) = read(one).await;
        let files = &item.detail.unwrap().sections[1].links;
        assert!(files[0].url.is_some());
        assert!(files[1].url.is_none());
        let sizes: Vec<_> = files
            .iter()
            .map(|f| f.chip.as_ref().unwrap().text.as_str())
            .collect();
        assert_eq!(sizes, ["1.0 MB", "999 KB"]);
    }

    #[tokio::test]
    async fn a_ticket_that_cannot_be_read_first_is_not_written_to() {
        let fake = Arc::new(FakeHttp::new(|_| HttpResponse::json(502, &json!({}))));
        let src = source(fake.clone());
        let item = src.parse_issue(&issue("DO-7", "t")).unwrap();
        let answer = src.act(&item, "status", "11").await;
        assert!(matches!(answer, Err(IntakeError::NotSent(_))), "{answer:?}");
        assert_eq!(fake.requests().len(), 1);
    }
}
