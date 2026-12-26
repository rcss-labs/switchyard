//! What a start form says about the kind of agent that is chosen (docs/api.md, "OpenCode"):
//! what it cannot do yet, and once that OpenCode asks less than the others.

use crate::ctx::Ctx;
use crate::util::*;
use app_core::agent_kinds::{self, Kind, ASKS_LESS};
use gtk::prelude::*;

/// The kind a list of agents has selected.
pub fn chosen(choices: &[Kind], selected: u32) -> Kind {
    let at = (selected as usize).min(choices.len().saturating_sub(1));
    choices.get(at).copied().unwrap_or(Kind::CLAUDE)
}

/// `choices`, with `kind` at the end when the list does not have it: a value on show is never
/// left out of its own list, so its position is always found.
pub fn with_kind(mut choices: Vec<Kind>, kind: Kind) -> Vec<Kind> {
    if !choices.contains(&kind) {
        choices.push(kind);
    }
    choices
}

/// Where the list of `choices` has `kind`; the first when it is not offered.
pub fn position(choices: &[Kind], kind: Kind) -> u32 {
    choices.iter().position(|k| *k == kind).unwrap_or(0) as u32
}

pub fn names(choices: &[Kind]) -> Vec<&'static str> {
    choices.iter().map(|k| agent_kinds::name(*k)).collect()
}

/// The note under a form, hidden while there is nothing to say.
pub fn label() -> gtk::Label {
    let note = dim_label("");
    note.set_widget_name("sy-kind-notes");
    note.add_css_class("caption");
    note.add_css_class("sy-kind-note");
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.set_visible(false);
    note
}

/// Says what `kinds`, the ones that would start, cannot do.
pub fn show(ctx: &Ctx, note: &gtk::Label, kinds: &[Kind]) {
    let mut seen: Vec<Kind> = vec![];
    let mut lines = vec![];
    for kind in kinds {
        if !seen.contains(kind) {
            seen.push(*kind);
            lines.extend(agent_kinds::start_notes(*kind));
        }
    }
    if kinds.contains(&Kind::OPENCODE) && !ctx.view.borrow().opencode_told {
        lines.push(ASKS_LESS.to_string());
    }
    note.set_text(&lines.join("\n"));
    note.set_visible(!lines.is_empty());
}

/// An agent of `kind` was started: what is said once has been read.
pub fn started(ctx: &Ctx, kind: Kind) {
    if kind == Kind::OPENCODE && !ctx.view.borrow().opencode_told {
        ctx.view.borrow_mut().opencode_told = true;
        ctx.save_view();
    }
}
