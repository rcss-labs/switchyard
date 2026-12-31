//! What an agent asks to be done with a routine, and the owner's yes or no to it. A proposal does
//! nothing by itself: a changed prompt would run with the access the owner gave to the old one.

use super::super::askers::Asker;
use super::super::*;
use super::book::Entry;
use super::{MOST, NOT_FOR_AGENTS};
use switchyard_proto::{
    NoticeKind, ProposalAnswer, ProposeRoutine, RoutineInput, RoutineProposal, RoutineWorkspace,
};

/// The most proposals that wait for the owner at once.
const OPEN_MOST: usize = 20;
/// The proposer of what no agent of Switchyard asked, as far as Core can see.
const NO_AGENT: &str = "a program outside your agents";
/// Whether the owner would not see `c` in what they are asked to approve: controls, line and
/// annotation marks, and all that Unicode says to draw as nothing (Default_Ignorable_Code_Point),
/// also where no character is assigned yet. Left out of it are those that ordinary text needs:
/// the joiners of emoji and Persian and the marks of right-to-left writing (U+200C to U+200F,
/// U+061C), and U+FE0F, which gives an emoji its form.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0e}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// What an agent proposes is read by the owner before they say yes, so all of it can be seen.
fn can_be_seen(routine: &RoutineInput) -> Result<(), RpcError> {
    let (repo, branch, folder) = match &routine.workspace {
        RoutineWorkspace::Worktree {
            repo_path,
            base_branch,
        } => (Some(repo_path), base_branch.as_ref(), None),
        RoutineWorkspace::Folder { path } => (None, None, Some(path)),
        RoutineWorkspace::Own => (None, None, None),
    };
    for (field, text) in [
        ("name", Some(&routine.name)),
        ("prompt", Some(&routine.prompt)),
        ("repository", repo),
        ("branch", branch),
        ("folder", folder),
    ] {
        let lines = field == "prompt";
        let hidden = text
            .into_iter()
            .flat_map(|text| text.chars())
            .find(|c| unseen(*c) && !(lines && matches!(c, '\n' | '\r' | '\t')));
        if let Some(c) = hidden {
            return Err(invalid(format!(
                "the {field} has a character that cannot be seen, U+{:04X}: take it out",
                u32::from(c)
            )));
        }
    }
    Ok(())
}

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
        can_be_seen(&routine)?;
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
                tool_settings: Default::default(),
                tool_settings_told: None,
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
