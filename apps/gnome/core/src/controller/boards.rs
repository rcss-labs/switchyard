//! `boards.*`: the boards are read while their page is shown and again on `boards_changed`. A
//! ticket is sent once, however often it is dropped while Core has not answered.

use super::Controller;
use crate::boards::{move_in, Moving};
use crate::error::RpcResult;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;
use switchyard_proto::*;

impl Controller {
    pub fn boards_show(&self, shown: bool) {
        let was = self.inner.boards_shown.swap(shown, Ordering::SeqCst);
        if shown && !was {
            self.load_boards();
        }
    }

    pub(super) fn boards_changed(&self) {
        if self.inner.boards_shown.load(Ordering::SeqCst) {
            self.load_boards();
        }
    }

    /// Whether the boards are to be listed again. Asked before the event is applied: an agent of
    /// a ticket counts when it appears, goes or changes state.
    pub(super) fn moves_a_board(&self, event: &Event) -> bool {
        let of_a_ticket = |s: &Session| {
            s.source_item_id
                .as_deref()
                .is_some_and(|id| id.starts_with("jira:"))
        };
        let state = self.inner.state.lock().unwrap();
        match event {
            Event::BoardsChanged { .. } => true,
            Event::SessionChanged(session) => {
                of_a_ticket(session)
                    && state.agents.get(&session.id).map(|a| a.state) != Some(session.state)
            }
            Event::SessionRemoved { id } => state.agents.get(id).is_some_and(of_a_ticket),
            _ => false,
        }
    }

    pub fn load_boards(&self) {
        if !self.snapshot().has(CAPABILITY_JIRA_BOARDS) {
            return;
        }
        let mut asked = 0;
        self.update(|s| {
            s.boards_asked += 1;
            asked = s.boards_asked;
        });
        let this = self.clone();
        self.inner.client.call_typed(
            method::BOARDS_LIST,
            json!({}),
            move |result: RpcResult<Vec<BoardView>>| {
                this.update(|s| {
                    // Only the answer to the last question counts.
                    if s.boards_asked != asked {
                        return;
                    }
                    match result {
                        Ok(boards) => {
                            s.boards = Some(boards);
                            s.boards_error = None;
                        }
                        // The older picture stays.
                        Err(error) => s.boards_error = Some(error.user_message()),
                    }
                });
            },
        );
    }

    pub fn refresh_board(&self, id: u64, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::BOARDS_REFRESH,
            json!({"id": id}),
            move |result: RpcResult<BoardView>| {
                done(result.map(|view| {
                    this.update(|s| {
                        let boards = s.boards.iter_mut().flatten();
                        if let Some(held) = boards.into_iter().find(|b| b.id == view.id) {
                            *held = view;
                        }
                    });
                }));
            },
        );
    }

    /// `boards.send`. Nothing is sent, and `done` is not called, while the same ticket is on its
    /// way.
    pub fn send_ticket(
        &self,
        ticket: SendTicket,
        done: impl FnOnce(RpcResult<BoardSend>) + Send + 'static,
    ) {
        let running = ticket.repo_path.is_none()
            && self.snapshot().boards.iter().flatten().any(|b| {
                b.id == ticket.board_id
                    && b.sends
                        .iter()
                        .any(|s| s.key == ticket.key && s.state == SendState::Running)
            });
        if running {
            return;
        }
        let (board, key) = (ticket.board_id, ticket.key.clone());
        self.board_call(method::BOARDS_SEND, board, key, json!(ticket), done);
    }

    pub fn retry_ticket(
        &self,
        board_id: u64,
        key: &str,
        done: impl FnOnce(RpcResult<BoardSend>) + Send + 'static,
    ) {
        let params = json!(BoardKey {
            board_id,
            key: key.into()
        });
        self.board_call(method::BOARDS_RETRY, board_id, key.into(), params, done);
    }

    pub fn remove_ticket(
        &self,
        board_id: u64,
        key: &str,
        done: impl FnOnce(RpcResult<Value>) + Send + 'static,
    ) {
        let params = json!(BoardKey {
            board_id,
            key: key.into()
        });
        self.board_call(method::BOARDS_REMOVE, board_id, key.into(), params, done);
    }

    /// One call at a time for each ticket. What Core answers is kept, and the boards are read
    /// again.
    fn board_call<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        method_name: &'static str,
        board: u64,
        key: String,
        params: Value,
        done: impl FnOnce(RpcResult<T>) + Send + 'static,
    ) {
        let busy = (board, key);
        if !self.inner.boards_busy.lock().unwrap().insert(busy.clone()) {
            return;
        }
        let this = self.clone();
        self.inner
            .client
            .call(method_name, params, move |result: RpcResult<Value>| {
                if let Ok(value) = &result {
                    this.keep_send(method_name, &busy, value);
                }
                this.inner.boards_busy.lock().unwrap().remove(&busy);
                this.load_boards();
                done(result.and_then(|v| {
                    serde_json::from_value(v).map_err(|e| crate::RpcError::Decode(e.to_string()))
                }));
            });
    }

    /// Shows a new send, or drops a removed one, before the boards are read again. A send that
    /// is listed already is left to that read, which may know more than this answer.
    fn keep_send(&self, method_name: &str, (board, key): &(u64, String), answer: &Value) {
        let send = serde_json::from_value::<BoardSend>(answer.clone()).ok();
        self.update(|s| {
            let Some(view) = s.boards.iter_mut().flatten().find(|b| b.id == *board) else {
                return;
            };
            if method_name == method::BOARDS_REMOVE {
                view.sends.retain(|send| send.key != *key);
            } else if let Some(send) = send {
                if !view.sends.iter().any(|known| known.key == send.key) {
                    view.sends.push(send);
                }
            }
        });
    }

    /// `boards.move`. The card stands in the new column until the answer. Nothing is sent, and
    /// `done` is not called, while the same ticket is on its way. With statuses to choose from,
    /// it stays there until this is called again or `cancel_move`.
    pub fn move_ticket(
        &self,
        ticket: MoveTicket,
        done: impl FnOnce(RpcResult<TicketMoved>) + Send + 'static,
    ) {
        let at = (ticket.board_id, ticket.key.clone());
        let mut on_its_way = false;
        self.update(|s| {
            on_its_way = s.board_moves.get(&at).is_some_and(|m| !m.asking);
            if !on_its_way {
                let to = ticket.to.clone();
                s.board_moves
                    .insert(at.clone(), Moving { to, asking: false });
            }
        });
        if on_its_way {
            return;
        }
        let limit = *self.inner.move_timeout.lock().unwrap();
        let this = self.clone();
        self.inner.client.call_within(
            method::BOARDS_MOVE,
            json!(ticket),
            limit,
            move |result: RpcResult<Value>| {
                let result: RpcResult<TicketMoved> = result.and_then(|value| {
                    serde_json::from_value(value)
                        .map_err(|e| crate::RpcError::Decode(e.to_string()))
                });
                this.keep_move(&at, &result);
                this.load_boards();
                done(result);
            },
        );
    }

    fn keep_move(&self, at: &(u64, String), result: &RpcResult<TicketMoved>) {
        self.update(|s| match result {
            Ok(answer) if !answer.moved && !answer.choose.is_empty() => {
                if let Some(moving) = s.board_moves.get_mut(at) {
                    moving.asking = true;
                }
            }
            _ => {
                let moving = s.board_moves.remove(at);
                let moved = result.as_ref().is_ok_and(|answer| answer.moved);
                let view = s.boards.iter_mut().flatten().find(|b| b.id == at.0);
                if let (true, Some(moving), Some(view)) = (moved, moving, view) {
                    move_in(view, &at.1, &moving.to);
                }
            }
        });
    }

    /// The owner chose no status: the ticket goes back.
    pub fn cancel_move(&self, board_id: u64, key: &str) {
        self.update(|s| {
            s.board_moves.remove(&(board_id, key.to_string()));
        });
    }

    pub fn set_move_timeout(&self, limit: Duration) {
        *self.inner.move_timeout.lock().unwrap() = limit;
    }

    pub fn available_boards(
        &self,
        query: &str,
        done: impl FnOnce(RpcResult<BoardsAvailable>) + Send + 'static,
    ) {
        let query = Some(query.trim().to_string()).filter(|q| !q.is_empty());
        self.request(
            method::BOARDS_AVAILABLE,
            json!(AvailableBoards { query }),
            done,
        );
    }

    pub fn board_statuses(
        &self,
        id: u64,
        done: impl FnOnce(RpcResult<Vec<BoardStatus>>) + Send + 'static,
    ) {
        self.request(method::BOARDS_STATUSES, json!(BoardId { id }), done);
    }
}
