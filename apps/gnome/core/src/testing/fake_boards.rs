//! `boards.*` of the fake Core (docs/api.md, "Jira boards"): two made-up boards. A send stays
//! where `answer` puts it; a test changes it in `views` and pushes `boards_changed`.

use super::fake_core::FakeData;
use serde_json::{json, Value};
use switchyard_proto::*;

type Answer = Result<Value, (i64, String)>;

#[derive(Debug, Clone)]
pub struct FakeBoards {
    pub views: Vec<BoardView>,
    pub available: Vec<BoardInfo>,
    pub statuses: Vec<BoardStatus>,
    /// `boards.statuses` fails with these words.
    pub statuses_error: Option<String>,
    /// The session of the agent that the next sent ticket has already.
    pub existing_agent: Option<String>,
    /// The Core also has `board_moves`.
    pub moves: bool,
    /// `boards.move` asks for one of these until it is called with exactly one of them.
    pub move_choose: Vec<BoardStatus>,
    /// `boards.move` is refused with these words.
    pub move_refusal: Option<String>,
}

/// A Core with `jira_boards` and two chosen boards.
pub fn enable_boards(data: &mut FakeData) {
    let ticket = |key: &str, title: &str, status: &str, who: Option<(&str, &str)>| BoardTicket {
        key: key.into(),
        title: title.into(),
        url: format!("https://jira.example.com/browse/{key}"),
        status: status.into(),
        type_label: "Bug".into(),
        priority: Some("High".into()),
        assignee: who.map(|(_, name)| name.into()),
        assignee_id: who.map(|(id, _)| id.into()),
        session_id: None,
    };
    let column = |name: &str, tickets: Vec<BoardTicket>| BoardColumn {
        name: name.into(),
        status_ids: vec![name.into()],
        tickets,
    };
    let view = |id: u64, name: &str, columns: Vec<BoardColumn>| BoardView {
        id,
        name: name.into(),
        kind: "scrum".into(),
        sprint: Some(format!("Sprint {id}")),
        columns,
        sends: vec![],
        me: Some("acc-me".into()),
        read_at: Some(chrono::Utc::now()),
        problem: None,
        more: false,
    };
    let bo = Some(("acc-bo", "Bo Example"));
    let me = Some(("acc-me", "Sam Sample"));
    let views = vec![
        view(
            1,
            "Platform board",
            vec![
                column(
                    "To Do",
                    vec![
                        ticket("FIX-1", "Fix <b>login</b> & more", "To Do", bo),
                        ticket("FIX-2", "Rotate keys", "To Do", me),
                    ],
                ),
                column("Done", vec![ticket("FIX-3", "Old work", "Done", None)]),
            ],
        ),
        view(
            2,
            "Web board",
            vec![column(
                "To Do",
                vec![ticket("WEB-1", "New page", "To Do", bo)],
            )],
        ),
    ];
    data.settings.jira_base_url = "https://jira.example.com".into();
    data.settings.jira_boards = views
        .iter()
        .map(|v| JiraBoardChoice {
            id: v.id,
            name: v.name.clone(),
            in_progress: None,
        })
        .collect();
    let info = |id: u64, name: &str| BoardInfo {
        id,
        name: name.into(),
        kind: "scrum".into(),
        project: Some("FIX".into()),
    };
    data.boards = Some(FakeBoards {
        views,
        available: vec![
            info(1, "Platform board"),
            info(2, "Web board"),
            info(3, "Ops board"),
        ],
        statuses: vec![BoardStatus {
            id: "31".into(),
            name: "In Progress".into(),
        }],
        existing_agent: None,
        statuses_error: None,
        moves: false,
        move_choose: vec![],
        move_refusal: None,
    });
}

pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Answer> {
    let fake = data.boards.as_mut()?;
    let board = params.get("board_id").or_else(|| params.get("id"));
    let board = board.and_then(Value::as_u64).unwrap_or_default();
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let missing = || Err((error_code::INVALID_PARAMS, "no such board".to_string()));
    Some(match name {
        method::BOARDS_LIST => Ok(json!(fake.views)),
        method::BOARDS_AVAILABLE => {
            let query = params.get("query").and_then(Value::as_str).unwrap_or("");
            let query = query.to_lowercase();
            let boards: Vec<_> = fake
                .available
                .iter()
                .filter(|b| b.name.to_lowercase().contains(&query))
                .collect();
            Ok(json!({"boards": boards, "more": false}))
        }
        method::BOARDS_STATUSES => match &fake.statuses_error {
            Some(words) => Err((error_code::INTERNAL, words.clone())),
            None => Ok(json!(fake.statuses)),
        },
        method::BOARDS_REFRESH => match fake.views.iter().find(|v| v.id == board) {
            Some(view) => Ok(json!(view)),
            None => missing(),
        },
        method::BOARDS_SEND | method::BOARDS_RETRY => {
            let Some(view) = fake.views.iter_mut().find(|v| v.id == board) else {
                return Some(missing());
            };
            let title = view
                .columns
                .iter()
                .flat_map(|c| &c.tickets)
                .find(|t| t.key == key)
                .map_or_else(String::new, |t| t.title.clone());
            let existing = fake.existing_agent.clone();
            let send = BoardSend {
                key: key.into(),
                title,
                step: match existing {
                    Some(_) => SendStep::Start,
                    None => SendStep::Move,
                },
                state: match existing {
                    Some(_) => SendState::Started,
                    None => SendState::Running,
                },
                problem: None,
                session_id: existing,
                suggestion: None,
            };
            view.sends.retain(|s| s.key != key);
            view.sends.push(send.clone());
            events.push(Event::BoardsChanged { id: board });
            Ok(json!(send))
        }
        method::BOARDS_REMOVE => {
            for view in fake.views.iter_mut().filter(|v| v.id == board) {
                view.sends.retain(|s| s.key != key);
            }
            events.push(Event::BoardsChanged { id: board });
            Ok(json!({}))
        }
        method::BOARDS_MOVE => {
            if let Some(words) = &fake.move_refusal {
                return Some(Err((error_code::CONFLICT, words.clone())));
            }
            let to: Vec<String> = serde_json::from_value(params["to"].clone()).unwrap_or_default();
            let chosen = to.len() == 1 && fake.move_choose.iter().any(|s| s.id == to[0]);
            if !fake.move_choose.is_empty() && !chosen {
                return Some(Ok(json!({"moved": false, "choose": fake.move_choose})));
            }
            let Some(view) = fake.views.iter_mut().find(|v| v.id == board) else {
                return Some(missing());
            };
            crate::boards::move_in(view, key, &to);
            events.push(Event::BoardsChanged { id: board });
            Ok(json!({"moved": true, "choose": []}))
        }
        _ => return None,
    })
}
