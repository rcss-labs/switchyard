//! Pictures and files for an agent (docs/api.md, "Attachments"): the files of a form that starts
//! one, and what is dropped or pasted on a running terminal. Core copies them; this app gives
//! paths. A picture from the clipboard is written into this app's own cache folder, and removed
//! once it was copied.

use crate::ctx::{Ctx, UiCommand};
use crate::terminal::Terminals;
use crate::util::*;
use adw::prelude::*;
use app_core::attach::{all_files, block, offer, FileSet, Offer, TERMINAL_CHANGED};
use app_core::{RpcError, RpcResult};
use gtk::{gdk, gio, glib, pango};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use switchyard_proto::*;
use vte::prelude::*;

/// What was dropped or pasted and can be used.
pub enum Given {
    Files(Vec<PathBuf>),
    Picture(gdk::Texture),
}

fn pictures_root() -> PathBuf {
    glib::user_cache_dir().join("switchyard")
}

fn pictures_folder() -> PathBuf {
    pictures_root().join(format!("pictures-{}", std::process::id()))
}

/// Removes the pictures of this run when the app goes, and those of runs that are gone.
pub fn sweep() {
    let _ = std::fs::remove_dir_all(pictures_folder());
    let Ok(folders) = std::fs::read_dir(pictures_root()) else {
        return;
    };
    for folder in folders.flatten() {
        let name = folder.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix("pictures-"));
        if pid.is_some_and(|pid| !Path::new("/proc").join(pid).exists()) {
            let _ = std::fs::remove_dir_all(folder.path());
        }
    }
}

/// A picture on its way into a file of this app's own. A large one takes a second, so it is
/// encoded and written aside.
struct Writing {
    path: PathBuf,
    thread: std::thread::JoinHandle<Result<(), String>>,
}

impl Writing {
    /// The receiver is told when the file is there, or cannot be.
    fn start(texture: gdk::Texture) -> Result<(Writing, async_channel::Receiver<()>), String> {
        static NUMBER: AtomicU32 = AtomicU32::new(1);
        let folder = pictures_folder();
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(|e| e.to_string())?;
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!("picture-{number}.png"));
        let (tell, told) = async_channel::bounded(1);
        let target = path.clone();
        let thread = std::thread::spawn(move || {
            let written = save(&texture, &target).map_err(|e| e.to_string());
            let _ = tell.try_send(());
            written
        });
        Ok((Writing { path, thread }, told))
    }

    /// Waits for the file.
    fn finish(self) -> Result<PathBuf, String> {
        match self.thread.join() {
            Ok(Ok(())) => Ok(self.path),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the picture could not be written".into()),
        }
    }
}

/// What is on the clipboard may be private: the file is the owner's alone.
fn save(texture: &gdk::Texture, path: &Path) -> std::io::Result<()> {
    let png = texture.save_to_png_bytes();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(&png)
}

fn local_paths(list: &gdk::FileList) -> Vec<PathBuf> {
    list.files().iter().filter_map(|f| f.path()).collect()
}

/// Whether a drop of this is taken at all.
pub(crate) fn takes(value: &glib::Value, files_only: bool) -> bool {
    value.get::<gdk::Texture>().is_ok()
        || value.get::<gdk::FileList>().is_ok_and(|list| {
            let paths = local_paths(&list);
            match files_only {
                true => all_files(&paths),
                false => !paths.is_empty(),
            }
        })
}

/// A drop on `widget`: files of this computer, or a picture. Anything else is left to whoever
/// takes it.
fn drop_target(
    widget: &impl IsA<gtk::Widget>,
    files_only: bool,
    take: impl Fn(Given) -> bool + 'static,
) {
    let target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    // A picture is asked for first: dragged from a web page it comes with an address, which is
    // no file.
    target.set_types(&[gdk::Texture::static_type(), gdk::FileList::static_type()]);
    target.set_propagation_phase(gtk::PropagationPhase::Capture);
    // Read while it is dragged over, so that what cannot be used is not taken and then ignored.
    target.set_preload(true);
    target.connect_value_notify(move |target| {
        if target.value().is_some_and(|v| !takes(&v, files_only)) {
            target.reject();
        }
    });
    target.connect_drop(move |_, value, _, _| {
        if !takes(value, files_only) {
            return false;
        }
        if let Ok(texture) = value.get::<gdk::Texture>() {
            return take(Given::Picture(texture));
        }
        match value.get::<gdk::FileList>().map(|list| local_paths(&list)) {
            Ok(paths) if !paths.is_empty() => take(Given::Files(paths)),
            _ => false,
        }
    });
    widget.add_controller(target);
}

/// Whether the clipboard may hold something to take, and reads it: `usual` runs when it turns out
/// to be text after all.
fn paste(widget: &gtk::Widget, take: Rc<dyn Fn(Given)>, usual: Rc<dyn Fn()>) -> bool {
    let clipboard = widget.clipboard();
    let formats = clipboard.formats().union_deserialize_types();
    let files = formats.contains_type(gdk::FileList::static_type());
    let picture = formats.contains_type(gdk::Texture::static_type());
    if !files && !picture {
        return false;
    }
    let text = formats.contains_type(glib::Type::STRING);
    glib::spawn_future_local(async move {
        let priority = glib::Priority::DEFAULT;
        let local = match files {
            true => clipboard
                .read_value_future(gdk::FileList::static_type(), priority)
                .await
                .ok()
                .and_then(|v| v.get::<gdk::FileList>().ok())
                .map(|list| local_paths(&list))
                .unwrap_or_default(),
            false => vec![],
        };
        let words = match text && local.is_empty() {
            true => clipboard.read_text_future().await.ok().flatten(),
            false => None,
        };
        match offer(local, picture, words.as_deref()) {
            Offer::Files(paths) => take(Given::Files(paths)),
            Offer::Picture => match clipboard.read_texture_future().await {
                Ok(Some(texture)) => take(Given::Picture(texture)),
                _ => usual(),
            },
            Offer::Nothing => usual(),
        }
    });
    true
}

/// The files of one form that starts agents.
pub struct FilesPart {
    ctx: Rc<Ctx>,
    pub root: gtk::Box,
    pub set: Rc<RefCell<FileSet>>,
    list: gtk::ListBox,
    /// Shown when the Runner of a computer is too old to take files.
    without: gtk::Button,
    skip: Cell<bool>,
    /// Archives and logs, which go as log bundles. Only their paths: none is read here.
    bundles: RefCell<Vec<PathBuf>>,
    /// Calls on their way that name these files.
    busy: Cell<u32>,
    /// Pictures that are not written yet, with their sizes.
    writing: RefCell<Vec<(Writing, (i32, i32))>>,
}

impl FilesPart {
    /// None for a Core that cannot take files.
    pub fn new(ctx: &Rc<Ctx>) -> Option<Rc<FilesPart>> {
        if !ctx.controller.snapshot().has(CAPABILITY_ATTACHMENTS) {
            return None;
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.add_css_class("sy-files");
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_visible(false);
        root.append(&list);
        let add = gtk::Button::with_label("Add files\u{2026}");
        add.set_widget_name("sy-files-add");
        add.set_halign(gtk::Align::Start);
        add.set_tooltip_text(Some("Or drop or paste pictures and files here"));
        root.append(&add);
        let without = gtk::Button::with_label("Start without the files");
        without.set_widget_name("sy-files-without");
        without.set_halign(gtk::Align::Start);
        without.set_visible(false);
        root.append(&without);
        let part = Rc::new(FilesPart {
            ctx: ctx.clone(),
            root,
            set: ctx.new_files(),
            list,
            without,
            skip: Cell::new(false),
            bundles: RefCell::default(),
            busy: Cell::new(0),
            writing: RefCell::new(vec![]),
        });
        let weak = Rc::downgrade(&part);
        add.connect_clicked(move |button| {
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Add files");
            let window = button.root().and_then(|r| r.downcast::<gtk::Window>().ok());
            let weak = weak.clone();
            dialog.open_multiple(window.as_ref(), gio::Cancellable::NONE, move |chosen| {
                let (Some(part), Ok(chosen)) = (weak.upgrade(), chosen) else {
                    return;
                };
                let paths = (0..chosen.n_items())
                    .filter_map(|at| chosen.item(at).and_downcast::<gio::File>())
                    .filter_map(|file| file.path())
                    .collect();
                part.take(Given::Files(paths));
            });
        });
        let given = ctx.screen_files.take();
        if !given.is_empty() {
            part.take(Given::Files(given));
        }
        Some(part)
    }

    /// "Start without the files" presses `start` with no files for that once.
    pub fn start_without(self: &Rc<Self>, start: &gtk::Button) {
        let (weak, start) = (Rc::downgrade(self), start.downgrade());
        self.without.connect_clicked(move |_| {
            if let (Some(part), Some(start)) = (weak.upgrade(), start.upgrade()) {
                // Kept until the starts have their answers: some are sent a moment later.
                part.skip.set(true);
                start.emit_clicked();
            }
        });
    }

    /// The kind that is chosen takes no pictures: they stay listed and say so.
    pub fn no_pictures_for(self: &Rc<Self>, name: Option<&'static str>) {
        self.set.borrow_mut().no_pictures_for(name);
        self.draw();
    }

    /// What a start names; the call is counted until `sent`.
    pub fn take_paths(self: &Rc<Self>) -> Vec<String> {
        self.written(None);
        self.busy.set(self.busy.get() + 1);
        match self.skip.get() {
            true => vec![],
            false => self.set.borrow().paths(),
        }
    }

    /// The bundles a start names.
    pub fn bundle_paths(&self) -> Vec<String> {
        let bundles = self.bundles.borrow();
        bundles
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    /// How a start that `take_paths` counted ended.
    pub fn sent(&self, error: Option<&RpcError>) {
        self.busy.set(self.busy.get().saturating_sub(1));
        if self.busy.get() == 0 {
            self.skip.set(false);
        }
        if let Some(error) = error {
            let old = error.to_string().contains("Update Switchyard on");
            self.without
                .set_visible(old && !self.set.borrow().is_empty());
        }
    }

    /// Everything the form was to start is started: nothing is left to give.
    pub fn done(self: &Rc<Self>) {
        if self.busy.get() == 0 {
            self.set.borrow_mut().clear();
            self.bundles.borrow_mut().clear();
            self.without.set_visible(false);
            self.draw();
        }
    }

    /// The form is closed: the files go, unless a start on its way still names them.
    pub fn closed(&self) {
        for (writing, _) in self.writing.take() {
            if let Ok(path) = writing.finish() {
                let _ = std::fs::remove_file(path);
            }
        }
        if self.busy.get() == 0 {
            self.set.borrow_mut().clear();
        }
    }

    /// Drop and Ctrl+V anywhere on `form`; text pasted into a field stays the field's.
    pub fn accept_on(self: &Rc<Self>, form: &impl IsA<gtk::Widget>) {
        let weak = Rc::downgrade(self);
        drop_target(form, false, move |given| {
            let Some(part) = weak.upgrade() else {
                return false;
            };
            part.take(given)
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |keys, key, _, modifiers| {
            let v = matches!(key, gdk::Key::v | gdk::Key::V);
            let Some(form) = keys.widget() else {
                return glib::Propagation::Proceed;
            };
            if !v || !modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            let weak = weak.clone();
            let take: Rc<dyn Fn(Given)> = Rc::new(move |given| {
                if let Some(part) = weak.upgrade() {
                    part.take(given);
                }
            });
            let field = form.root().and_then(|r| r.focus());
            let usual: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(field) = &field {
                    let _ = field.activate_action("clipboard.paste", None);
                }
            });
            match paste(&form, take, usual) {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        form.add_controller(keys);
    }

    /// Whether something was added: only then was a drop taken.
    pub fn take(self: &Rc<Self>, given: Given) -> bool {
        let mut added = false;
        // Files chosen now are meant to go.
        self.skip.set(false);
        match given {
            Given::Files(paths) => {
                let capabilities = self.ctx.controller.snapshot().capabilities;
                for path in paths {
                    if is_bundle_path(&capabilities, &path) {
                        let mut held = self.bundles.borrow_mut();
                        if !held.contains(&path) {
                            held.push(path);
                        }
                        added = true;
                        continue;
                    }
                    let size = gtk::gdk_pixbuf::Pixbuf::file_info(&path).map(|(_, w, h)| (w, h));
                    added |= self.set.borrow_mut().add(&path, size, false);
                }
            }
            Given::Picture(texture) => {
                let size = (texture.width(), texture.height());
                match Writing::start(texture) {
                    Ok((writing, told)) => {
                        let path = writing.path.clone();
                        self.writing.borrow_mut().push((writing, size));
                        let weak = Rc::downgrade(self);
                        glib::spawn_future_local(async move {
                            let _ = told.recv().await;
                            match weak.upgrade() {
                                Some(part) => part.written(Some(&path)),
                                None => drop(std::fs::remove_file(path)),
                            }
                        });
                        added = true;
                    }
                    Err(e) => self.ctx.toast(&format!("Could not keep the picture: {e}")),
                }
            }
        }
        self.draw();
        added
    }

    /// Adds the picture that was written to `path`, or waits for every one.
    fn written(self: &Rc<Self>, path: Option<&Path>) {
        let ready: Vec<_> = {
            let mut writing = self.writing.borrow_mut();
            let (ready, rest) = writing
                .drain(..)
                .partition(|(w, _)| path.is_none_or(|p| w.path == p));
            *writing = rest;
            ready
        };
        if ready.is_empty() {
            return;
        }
        for (writing, size) in ready {
            match writing.finish() {
                Ok(path) => {
                    self.set.borrow_mut().add(&path, Some(size), true);
                }
                Err(e) => self.ctx.toast(&format!("Could not keep the picture: {e}")),
            }
        }
        self.draw();
    }

    fn draw(self: &Rc<Self>) {
        clear_list(&self.list);
        let chips = self.set.borrow().chips();
        let bundles = self.bundles.borrow().clone();
        self.list
            .set_visible(!chips.is_empty() || !bundles.is_empty());
        for path in bundles {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.set_margin_top(4);
            line.set_margin_bottom(4);
            line.set_margin_start(10);
            line.set_margin_end(6);
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            let name = label(&app_core::copies::visible(&file));
            name.set_ellipsize(pango::EllipsizeMode::Middle);
            name.set_hexpand(true);
            line.append(&name);
            let info = dim_label("Log bundle");
            info.add_css_class("caption");
            line.append(&info);
            let remove = icon_button("window-close-symbolic", "Remove");
            remove.add_css_class("flat");
            let weak = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(part) = weak.upgrade() {
                    part.bundles.borrow_mut().retain(|p| p != &path);
                    part.draw();
                }
            });
            line.append(&remove);
            let row = gtk::ListBoxRow::new();
            row.set_activatable(false);
            row.set_widget_name("sy-bundle-chosen");
            row.set_child(Some(&line));
            self.list.append(&row);
        }
        for chip in chips {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.set_margin_top(4);
            line.set_margin_bottom(4);
            line.set_margin_start(10);
            line.set_margin_end(6);
            let name = label(&chip.name);
            name.set_ellipsize(pango::EllipsizeMode::Middle);
            name.set_hexpand(true);
            line.append(&name);
            let info = dim_label(chip.problem.unwrap_or(&chip.info));
            info.add_css_class("caption");
            if chip.problem.is_some() {
                info.add_css_class("error");
            }
            line.append(&info);
            let remove = icon_button("window-close-symbolic", "Remove");
            remove.add_css_class("flat");
            let (weak, path) = (Rc::downgrade(self), chip.path.clone());
            remove.connect_clicked(move |_| {
                if let Some(part) = weak.upgrade() {
                    part.set.borrow_mut().remove(&path);
                    part.draw();
                }
            });
            line.append(&remove);
            let row = gtk::ListBoxRow::new();
            row.set_activatable(false);
            row.set_widget_name("sy-file");
            row.set_child(Some(&line));
            self.list.append(&row);
        }
    }
}

// ----- a running agent -----

/// Drop, Ctrl+Shift+V and the menu's Paste on the terminal of `id`.
pub fn accept_on_terminal(
    ctx: &Rc<Ctx>,
    terminals: &Rc<Terminals>,
    id: &str,
    terminal: &vte::Terminal,
) {
    let taker = {
        let (ctx, terminals, id) = (ctx.clone(), Rc::downgrade(terminals), id.to_string());
        move |given| match terminals.upgrade() {
            // A folder, or anything that is no file, is left to the terminal.
            Some(terminals) if !matches!(&given, Given::Files(paths) if !all_files(paths)) => {
                give(&ctx, &terminals, &id, given);
                true
            }
            _ => false,
        }
    };
    let taker: Rc<dyn Fn(Given) -> bool> = Rc::new(taker);
    let (ctx_drop, take) = (ctx.clone(), taker.clone());
    drop_target(terminal, true, move |given| {
        ctx_drop.controller.snapshot().has(CAPABILITY_ATTACHMENTS) && take(given)
    });
    // The menu's Paste comes here too.
    let action = gio::SimpleAction::new("paste", None);
    let (ctx_menu, take, weak) = (ctx.clone(), taker.clone(), terminal.downgrade());
    action.connect_activate(move |_, _| {
        if let Some(terminal) = weak.upgrade() {
            paste_into(&ctx_menu, &terminal, take.clone());
        }
    });
    let actions = gio::SimpleActionGroup::new();
    actions.add_action(&action);
    terminal.insert_action_group("files", Some(&actions));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (ctx, take) = (ctx.clone(), taker);
    keys.connect_key_pressed(move |keys, key, _, modifiers| {
        let chord = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
        let v = matches!(key, gdk::Key::v | gdk::Key::V);
        let terminal = keys.widget().and_downcast::<vte::Terminal>();
        let Some(terminal) = terminal.filter(|_| v && modifiers.contains(chord)) else {
            return glib::Propagation::Proceed;
        };
        paste_into(&ctx, &terminal, take.clone());
        glib::Propagation::Stop
    });
    terminal.add_controller(keys);
}

/// What is pasted: files and pictures go by Core, the rest the terminal pastes itself.
fn paste_into(ctx: &Ctx, terminal: &vte::Terminal, take: Rc<dyn Fn(Given) -> bool>) {
    let target = terminal.clone();
    let usual: Rc<dyn Fn()> = Rc::new(move || target.paste_clipboard());
    let given: Rc<dyn Fn(Given)> = Rc::new(move |given| {
        take(given);
    });
    let files = ctx.controller.snapshot().has(CAPABILITY_ATTACHMENTS);
    if !files || !paste(terminal.upcast_ref(), given, usual.clone()) {
        usual();
    }
}

fn is_bundle_path(capabilities: &[String], path: &Path) -> bool {
    // A folder is never one, whatever its name.
    !path.is_dir()
        && path.file_name().is_some_and(|name| {
            app_core::bundles::goes_as_bundle(capabilities, &name.to_string_lossy())
        })
}

/// Has Core copy what was given and pastes the paths into the agent's terminal, without Return.
pub fn give(ctx: &Rc<Ctx>, terminals: &Rc<Terminals>, id: &str, given: Given) {
    // Archives and logs go as log bundles: Core unpacks them, and they need no terminal yet.
    let given = match given {
        Given::Files(paths) => {
            let capabilities = ctx.controller.snapshot().capabilities;
            let (bundles, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths
                .into_iter()
                .partition(|p| is_bundle_path(&capabilities, p));
            if !bundles.is_empty() && !ctx.controller.snapshot().is_connected() {
                ctx.toast("Not connected: the bundle was not added. Drop it again.");
                return;
            }
            for path in &bundles {
                ctx.controller
                    .add_bundle(id, &path.to_string_lossy(), false);
            }
            if !bundles.is_empty() {
                ctx.command(UiCommand::OpenAgent(
                    id.to_string(),
                    Some(app_core::panel::Panel::Bundles),
                ));
            }
            if rest.is_empty() {
                return;
            }
            Given::Files(rest)
        }
        given => given,
    };
    let Some(terminal) = terminals.typable(id) else {
        ctx.toast("There is no terminal to paste into: nothing was copied.");
        return;
    };
    // A dialog on the agent's screen would take what is pasted: nothing is copied for it.
    if let Some(why) = blocked(ctx, id) {
        ctx.giving.borrow_mut().refuse(id, why);
        terminals.sync_files(id);
        return;
    }
    terminals.owner_gave(id);
    ctx.giving.borrow_mut().begin(id);
    terminals.sync_files(id);
    let to = To {
        ctx: ctx.clone(),
        terminals: Rc::downgrade(terminals),
        id: id.to_string(),
        terminal,
    };
    match given {
        Given::Files(paths) => {
            let paths = paths.iter().map(|p| p.to_string_lossy().into_owned());
            to.attach(paths.collect(), FileSet::default());
        }
        Given::Picture(texture) => match Writing::start(texture) {
            Ok((writing, told)) => {
                glib::spawn_future_local(async move {
                    let _ = told.recv().await;
                    match writing.finish() {
                        Ok(path) => {
                            // Removes the picture when it goes, after the call.
                            let mut files = FileSet::default();
                            files.add(&path, None, true);
                            to.attach(vec![path.to_string_lossy().into_owned()], files);
                        }
                        Err(e) => to.not_kept(e),
                    }
                });
            }
            Err(e) => to.not_kept(e),
        },
    }
}

/// The terminal a paste was made on.
struct To {
    ctx: Rc<Ctx>,
    terminals: std::rc::Weak<Terminals>,
    id: String,
    terminal: vte::Terminal,
}

impl To {
    fn not_kept(&self, why: String) {
        let error = RpcError::Local(format!("Could not keep the picture: {why}"));
        self.ctx
            .giving
            .borrow_mut()
            .finish(&self.id, Err(&error), None);
        if let Some(terminals) = self.terminals.upgrade() {
            terminals.sync_files(&self.id);
        }
    }

    fn attach(self, paths: Vec<String>, files: FileSet) {
        let params = AttachFiles {
            id: self.id.clone(),
            paths,
        };
        let ctx = self.ctx.clone();
        ctx.call(
            method::SESSIONS_ATTACH,
            json!(params),
            move |result: RpcResult<Attached>| {
                drop(files);
                self.answered(result);
            },
        );
    }

    fn answered(&self, result: RpcResult<Attached>) {
        let terminals = self.terminals.upgrade();
        let same = terminals
            .as_ref()
            .and_then(|t| t.typable(&self.id))
            .is_some_and(|now| now == self.terminal);
        let why = match same {
            true => blocked(&self.ctx, &self.id),
            false => Some(TERMINAL_CHANGED),
        };
        let text = self
            .ctx
            .giving
            .borrow_mut()
            .finish(&self.id, result.as_ref(), why);
        let Some(terminals) = terminals else {
            return;
        };
        if let Some(text) = text {
            terminals.paste_path(&self.id, &self.terminal, &text);
            // The answer may be late: the keyboard is not taken from where the owner types now.
            let focus = self.terminal.root().and_then(|r| r.focus());
            if focus.is_none_or(|f| f == *self.terminal.upcast_ref::<gtk::Widget>()) {
                self.terminal.grab_focus();
            }
        }
        terminals.sync_files(&self.id);
    }
}

/// A dialog on the agent's screen would take what is pasted.
fn blocked(ctx: &Ctx, id: &str) -> Option<&'static str> {
    ctx.controller.snapshot().agents.get(id).and_then(block)
}
