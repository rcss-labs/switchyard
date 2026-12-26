//! What the parts for tickets and templates share: the templates Core has, what the owner edits of
//! them, and "Save as template…".

use crate::ctx::Ctx;
use crate::template_editor::Editor;
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::Template;
use app_core::state::AppState;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use switchyard_proto::*;

/// Keeps the list being edited in step with Core's. Cheap when nothing changed.
pub fn sync(ctx: &Ctx, state: &AppState) {
    if let Some(list) = state.templates.loaded() {
        let same = ctx.templates.borrow().list() == list.as_slice();
        if !same {
            ctx.templates.borrow_mut().take(list);
        }
    }
}

/// False for an older Core: the parts for templates are not offered then.
pub fn offered(state: &AppState) -> bool {
    state.templates.loaded().is_some()
}

/// The item with its page as read from the source, when it was read.
pub fn shown_item(state: &AppState, id: &str) -> Option<SourceItem> {
    let mut item = state.inbox.iter().find(|i| i.id == id).cloned()?;
    if let Some(detail) = state.readings.get(id).and_then(|r| r.detail.as_ref()) {
        item.detail = Some(detail.clone());
    }
    Some(item)
}

/// A dialog that writes one new template. It holds its own draft, so nothing is left behind when
/// it is closed.
pub fn save_dialog(
    ctx: &Rc<Ctx>,
    parent: &impl IsA<gtk::Widget>,
    template: Template,
) -> adw::Dialog {
    let draft = Rc::new(RefCell::new(template.clone()));
    let editor = Editor::new(ctx);
    let form = form_dialog("Save as template", "Save template", &editor.root, 620, 640);
    form.primary.set_widget_name("sy-save-template");
    let primary = form.primary.clone();
    primary.set_sensitive(!template.name.trim().is_empty());
    editor.connect_edited({
        let (draft, primary) = (draft.clone(), primary.clone());
        move |edited| {
            primary.set_sensitive(!edited.name.trim().is_empty());
            *draft.borrow_mut() = edited;
        }
    });
    editor.show(&template, &ctx.controller.snapshot());
    let (dialog, error, ctx) = (form.dialog.clone(), form.error.clone(), ctx.clone());
    primary.connect_clicked(move |button| {
        button.set_sensitive(false);
        let (button, dialog, error) = (button.clone(), dialog.clone(), error.clone());
        let template = draft.borrow().clone();
        ctx.call::<Template>(
            method::TEMPLATES_SAVE,
            json!({"template": template}),
            move |result| match result {
                Ok(_) => {
                    dialog.close();
                }
                Err(e) => {
                    button.set_sensitive(true);
                    error.set_text(&e.user_message());
                    error.set_visible(true);
                }
            },
        );
    });
    // The editor lives as long as its dialog.
    let kept = RefCell::new(Some(editor));
    form.dialog.connect_closed(move |_| drop(kept.take()));
    form.dialog.present(Some(parent));
    form.dialog
}

/// "Save as template…" of a running agent: Core makes the template of it, the owner names it.
pub fn save_as_template(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>, session: &str) {
    let (again, parent) = (ctx.clone(), parent.clone().upcast::<gtk::Widget>());
    ctx.call::<Template>(
        method::TEMPLATES_FROM_SESSION,
        json!({"id": session}),
        move |result| {
            again.handle(result, |template| {
                save_dialog(&again, &parent, template);
            })
        },
    );
}
