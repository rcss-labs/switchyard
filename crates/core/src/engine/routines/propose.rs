//! What an agent asks to be done with a routine, and the owner's yes or no to it. A proposal does
//! nothing by itself: a changed prompt would run with the access the owner gave to the old one.

use super::super::askers::Asker;
use super::super::*;
use super::book::Entry;
use super::{MOST, NOT_FOR_AGENTS};
use switchyard_proto::{NoticeKind, ProposalAnswer, ProposeRoutine, RoutineProposal};

/// The most proposals that wait for the owner at once.
const OPEN_MOST: usize = 20;
/// The proposer of what no agent of Switchyard asked, as far as Core can see.
const NO_AGENT: &str = "a program outside your agents";
const NOT_SHOWN: &str = "The proposal has changed since it was shown. Look at it again.";

impl Engine {
    /// The name of who asks, from the calling process: nothing in the call can say it.
    fn proposer(&self) -> Result<(String, Option<String>), RpcError> {
        match self.asker() {
            Asker::Below(id) | Asker::Run(id) => {
                let name = self.session(&id)?.name;
                Ok((name, Some(id)))
            }
            Asker::Inside | Asker::Outside => Ok((NO_AGENT.into(), None)),
            Asker::Unreadable => Err(rpc(
                error_code::CALLER_REFUSED,
                "Switchyard cannot tell which program asks, so it takes no proposal from it.",
            )),
        }
    }

    pub(in crate::engine) async fn routines_propose(
        &self,
        scope: &Scope,
        p: ProposeRoutine,
    ) -> ApiResult {
        if *scope != Scope::Local {
            return Err(rpc(
                error_code::CALLER_REFUSED,
                "Routines are proposed by agents of this computer only.",
            ));
        }
        let (by, session_id) = self.proposer()?;
        let mut routine = p.routine;
        self.check_routine(&routine)?;
        self.still_to_come(&routine.schedule)?;
        // What the owner is asked to approve has to be something they can see.
        let saved = self.saved_connections()?;
        let unknown = |id: &&String| !saved.iter().any(|server| server.id == **id);
        if let Some(id) = routine.connections.iter().find(unknown) {
            return Err(invalid(format!(
                "there is no saved connection {id}: `yard routine connections` lists them"
            )));
        }
        let _one = self.routines.starting.lock().await;
        let all = self.routines.book.all();
        let old = match p.id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => Some(self.routine_entry(id)?),
            None => None,
        };
        let open = all.iter().filter(|e| e.proposal.is_some()).count();
        if open >= OPEN_MOST && old.as_ref().is_none_or(|e| e.proposal.is_none()) {
            return Err(conflict(format!(
                "{OPEN_MOST} proposals wait for the owner already. Ask them to answer some."
            )));
        }
        if old.is_none() && all.len() >= MOST {
            return Err(invalid(format!("there are {MOST} routines already")));
        }
        let id = match &old {
            Some(entry) => entry.id().to_string(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        routine.id = Some(id);
        let proposal = Some(RoutineProposal {
            by: by.clone(),
            at: self.now(),
            routine: routine.clone(),
        });
        let entry = match old {
            // The approved version stays as it is.
            Some(entry) if entry.approved => Entry { proposal, ..entry },
            _ => Entry {
                routine,
                enabled: false,
                approved: false,
                handled_until: self.now(),
                proposal,
                gone: Default::default(),
            },
        };
        self.routines.book.put(&entry).map_err(internal)?;
        self.bus.publish(&Event::RoutinesChanged {});
        let name = &entry.proposal.as_ref().expect("just set").routine.name;
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::RoutineProposed,
            title: name.clone(),
            body: format!("Proposed by {by}. It does nothing until you approve it."),
            session_id,
            connector: None,
            question_id: None,
        });
        to_value(&self.routine_shown(entry)?)
    }

    /// The routine whose proposal is the one that was shown.
    fn shown_proposal(&self, p: &ProposalAnswer) -> Result<(Entry, RoutineProposal), RpcError> {
        let entry = self.routine_entry(&p.id)?;
        match entry
            .proposal
            .clone()
            .filter(|proposal| proposal.at == p.at)
        {
            Some(proposal) => Ok((entry, proposal)),
            None => Err(conflict(NOT_SHOWN)),
        }
    }

    pub(in crate::engine) async fn routines_approve(&self, p: ProposalAnswer) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let _one = self.routines.starting.lock().await;
        let (mut entry, proposal) = self.shown_proposal(&p)?;
        // The computer it names may be gone meanwhile.
        self.check_routine(&proposal.routine)?;
        if entry.approved {
            self.change_routine(&mut entry, proposal.routine)?;
        } else {
            self.first_yes(&mut entry, proposal.routine)?;
        }
        entry.proposal = None;
        self.routines.book.put(&entry).map_err(internal)?;
        self.bus.publish(&Event::RoutinesChanged {});
        to_value(&self.routine_shown(entry)?)
    }

    pub(in crate::engine) async fn routines_reject(&self, p: ProposalAnswer) -> ApiResult {
        self.not_an_agent("", NOT_FOR_AGENTS)?;
        let _one = self.routines.starting.lock().await;
        let (mut entry, _) = self.shown_proposal(&p)?;
        if !entry.approved {
            self.routines.book.remove(&p.id).map_err(internal)?;
            self.bus.publish(&Event::RoutinesChanged {});
            return Ok(json!({}));
        }
        entry.proposal = None;
        self.routines.book.put(&entry).map_err(internal)?;
        self.bus.publish(&Event::RoutinesChanged {});
        to_value(&self.routine_shown(entry)?)
    }
}
