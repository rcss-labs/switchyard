//! Notifications of an agent's pull request. They stay until the pull request is looked at or what
//! they say is no longer so.

use crate::notify::{Posted, Sink};
use app_core::pulls::still_so;
use app_core::state::{AppState, Notice};
use gtk::glib::prelude::*;
use std::cell::RefCell;
use switchyard_proto::{NoticeKind, PullState};

struct Out {
    session: String,
    kind: NoticeKind,
    /// What it says was read here as so. Until then an older answer does not take it away.
    seen: bool,
}

impl Out {
    fn id(&self) -> String {
        format!("pull-{}-{:?}", self.session, self.kind)
    }
}

#[derive(Default)]
pub struct PullNotices {
    out: RefCell<Vec<Out>>,
}

impl PullNotices {
    /// False when the notice is not about a pull request.
    pub fn show(&self, notice: &Notice, sink: &dyn Sink) -> bool {
        let about_a_pull = matches!(
            notice.kind,
            NoticeKind::PullRequestChecks
                | NoticeKind::PullRequestReview
                | NoticeKind::PullRequestReady
                | NoticeKind::PullRequestMerged
        );
        let Some(session) = notice.session_id.clone().filter(|_| about_a_pull) else {
            return false;
        };
        let new = Out {
            session,
            kind: notice.kind,
            seen: false,
        };
        sink.post(
            &new.id(),
            &Posted {
                title: notice.title.clone(),
                body: notice.body.clone(),
                default: Some(("open-pull", Some(new.session.to_variant()))),
                buttons: vec![],
            },
        );
        let mut out = self.out.borrow_mut();
        out.retain(|o| o.id() != new.id());
        out.push(new);
        true
    }

    fn withdraw_where(&self, sink: &dyn Sink, mut gone: impl FnMut(&mut Out) -> bool) {
        let mut ids = vec![];
        self.out.borrow_mut().retain_mut(|o| {
            let go = gone(o);
            if go {
                ids.push(o.id());
            }
            !go
        });
        for id in ids {
            sink.withdraw(&id);
        }
    }

    pub fn sync(&self, state: &AppState, sink: &dyn Sink) {
        if !state.loaded_once {
            return;
        }
        self.withdraw_where(sink, |o| {
            if !state.agents.contains_key(&o.session) {
                return true;
            }
            let Some(pull) = state.pulls.get(&o.session).and_then(|v| v.pull.as_ref()) else {
                return false;
            };
            if still_so(o.kind, pull) {
                o.seen = true;
                return false;
            }
            o.seen || matches!(pull.state, PullState::Merged | PullState::Closed)
        });
    }

    /// The panel of this agent was opened.
    pub fn opened(&self, session: &str, sink: &dyn Sink) {
        self.withdraw_where(sink, |o| o.session == session);
    }

    pub fn withdraw_all(&self, sink: &dyn Sink) {
        self.withdraw_where(sink, |_| true);
    }
}
