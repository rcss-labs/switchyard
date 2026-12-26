//! Global files: the owner's own Claude Code and Codex files (`tool_files.*`), shown and edited here.
//!
//! The editor is a plain monospace text view (GtkSourceView is not a dependency of this app). Edits are
//! never lost silently: leaving a file with unsaved changes asks first, a conflict offers reload or keep
//! editing, and a refused save shows Core's own message.

use crate::ctx::{on_main, signature, Ctx};
use crate::util::*;
use adw::prelude::*;
use app_core::api_types::{ToolFile, ToolFileContent};
use app_core::state::{AppState, Remote};
use app_core::toolfiles::*;
use app_core::viewmodel::agent_kind_label;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct FilesView {
    pub root: adw::NavigationSplitView,
    ctx: Rc<Ctx>,
    list: gtk::ListBox,
    list_stack: gtk::Stack,
    content_stack: gtk::Stack,
    status: adw::StatusPage,
    title: gtk::Label,
    subtitle: gtk::Label,
    back: gtk::Button,
    revert: gtk::Button,
    save: gtk::Button,
    banner: gtk::Box,
    text: gtk::TextView,
    editor: RefCell<Option<Editor>>,
    files: RefCell<Vec<ToolFile>>,
    marks: RefCell<Vec<(String, gtk::Image)>>,
    list_signature: Cell<u64>,
    /// The program is setting the text: that is not an edit.
    loading_text: Cell<bool>,
    /// Counts reads, so a late answer for a file that is no longer open is dropped.
    generation: Cell<u64>,
    asked: Cell<bool>,
    /// The question about unsaved changes is on screen.
    asking: Cell<bool>,
    /// What waits for its answer. Only the newest: the owner asked for that one last.
    leaving_for: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl FilesView {
    pub fn new(ctx: Rc<Ctx>) -> Rc<FilesView> {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::Single);
        let status = adw::StatusPage::new();
        status.set_icon_name(Some("document-edit-symbolic"));
        let list_stack = gtk::Stack::new();
        list_stack.add_named(&scrolled(&list), Some("list"));
        list_stack.add_named(&dim_label("No files."), Some("none"));
        let sidebar_page = adw::NavigationPage::new(&list_stack, "Global files");

        let title = label("");
        title.add_css_class("heading");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let subtitle = dim_label("");
        subtitle.add_css_class("caption");
        subtitle.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let back = icon_button("go-previous-symbolic", "Back to the list of files");
        back.add_css_class("flat");
        let revert = gtk::Button::with_label("Revert");
        let save = gtk::Button::with_label("Save");
        save.add_css_class("suggested-action");
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.set_margin_start(12);
        bar.set_margin_end(12);
        bar.set_margin_top(8);
        bar.set_margin_bottom(8);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 0);
        names.set_hexpand(true);
        names.append(&title);
        names.append(&subtitle);
        bar.append(&back);
        bar.append(&names);
        bar.append(&revert);
        bar.append(&save);

        let banner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        banner.add_css_class("sy-banner");
        banner.set_visible(false);

        let text = gtk::TextView::new();
        text.set_monospace(true);
        text.set_left_margin(12);
        text.set_right_margin(12);
        text.set_top_margin(10);
        text.set_bottom_margin(10);
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        text.set_accepts_tab(true);
        text.update_property(&[gtk::accessible::Property::Label("File content")]);

        let editor_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        editor_page.append(&bar);
        editor_page.append(&banner);
        editor_page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        editor_page.append(&scrolled(&text));

        let content_stack = gtk::Stack::new();
        content_stack.add_named(&editor_page, Some("editor"));
        content_stack.add_named(&status, Some("status"));
        let content_page = adw::NavigationPage::new(&content_stack, "File");

        let root = adw::NavigationSplitView::new();
        root.set_sidebar(Some(&sidebar_page));
        root.set_content(Some(&content_page));
        root.set_min_sidebar_width(260.0);
        root.set_max_sidebar_width(380.0);
        root.set_sidebar_width_fraction(0.32);
        root.set_vexpand(true);

        let view = Rc::new(FilesView {
            root,
            ctx,
            list,
            list_stack,
            content_stack,
            status,
            title,
            subtitle,
            back,
            revert,
            save,
            banner,
            text,
            editor: RefCell::new(None),
            files: RefCell::new(vec![]),
            marks: RefCell::new(vec![]),
            list_signature: Cell::new(0),
            loading_text: Cell::new(false),
            generation: Cell::new(0),
            asked: Cell::new(false),
            asking: Cell::new(false),
            leaving_for: RefCell::new(None),
        });

        // The back button only matters while the two panes are stacked.
        view.root
            .bind_property("collapsed", &view.back, "visible")
            .sync_create()
            .build();
        let weak = Rc::downgrade(&view);
        view.back.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.root.set_show_content(false);
            }
        });
        let weak = Rc::downgrade(&view);
        view.list.connect_row_activated(move |_, row| {
            if let Some(v) = weak.upgrade() {
                v.choose(row.widget_name().as_str());
            }
        });
        let weak = Rc::downgrade(&view);
        view.text.buffer().connect_changed(move |buffer| {
            let Some(v) = weak.upgrade() else { return };
            if v.loading_text.get() {
                return;
            }
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            if let Some(editor) = v.editor.borrow_mut().as_mut() {
                editor.edit(text.to_string());
            }
            v.update_editor();
        });
        let weak = Rc::downgrade(&view);
        view.save.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.save(None);
            }
        });
        let weak = Rc::downgrade(&view);
        view.revert.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.revert();
            }
        });
        // Ctrl+S saves, as in any editor.
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&view);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK)
                && (key == gtk::gdk::Key::s || key == gtk::gdk::Key::S)
            {
                if let Some(v) = weak.upgrade() {
                    v.save(None);
                }
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        view.text.add_controller(keys);
        // The list is read when the tab is first shown.
        let weak = Rc::downgrade(&view);
        view.root.connect_map(move |_| {
            if let Some(v) = weak.upgrade() {
                v.ctx.controller.load_tool_files();
                v.asked.set(true);
            }
        });
        view
    }

    // ----- leaving -----

    pub fn has_unsaved_edits(&self) -> bool {
        self.leaving() != Leaving::Free
    }

    pub fn leaving(&self) -> Leaving {
        self.editor
            .borrow()
            .as_ref()
            .map_or(Leaving::Free, Editor::leaving)
    }

    /// Runs `then` at once when nothing would be lost, otherwise after the owner says what to do with the edits.
    pub fn confirm_leave(self: &Rc<Self>, then: impl FnOnce() + 'static) {
        if !self.has_unsaved_edits() {
            then();
            return;
        }
        let name = self
            .editor
            .borrow()
            .as_ref()
            .map(|e| e.file().name.clone())
            .unwrap_or_default();
        if self.leaving() == Leaving::WaitForSave {
            // The edits are on their way to the file: discarding is no longer possible, and the answer of
            // Core (a conflict or a refusal) still has to be shown.
            let dialog = adw::AlertDialog::new(
                Some(&format!("Still saving {name}")),
                Some("Wait for the save to finish, then try again."),
            );
            dialog.add_response("ok", "OK");
            dialog.present(Some(&self.root));
            return;
        }
        *self.leaving_for.borrow_mut() = Some(Box::new(then));
        if self.asking.replace(true) {
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some(&format!("Save changes to {name}?")),
            Some("Your edits are not saved yet. If you discard them they are gone."),
        );
        dialog.add_responses(&[
            ("keep", "Keep Editing"),
            ("discard", "Discard"),
            ("save", "Save"),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("keep");
        let view = self.clone();
        dialog.connect_closed({
            let view = self.clone();
            move |_| view.asking.set(false)
        });
        dialog.connect_response(None, move |_, response| {
            view.asking.set(false);
            let then = view.leaving_for.borrow_mut().take();
            let go_on = move || {
                if let Some(f) = then {
                    f();
                }
            };
            match response {
                "discard" => {
                    view.revert();
                    go_on();
                }
                "save" => view.save(Some(Box::new(go_on))),
                _ => {}
            }
        });
        dialog.present(Some(&self.root));
    }

    // ----- list -----

    pub fn refresh(self: &Rc<Self>, state: &AppState) {
        let files = match &state.tool_files {
            Remote::NotAsked => {
                if !self.asked.get() && self.root.is_mapped() {
                    self.ctx.controller.load_tool_files();
                    self.asked.set(true);
                }
                self.show_status(
                    "document-edit-symbolic",
                    "Loading files",
                    "Asking Switchyard Core for the global files.",
                );
                return;
            }
            Remote::Unsupported => {
                self.show_status(
                    "document-edit-symbolic",
                    "Global files are not available",
                    unsupported_message(),
                );
                return;
            }
            Remote::Failed(message) => {
                self.show_status(
                    "dialog-warning-symbolic",
                    "The files could not be listed",
                    message,
                );
                return;
            }
            Remote::Loaded(files) | Remote::Stale(files, _) => files.clone(),
        };
        let sig = signature(&*files);
        if sig != self.list_signature.get() {
            self.list_signature.set(sig);
            *self.files.borrow_mut() = files.to_vec();
            self.rebuild_list(&files);
        }
        if self.editor.borrow().is_none() {
            // The first file, as the other lists of the app select their first item.
            let first = group_files(&files)
                .into_iter()
                .flat_map(|g| g.files)
                .next()
                .map(|f| f.id);
            if let Some(id) = first {
                self.open(&id);
            }
        } else {
            self.content_stack.set_visible_child_name("editor");
        }
    }

    fn show_status(&self, icon: &str, title: &str, text: &str) {
        self.status.set_icon_name(Some(icon));
        self.status.set_title(title);
        self.status
            .set_description(Some(&gtk::glib::markup_escape_text(text)));
        self.content_stack.set_visible_child_name("status");
        self.list_stack.set_visible_child_name("none");
    }

    fn rebuild_list(self: &Rc<Self>, files: &[ToolFile]) {
        clear_list(&self.list);
        self.marks.borrow_mut().clear();
        let groups = group_files(files);
        self.list_stack
            .set_visible_child_name(if groups.is_empty() { "none" } else { "list" });
        for group in groups {
            let heading = label(group.title);
            heading.add_css_class("sy-group-header");
            let heading_row = gtk::ListBoxRow::new();
            heading_row.set_child(Some(&heading));
            heading_row.set_selectable(false);
            heading_row.set_activatable(false);
            self.list.append(&heading_row);
            for file in group.files {
                let row = adw::ActionRow::new();
                row.set_use_markup(false);
                row.set_title(&file.name);
                row.set_subtitle(&file.path);
                row.add_css_class("sy-file-row");
                row.set_widget_name(&file.id);
                row.set_subtitle_lines(1);
                let mark = gtk::Image::from_icon_name("document-edit-symbolic");
                mark.set_tooltip_text(Some("Unsaved changes"));
                mark.set_visible(false);
                row.add_suffix(&mark);
                row.add_suffix(&chip(file.agent.map_or("Other tool", agent_kind_label), ""));
                if file.problem.is_some() {
                    row.set_sensitive(true);
                    row.add_css_class("dim-label");
                }
                self.marks.borrow_mut().push((file.id.clone(), mark));
                self.list.append(&row);
            }
        }
        self.select_row();
    }

    fn select_row(&self) {
        let Some(id) = self.editor.borrow().as_ref().map(|e| e.file().id.clone()) else {
            return;
        };
        let mut child = self.list.first_child();
        while let Some(widget) = child {
            if widget.widget_name() == id {
                if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                    self.list.select_row(Some(&row));
                }
            }
            child = widget.next_sibling();
        }
    }

    // ----- opening and editing -----

    /// A file was picked in the list: ask first when something would be lost.
    fn choose(self: &Rc<Self>, id: &str) {
        let current = self.editor.borrow().as_ref().map(|e| e.file().id.clone());
        if current.as_deref() == Some(id) {
            self.root.set_show_content(true);
            return;
        }
        let (view, id) = (self.clone(), id.to_string());
        let view_for_cancel = self.clone();
        if self.has_unsaved_edits() {
            // Put the list back on the open file while the question is open.
            view_for_cancel.select_row();
        }
        self.confirm_leave(move || {
            view.open(&id);
            view.root.set_show_content(true);
        });
    }

    fn open(self: &Rc<Self>, id: &str) {
        let Some(file) = self.files.borrow().iter().find(|f| f.id == id).cloned() else {
            return;
        };
        self.generation.set(self.generation.get() + 1);
        let generation = self.generation.get();
        let readable = file.problem.is_none();
        *self.editor.borrow_mut() = Some(Editor::opening(file.clone()));
        self.set_text("");
        self.select_row();
        self.content_stack.set_visible_child_name("editor");
        self.update_editor();
        if !readable {
            return;
        }
        let controller = self.ctx.controller.clone();
        let weak = Rc::downgrade(self);
        let id = file.id.clone();
        on_main(
            move |done| controller.read_tool_file(&id, done),
            move |result| {
                let Some(v) = weak.upgrade() else { return };
                if v.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(content) => v.adopt(content),
                    Err(e) => {
                        if let Some(editor) = v.editor.borrow_mut().as_mut() {
                            editor.read_failed(&e);
                        }
                        v.update_editor();
                    }
                }
            },
        );
    }

    fn adopt(self: &Rc<Self>, content: ToolFileContent) {
        let text = content.content.clone();
        if let Some(editor) = self.editor.borrow_mut().as_mut() {
            editor.loaded(content);
        }
        self.set_text(&text);
        self.update_editor();
    }

    fn set_text(&self, text: &str) {
        self.loading_text.set(true);
        self.text.buffer().set_text(text);
        self.loading_text.set(false);
    }

    fn revert(self: &Rc<Self>) {
        let text = {
            let mut editor = self.editor.borrow_mut();
            let Some(editor) = editor.as_mut() else {
                return;
            };
            editor.revert();
            editor.text().to_string()
        };
        self.set_text(&text);
        self.update_editor();
    }

    /// Saves the open file. `then` runs after a successful save.
    fn save(self: &Rc<Self>, then: Option<Box<dyn FnOnce()>>) {
        let request = self
            .editor
            .borrow_mut()
            .as_mut()
            .and_then(Editor::begin_save);
        let Some(request) = request else { return };
        self.update_editor();
        let controller = self.ctx.controller.clone();
        let weak = Rc::downgrade(self);
        let (sent, id) = (request.content.clone(), request.id.clone());
        let generation = self.generation.get();
        on_main(
            move |done| {
                controller.save_tool_file(&request.id, &request.content, request.revision, done)
            },
            move |result| {
                let Some(v) = weak.upgrade() else { return };
                let current = v.editor.borrow().as_ref().map(|e| e.file().id.clone());
                if current.as_deref() != Some(id.as_str()) || v.generation.get() != generation {
                    return;
                }
                let ok = result.is_ok();
                let name = v
                    .editor
                    .borrow()
                    .as_ref()
                    .map(|e| e.file().name.clone())
                    .unwrap_or_default();
                if let Some(editor) = v.editor.borrow_mut().as_mut() {
                    editor.save_finished(&sent, result);
                }
                v.update_editor();
                if ok {
                    v.ctx.toast(&format!("Saved {name}"));
                    if let Some(then) = then {
                        then();
                    }
                }
            },
        );
    }

    /// After a conflict: show the file as it is on disk.
    fn reload(self: &Rc<Self>) {
        let Some(id) = self.editor.borrow().as_ref().map(|e| e.file().id.clone()) else {
            return;
        };
        let generation = self.generation.get();
        let controller = self.ctx.controller.clone();
        let weak = Rc::downgrade(self);
        on_main(
            move |done| controller.read_tool_file(&id, done),
            move |result| {
                let Some(v) = weak.upgrade() else { return };
                // The owner opened another file meanwhile: this answer belongs to the old one.
                if v.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(content) => {
                        let text = content.content.clone();
                        if let Some(editor) = v.editor.borrow_mut().as_mut() {
                            editor.reload(content);
                        }
                        v.set_text(&text);
                        v.update_editor();
                    }
                    Err(e) => v.ctx.report(&e),
                }
            },
        );
    }

    /// After a conflict: keep my text and save it over the file as it is now.
    fn keep_editing(self: &Rc<Self>) {
        let Some(id) = self.editor.borrow().as_ref().map(|e| e.file().id.clone()) else {
            return;
        };
        let generation = self.generation.get();
        let controller = self.ctx.controller.clone();
        let weak = Rc::downgrade(self);
        on_main(
            move |done| controller.read_tool_file(&id, done),
            move |result| {
                let Some(v) = weak.upgrade() else { return };
                if v.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(content) => {
                        if let Some(editor) = v.editor.borrow_mut().as_mut() {
                            editor.keep_editing(content);
                        }
                        v.update_editor();
                    }
                    Err(e) => v.ctx.report(&e),
                }
            },
        );
    }

    // ----- what the editor shows -----

    fn update_editor(self: &Rc<Self>) {
        let editor = self.editor.borrow();
        let Some(editor) = editor.as_ref() else {
            return;
        };
        let file = editor.file();
        self.title.set_text(&if editor.is_dirty() {
            format!("{} \u{2022}", file.name)
        } else {
            file.name.clone()
        });
        let mut subtitle = describe_file(file);
        if editor.is_dirty() {
            subtitle.push_str(" - unsaved changes");
        }
        subtitle.push_str(&format!(" - {}", file.path));
        self.subtitle.set_text(&subtitle);
        self.subtitle.set_tooltip_text(Some(&file.path));
        self.save.set_sensitive(editor.can_save());
        self.revert
            .set_sensitive(editor.is_dirty() && editor.is_editable());
        self.text.set_editable(editor.is_editable());
        for (id, mark) in self.marks.borrow().iter() {
            mark.set_visible(*id == file.id && editor.is_dirty());
        }

        clear_box(&self.banner);
        for class in ["warning", "info", "error"] {
            self.banner.remove_css_class(class);
        }
        let message = |text: &str| {
            let l = label(text);
            l.set_wrap(true);
            l.set_hexpand(true);
            l.set_selectable(true);
            l
        };
        match editor.phase() {
            Phase::Conflict(core_message) => {
                self.banner.set_visible(true);
                self.banner.add_css_class("warning");
                self.banner.append(&message(&format!(
                    "{core_message} Reload to see the new version, or keep editing: saving then replaces the version on disk (Core keeps a backup)."
                )));
                let reload = gtk::Button::with_label("Reload");
                let keep = gtk::Button::with_label("Keep Editing");
                for b in [&reload, &keep] {
                    b.set_valign(gtk::Align::Center);
                }
                let weak = Rc::downgrade(self);
                reload.connect_clicked(move |_| {
                    if let Some(v) = weak.upgrade() {
                        v.reload();
                    }
                });
                let weak = Rc::downgrade(self);
                keep.connect_clicked(move |_| {
                    if let Some(v) = weak.upgrade() {
                        v.keep_editing();
                    }
                });
                self.banner.append(&reload);
                self.banner.append(&keep);
            }
            Phase::Refused(core_message) => {
                self.banner.set_visible(true);
                self.banner.add_css_class("error");
                self.banner
                    .append(&gtk::Image::from_icon_name("dialog-error-symbolic"));
                self.banner
                    .append(&message(&format!("Not saved. {core_message}")));
            }
            Phase::Unreadable(problem) => {
                self.banner.set_visible(true);
                self.banner.add_css_class("error");
                self.banner
                    .append(&gtk::Image::from_icon_name("dialog-error-symbolic"));
                self.banner.append(&message(problem));
            }
            Phase::Loading | Phase::Saving => self.banner.set_visible(false),
            Phase::Ready => match status_line(file) {
                Some(line) if !file.exists => {
                    self.banner.set_visible(true);
                    self.banner.add_css_class("info");
                    self.banner.append(&message(&line));
                }
                _ => self.banner.set_visible(false),
            },
        }
        let _ = &self.status;
    }
}
