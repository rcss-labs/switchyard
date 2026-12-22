//! Which tool call an approval was asked for, and who may still use its answer.
//!
//! The answer to an approval decides whether a command runs, so it is bound to the whole call the
//! agent made, never to the text that is shown for it (which may be cut). "Allow once" is one
//! ticket: the hook that waits takes it, or, if none waits, the agent's next identical call.
//! Nothing here survives a Core restart: the waiting hooks lose their connection then and deny.

use super::*;
use std::time::Instant;
use switchyard_proto::{Approval, ApprovalDecision};

/// A tool call as the agent made it. Two calls are the same only if everything that changes what
/// they do is.
#[derive(Clone, PartialEq)]
pub(crate) struct ToolCall {
    name: String,
    input: serde_json::Value,
    cwd: Option<String>,
}

impl ToolCall {
    pub fn new(name: &str, input: &serde_json::Value, cwd: Option<&str>) -> Self {
        let mut input = input.clone();
        if let Some(fields) = input.as_object_mut() {
            // Claude's remark about a command; it changes nothing and is worded anew each time.
            if fields.contains_key("command") {
                fields.remove("description");
            }
        }
        Self {
            name: name.to_string(),
            input,
            cwd: cwd.map(str::to_string),
        }
    }
}

struct Asked {
    session_id: String,
    call: ToolCall,
    /// A hook waits for the answer.
    claimed: bool,
    /// "Allow once", not used yet.
    ticket: Option<Instant>,
    /// When the owner answered, as long as no hook has taken that answer: Claude's own question
    /// can reach its hook a few milliseconds after the owner has answered.
    answered: Option<Instant>,
}

/// How long an answer given before any hook waited stays there for the hook that follows.
const EARLY_ANSWER: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct AskedCalls(HashMap<String, Asked>, Vec<OpenCall>);

/// A call of a session that `hook.check` allowed and that writes only in folders the owner opened:
/// Claude's own question about it is answered once, without the owner.
struct OpenCall {
    session_id: String,
    call: ToolCall,
}

/// Why a hook does not get to wait.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NoClaim {
    /// No approval was asked for this call.
    NotAsked,
    /// The approval belongs to another call, or another hook waits for it already.
    Taken,
}

/// A hook that waits. Dropping it (it gave up, its agent went away) frees the approval.
pub(crate) struct Claim<'a> {
    engine: &'a Engine,
    pub approval_id: String,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if let Some(a) = self
            .engine
            .asked
            .lock()
            .unwrap()
            .0
            .get_mut(&self.approval_id)
        {
            a.claimed = false;
        }
    }
}

impl Engine {
    pub(crate) fn note_asked(&self, approval: &Approval, call: ToolCall) {
        self.asked.lock().unwrap().0.insert(
            approval.id.clone(),
            Asked {
                session_id: approval.session_id.clone(),
                call,
                claimed: false,
                ticket: None,
                answered: None,
            },
        );
    }

    pub(crate) fn note_open_call(&self, session_id: &str, call: ToolCall) {
        self.asked.lock().unwrap().1.push(OpenCall {
            session_id: session_id.to_string(),
            call,
        });
    }

    /// The same call is not allowed any more: no earlier yes counts for it.
    pub(crate) fn forget_open_calls(&self, session_id: &str, call: &ToolCall) {
        let open = &mut self.asked.lock().unwrap().1;
        open.retain(|o| o.session_id != session_id || o.call != *call);
    }

    /// Uses up one such call: its question came, or it has run. False if there is none.
    pub(crate) fn take_open_call(&self, session_id: &str, call: &ToolCall) -> bool {
        let open = &mut self.asked.lock().unwrap().1;
        let found = open
            .iter()
            .position(|o| o.session_id == session_id && o.call == *call);
        found.map(|i| open.remove(i)).is_some()
    }

    /// The pending approval another identical call may share: it was asked for exactly this call
    /// and no hook waits for it.
    pub(crate) fn asked_already(&self, approval_id: &str, call: &ToolCall) -> bool {
        self.asked
            .lock()
            .unwrap()
            .0
            .get(approval_id)
            .is_some_and(|a| a.call == *call && !a.claimed)
    }

    /// Was the approval asked for this call? `None` when Core does not know any more.
    pub(crate) fn asked_for(&self, approval_id: &str, call: &ToolCall) -> Option<bool> {
        let asked = self.asked.lock().unwrap();
        asked.0.get(approval_id).map(|a| a.call == *call)
    }

    pub(crate) fn asked_call(&self, approval_id: &str) -> Option<ToolCall> {
        let asked = self.asked.lock().unwrap();
        asked.0.get(approval_id).map(|a| a.call.clone())
    }

    /// Lets one hook wait for one approval: the one it names, else the oldest one of the very
    /// same call that no other hook waits for.
    pub(crate) fn claim_answer(
        &self,
        session_id: &str,
        approval_id: Option<&str>,
        call: &ToolCall,
    ) -> Result<Claim<'_>, NoClaim> {
        let pending = self.pending_for(session_id);
        let mut asked = self.asked.lock().unwrap();
        let id = match approval_id {
            Some(id) => {
                let a = asked.0.get(id).ok_or(NoClaim::NotAsked)?;
                if a.session_id != session_id {
                    return Err(NoClaim::NotAsked);
                }
                if a.call != *call || a.claimed {
                    return Err(NoClaim::Taken);
                }
                id.to_string()
            }
            None => {
                let fits = |id: &String| {
                    asked.0.get(id).is_some_and(|a| {
                        a.session_id == session_id && a.call == *call && !a.claimed
                    })
                };
                // Also one that was answered before this hook came.
                let answered = asked
                    .0
                    .iter()
                    .find(|(id, a)| fits(id) && (usable(a) || early(a)));
                pending
                    .into_iter()
                    .map(|a| a.id)
                    .find(&fits)
                    .or_else(|| answered.map(|(id, _)| id.clone()))
                    .ok_or(NoClaim::NotAsked)?
            }
        };
        let taken = asked.0.get_mut(&id).expect("just found");
        taken.claimed = true;
        // The hook has this answer now; no other one gets it from here.
        taken.answered = None;
        Ok(Claim {
            engine: self,
            approval_id: id,
        })
    }

    /// Records a decision and, for "Allow once", its single ticket, in one step.
    pub(crate) fn decide_with_ticket<T, E>(
        &self,
        approval_id: &str,
        ticket: bool,
        decide: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let mut asked = self.asked.lock().unwrap();
        let done = decide()?;
        if let Some(a) = asked.0.get_mut(approval_id) {
            // A hook that waits takes the answer itself; only without one is it kept for the next.
            if !a.claimed {
                a.answered = Some(Instant::now());
            }
            if ticket {
                a.ticket = Some(Instant::now() + self.cfg.once_retry_ttl);
            }
        }
        Ok(done)
    }

    /// Uses up "Allow once" for the hook that waited. False if it was used already.
    pub(crate) fn take_ticket(&self, approval_id: &str) -> bool {
        let mut asked = self.asked.lock().unwrap();
        // The hook that waits has it however late it looks.
        asked
            .0
            .get_mut(approval_id)
            .is_some_and(|a| a.ticket.take().is_some())
    }

    /// Uses up an "Allow once" that no hook waits for, for the same call made again.
    pub(crate) fn take_ticket_for(&self, session_id: &str, call: &ToolCall) -> bool {
        let mut asked = self.asked.lock().unwrap();
        asked
            .0
            .values_mut()
            .find(|a| a.session_id == session_id && a.call == *call && !a.claimed && usable(a))
            .is_some_and(|a| a.ticket.take().is_some())
    }

    pub(crate) fn hook_waits_for(&self, approval_id: &str) -> bool {
        let asked = self.asked.lock().unwrap();
        asked.0.get(approval_id).is_some_and(|a| a.claimed)
    }

    /// The turn (or the run) the calls belonged to is over. Returns the approvals that were
    /// allowed once and never used.
    pub(crate) fn forget_asked(&self, session_id: &str) -> Vec<Approval> {
        let unused: Vec<String> = {
            let mut asked = self.asked.lock().unwrap();
            asked.1.retain(|o| o.session_id != session_id);
            let unused = asked
                .0
                .iter()
                .filter(|(_, a)| a.session_id == session_id && !a.claimed && usable(a))
                .map(|(id, _)| id.clone())
                .collect();
            let pending: Vec<String> = self
                .pending_for(session_id)
                .into_iter()
                .map(|a| a.id)
                .collect();
            asked
                .0
                .retain(|id, a| a.session_id != session_id || a.claimed || pending.contains(id));
            unused
        };
        unused
            .iter()
            .filter_map(|id| self.store.get_approval(id).ok().flatten())
            .filter(|a| a.decision == Some(ApprovalDecision::Once))
            .collect()
    }
}

fn usable(a: &Asked) -> bool {
    a.ticket.is_some_and(|until| until > Instant::now())
}

/// Answered a moment ago and not taken by any hook yet.
fn early(a: &Asked) -> bool {
    a.answered.is_some_and(|at| at.elapsed() < EARLY_ANSWER)
}
