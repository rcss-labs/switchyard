//! The look of the terminal inside the app: the one of the desktop's own terminal, read from its settings.
//! Ptyxis (Ubuntu 26.04) is preferred when the desktop uses it, GNOME Terminal (Ubuntu 24.04) otherwise,
//! and when neither is installed the terminal keeps VTE's own defaults with the system monospace font.
//!
//! Everything here reads through [`Store`], which answers `None` for a schema or key that is not installed:
//! `gio::Settings::new` aborts the process on a missing schema, so the real store looks the schema up first.
//! The pure part (`load`) is tested with a fake store; the GSettings and file access are at the bottom.

use gtk::gio::prelude::SettingsExt;
use gtk::glib;

const INTERFACE: &str = "org.gnome.desktop.interface";
const PTYXIS: &str = "org.gnome.Ptyxis";
const PTYXIS_PROFILE: &str = "org.gnome.Ptyxis.Profile";
const GT_SETTINGS: &str = "org.gnome.Terminal.Legacy.Settings";
const GT_PROFILES: &str = "org.gnome.Terminal.ProfilesList";
const GT_PROFILE: &str = "org.gnome.Terminal.Legacy.Profile";
/// Used for the profile of a Ptyxis that was never started: its keys then hold the schema's defaults.
const PTYXIS_NO_PROFILE_PATH: &str = "/org/gnome/Ptyxis/Profiles/none/";

/// Answers a setting, or `None` when the schema or the key is not installed.
pub trait Store {
    fn value(&self, schema: &str, path: Option<&str>, key: &str) -> Option<glib::Variant>;
    /// The desktop's terminals in order of preference: the desktop ids in the `xdg-terminals.list` that
    /// `xdg-terminal-exec` (the desktop's default terminal, since the `exec` setting is deprecated) reads.
    fn preferred_terminals(&self) -> Vec<String>;
    /// The text of a Ptyxis palette file (`[Palette]`, `[Light]`, `[Dark]`), by the name Ptyxis stores.
    fn ptyxis_palette(&self, name: &str) -> Option<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Block,
    IBeam,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blink {
    System,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBlink {
    Never,
    Focused,
    Unfocused,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrollbar {
    System,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Ptyxis,
    GnomeTerminal,
    Vte,
}

/// Colours are CSS strings as the terminals store them; `None` leaves VTE's default.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub source: Source,
    pub variant: Variant,
    pub font: Option<String>,
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub palette: Vec<String>,
    pub bold: Option<String>,
    pub cursor_background: Option<String>,
    pub cursor_foreground: Option<String>,
    pub highlight_background: Option<String>,
    pub highlight_foreground: Option<String>,
    pub cursor_shape: Shape,
    pub cursor_blink: Blink,
    pub text_blink: TextBlink,
    pub bold_is_bright: bool,
    pub cell_height_scale: f64,
    pub cell_width_scale: f64,
    /// `None`: VTE's default; a negative number: unlimited.
    pub scrollback_lines: Option<i64>,
    pub scroll_on_output: bool,
    pub scroll_on_keystroke: bool,
    pub audible_bell: bool,
    pub scrollbar: Scrollbar,
    pub word_char_exceptions: Option<String>,
}

impl Look {
    fn vte_defaults(variant: Variant, font: Option<String>) -> Look {
        Look {
            source: Source::Vte,
            variant,
            font,
            foreground: None,
            background: None,
            palette: vec![],
            bold: None,
            cursor_background: None,
            cursor_foreground: None,
            highlight_background: None,
            highlight_foreground: None,
            cursor_shape: Shape::Block,
            cursor_blink: Blink::System,
            text_blink: TextBlink::Always,
            bold_is_bright: false,
            cell_height_scale: 1.0,
            cell_width_scale: 1.0,
            scrollback_lines: None,
            scroll_on_output: true,
            scroll_on_keystroke: false,
            audible_bell: true,
            scrollbar: Scrollbar::System,
            word_char_exceptions: None,
        }
    }
}

fn string(store: &dyn Store, schema: &str, path: Option<&str>, key: &str) -> Option<String> {
    store.value(schema, path, key)?.str().map(str::to_owned)
}
fn boolean(store: &dyn Store, schema: &str, path: Option<&str>, key: &str) -> Option<bool> {
    store.value(schema, path, key)?.get::<bool>()
}
fn double(store: &dyn Store, schema: &str, path: Option<&str>, key: &str) -> Option<f64> {
    store.value(schema, path, key)?.get::<f64>()
}
fn integer(store: &dyn Store, schema: &str, path: Option<&str>, key: &str) -> Option<i64> {
    store.value(schema, path, key)?.get::<i32>().map(i64::from)
}
fn strings(store: &dyn Store, schema: &str, path: Option<&str>, key: &str) -> Option<Vec<String>> {
    store.value(schema, path, key)?.get::<Vec<String>>()
}

fn shape(nick: Option<String>) -> Shape {
    match nick.as_deref() {
        Some("ibeam") => Shape::IBeam,
        Some("underline") => Shape::Underline,
        _ => Shape::Block,
    }
}
fn blink(nick: Option<String>) -> Blink {
    match nick.as_deref() {
        Some("on") => Blink::On,
        Some("off") => Blink::Off,
        _ => Blink::System,
    }
}
fn text_blink(nick: Option<String>) -> TextBlink {
    match nick.as_deref() {
        Some("never") => TextBlink::Never,
        Some("focused") => TextBlink::Focused,
        Some("unfocused") => TextBlink::Unfocused,
        _ => TextBlink::Always,
    }
}

/// What the desktop's own light or dark setting says.
fn desktop_variant(store: &dyn Store) -> Variant {
    match string(store, INTERFACE, None, "color-scheme").as_deref() {
        Some("prefer-dark") => Variant::Dark,
        _ => Variant::Light,
    }
}

/// `system`, `light` or `dark`, as both terminals store their own choice.
fn chosen_variant(store: &dyn Store, choice: Option<String>) -> Variant {
    match choice.as_deref() {
        Some("light") => Variant::Light,
        Some("dark") => Variant::Dark,
        _ => desktop_variant(store),
    }
}

fn system_font(store: &dyn Store) -> Option<String> {
    string(store, INTERFACE, None, "monospace-font-name").filter(|f| !f.is_empty())
}

/// Which terminal the desktop uses: the first of its preferred terminals that is installed and that we can
/// read, else Ptyxis if installed, else GNOME Terminal if installed.
fn desktop_terminal(store: &dyn Store) -> Source {
    let ptyxis = store.value(PTYXIS, None, "profile-uuids").is_some();
    let gnome = store.value(GT_PROFILES, None, "default").is_some();
    for id in store.preferred_terminals() {
        let id = id.to_lowercase();
        if id.contains("ptyxis") && ptyxis {
            return Source::Ptyxis;
        }
        if (id.contains("gnome-terminal") || id.contains("org.gnome.terminal")) && gnome {
            return Source::GnomeTerminal;
        }
    }
    if ptyxis {
        Source::Ptyxis
    } else if gnome {
        Source::GnomeTerminal
    } else {
        Source::Vte
    }
}

pub fn load(store: &dyn Store) -> Look {
    match desktop_terminal(store) {
        Source::Ptyxis => ptyxis(store),
        Source::GnomeTerminal => gnome_terminal(store),
        Source::Vte => Look::vte_defaults(desktop_variant(store), system_font(store)),
    }
}

/// One variant of a Ptyxis palette file.
#[derive(Debug, Default, PartialEq)]
struct PaletteColors {
    foreground: Option<String>,
    background: Option<String>,
    cursor: Option<String>,
    cursor_foreground: Option<String>,
    colors: Vec<String>,
}

fn parse_palette(text: &str, variant: Variant) -> Option<PaletteColors> {
    let file = glib::KeyFile::new();
    file.load_from_data(text, glib::KeyFileFlags::NONE).ok()?;
    let group = match variant {
        Variant::Light => "Light",
        Variant::Dark => "Dark",
    };
    let get = |key: &str| file.string(group, key).ok().map(|s| s.to_string());
    let colors: Vec<String> = (0..16).filter_map(|i| get(&format!("Color{i}"))).collect();
    if colors.len() != 16 {
        return None;
    }
    Some(PaletteColors {
        foreground: get("Foreground"),
        background: get("Background"),
        cursor: get("CursorBackground").or_else(|| get("Cursor")),
        cursor_foreground: get("CursorForeground"),
        colors,
    })
}

fn ptyxis(store: &dyn Store) -> Look {
    let variant = chosen_variant(store, string(store, PTYXIS, None, "interface-style"));
    let uuid = string(store, PTYXIS, None, "default-profile-uuid").unwrap_or_default();
    let path = if uuid.is_empty() {
        PTYXIS_NO_PROFILE_PATH.to_string()
    } else {
        format!("/org/gnome/Ptyxis/Profiles/{uuid}/")
    };
    let profile = Some(path.as_str());
    let mut look = Look::vte_defaults(variant, None);
    look.source = Source::Ptyxis;
    look.font = if boolean(store, PTYXIS, None, "use-system-font").unwrap_or(true) {
        system_font(store)
    } else {
        string(store, PTYXIS, None, "font-name").or_else(|| system_font(store))
    };
    look.cursor_shape = shape(string(store, PTYXIS, None, "cursor-shape"));
    look.cursor_blink = blink(string(store, PTYXIS, None, "cursor-blink-mode"));
    look.text_blink = text_blink(string(store, PTYXIS, None, "text-blink-mode"));
    look.audible_bell = boolean(store, PTYXIS, None, "audible-bell").unwrap_or(true);
    look.scrollbar = match string(store, PTYXIS, None, "scrollbar-policy").as_deref() {
        Some("always") => Scrollbar::Always,
        Some("never") => Scrollbar::Never,
        _ => Scrollbar::System,
    };
    look.word_char_exceptions = store
        .value(PTYXIS, None, "word-char-exceptions")
        .and_then(|v| v.get::<Option<String>>())
        .flatten();
    look.bold_is_bright =
        boolean(store, PTYXIS_PROFILE, profile, "bold-is-bright").unwrap_or(false);
    look.cell_height_scale =
        double(store, PTYXIS_PROFILE, profile, "cell-height-scale").unwrap_or(1.0);
    look.cell_width_scale =
        double(store, PTYXIS_PROFILE, profile, "cell-width-scale").unwrap_or(1.0);
    look.scroll_on_output =
        boolean(store, PTYXIS_PROFILE, profile, "scroll-on-output").unwrap_or(false);
    look.scroll_on_keystroke =
        boolean(store, PTYXIS_PROFILE, profile, "scroll-on-keystroke").unwrap_or(true);
    let limited = boolean(store, PTYXIS_PROFILE, profile, "limit-scrollback").unwrap_or(true);
    look.scrollback_lines = Some(if limited {
        integer(store, PTYXIS_PROFILE, profile, "scrollback-lines").unwrap_or(10_000)
    } else {
        -1
    });
    // The named palette: its variant for light or dark. A palette that cannot be read leaves VTE's colours.
    // Ptyxis itself falls back to its "gnome" palette for a name it does not know.
    let name = string(store, PTYXIS_PROFILE, profile, "palette").unwrap_or_default();
    let colors = [name.as_str(), "gnome"].into_iter().find_map(|n| {
        store
            .ptyxis_palette(n)
            .and_then(|t| parse_palette(&t, variant))
    });
    if let Some(colors) = colors {
        // The cursor text is the palette's own, or the background (the cursor then reads as a solid block).
        if colors.cursor.is_some() {
            look.cursor_foreground = colors
                .cursor_foreground
                .or_else(|| colors.background.clone());
        }
        look.foreground = colors.foreground;
        look.background = colors.background;
        look.cursor_background = colors.cursor;
        look.palette = colors.colors;
    }
    look
}

/// GNOME Terminal's "use theme colours" follows the window's light or dark theme; these are libadwaita's
/// colours for the content of a window in each.
fn theme_colors(variant: Variant) -> (&'static str, &'static str) {
    match variant {
        Variant::Light => ("#2e2e2e", "#ffffff"),
        Variant::Dark => ("#ffffff", "#1e1e1e"),
    }
}

fn gnome_terminal(store: &dyn Store) -> Look {
    let variant = chosen_variant(store, string(store, GT_SETTINGS, None, "theme-variant"));
    let uuid = string(store, GT_PROFILES, None, "default")
        .filter(|u| !u.is_empty())
        .or_else(|| strings(store, GT_PROFILES, None, "list").and_then(|l| l.into_iter().next()));
    let Some(uuid) = uuid else {
        return Look::vte_defaults(variant, system_font(store));
    };
    let path = format!("/org/gnome/terminal/legacy/profiles:/:{uuid}/");
    let p = Some(path.as_str());
    let mut look = Look::vte_defaults(variant, None);
    look.source = Source::GnomeTerminal;
    look.font = if boolean(store, GT_PROFILE, p, "use-system-font").unwrap_or(true) {
        system_font(store)
    } else {
        string(store, GT_PROFILE, p, "font").or_else(|| system_font(store))
    };
    if boolean(store, GT_PROFILE, p, "use-theme-colors").unwrap_or(true) {
        let (fg, bg) = theme_colors(variant);
        look.foreground = Some(fg.into());
        look.background = Some(bg.into());
    } else {
        look.foreground = string(store, GT_PROFILE, p, "foreground-color");
        look.background = string(store, GT_PROFILE, p, "background-color");
    }
    if !boolean(store, GT_PROFILE, p, "bold-color-same-as-fg").unwrap_or(true) {
        look.bold = string(store, GT_PROFILE, p, "bold-color");
    }
    if boolean(store, GT_PROFILE, p, "cursor-colors-set").unwrap_or(false) {
        look.cursor_background = string(store, GT_PROFILE, p, "cursor-background-color");
        look.cursor_foreground = string(store, GT_PROFILE, p, "cursor-foreground-color");
    }
    if boolean(store, GT_PROFILE, p, "highlight-colors-set").unwrap_or(false) {
        look.highlight_background = string(store, GT_PROFILE, p, "highlight-background-color");
        look.highlight_foreground = string(store, GT_PROFILE, p, "highlight-foreground-color");
    }
    if let Some(palette) = strings(store, GT_PROFILE, p, "palette").filter(|c| c.len() == 16) {
        look.palette = palette;
    }
    look.cursor_shape = shape(string(store, GT_PROFILE, p, "cursor-shape"));
    look.cursor_blink = blink(string(store, GT_PROFILE, p, "cursor-blink-mode"));
    look.text_blink = text_blink(string(store, GT_PROFILE, p, "text-blink-mode"));
    look.bold_is_bright = boolean(store, GT_PROFILE, p, "bold-is-bright").unwrap_or(false);
    look.cell_height_scale = double(store, GT_PROFILE, p, "cell-height-scale").unwrap_or(1.0);
    look.cell_width_scale = double(store, GT_PROFILE, p, "cell-width-scale").unwrap_or(1.0);
    look.audible_bell = boolean(store, GT_PROFILE, p, "audible-bell").unwrap_or(true);
    look.scrollbar = match string(store, GT_PROFILE, p, "scrollbar-policy").as_deref() {
        Some("never") => Scrollbar::Never,
        _ => Scrollbar::Always,
    };
    look.scroll_on_output = boolean(store, GT_PROFILE, p, "scroll-on-output").unwrap_or(true);
    look.scroll_on_keystroke = boolean(store, GT_PROFILE, p, "scroll-on-keystroke").unwrap_or(true);
    look.scrollback_lines = Some(
        if boolean(store, GT_PROFILE, p, "scrollback-unlimited").unwrap_or(false) {
            -1
        } else {
            integer(store, GT_PROFILE, p, "scrollback-lines").unwrap_or(10_000)
        },
    );
    look.word_char_exceptions = store
        .value(GT_PROFILE, p, "word-char-exceptions")
        .and_then(|v| v.get::<Option<String>>())
        .flatten();
    look
}

/// The settings that make the look, for the watcher: every (schema, path) that `load` may read.
pub fn watched(store: &dyn Store) -> Vec<(&'static str, Option<String>)> {
    let mut list: Vec<(&'static str, Option<String>)> = vec![
        (INTERFACE, None),
        (PTYXIS, None),
        (GT_SETTINGS, None),
        (GT_PROFILES, None),
    ];
    let ptyxis_uuid = string(store, PTYXIS, None, "default-profile-uuid").unwrap_or_default();
    list.push((
        PTYXIS_PROFILE,
        Some(if ptyxis_uuid.is_empty() {
            PTYXIS_NO_PROFILE_PATH.to_string()
        } else {
            format!("/org/gnome/Ptyxis/Profiles/{ptyxis_uuid}/")
        }),
    ));
    let gnome_uuid = string(store, GT_PROFILES, None, "default")
        .filter(|u| !u.is_empty())
        .or_else(|| strings(store, GT_PROFILES, None, "list").and_then(|l| l.into_iter().next()));
    if let Some(uuid) = gnome_uuid {
        list.push((
            GT_PROFILE,
            Some(format!("/org/gnome/terminal/legacy/profiles:/:{uuid}/")),
        ));
    }
    list
}

// ---- the real store -------------------------------------------------------------------------------------

/// GSettings plus Ptyxis' own resources. `Settings` objects are made only for schemas found installed.
pub struct SystemStore;

impl Store for SystemStore {
    fn value(&self, schema: &str, path: Option<&str>, key: &str) -> Option<glib::Variant> {
        let settings = open(schema, path)?;
        // `value` on an unknown key aborts the process, so ask the schema first.
        let known = gtk::gio::SettingsSchemaSource::default()?
            .lookup(schema, true)?
            .has_key(key);
        known.then(|| settings.value(key))
    }

    fn preferred_terminals(&self) -> Vec<String> {
        terminal_list()
    }

    fn ptyxis_palette(&self, name: &str) -> Option<String> {
        ptyxis_palette_text(name)
    }
}

/// The first `xdg-terminals.list` found, as the Default Terminal Execution specification looks for it: for
/// each desktop in XDG_CURRENT_DESKTOP `<desktop>-xdg-terminals.list`, then `xdg-terminals.list`, in the user's
/// config directories, then the system's, then the data directories' `xdg-terminal-exec` folders.
fn terminal_list() -> Vec<String> {
    let desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut dirs = vec![glib::user_config_dir()];
    dirs.extend(glib::system_config_dirs());
    dirs.push(glib::user_data_dir().join("xdg-terminal-exec"));
    dirs.extend(
        glib::system_data_dirs()
            .into_iter()
            .map(|d| d.join("xdg-terminal-exec")),
    );
    for dir in dirs {
        let names = desktops
            .iter()
            .map(|d| format!("{d}-xdg-terminals.list"))
            .chain(std::iter::once("xdg-terminals.list".to_string()));
        for name in names {
            if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
                return parse_terminal_list(&text);
            }
        }
    }
    vec![]
}

fn parse_terminal_list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            l.trim_start_matches(['+', '-', '^'])
                .split(':')
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect()
}

/// `None` when the schema is not installed.
pub fn open(schema: &str, path: Option<&str>) -> Option<gtk::gio::Settings> {
    let found = gtk::gio::SettingsSchemaSource::default()?.lookup(schema, true)?;
    Some(match (found.path(), path) {
        (None, Some(path)) => gtk::gio::Settings::with_path(schema, path),
        _ => gtk::gio::Settings::new(schema),
    })
}

/// Ptyxis keeps its named palettes in resources compiled into its own executable. `gresource` (from
/// libglib2.0-bin, present on every GNOME desktop) reads them from the ELF file. User palettes sit in
/// `~/.local/share/org.gnome.Ptyxis/palettes`, which Ptyxis reads first (found here by file name only).
fn ptyxis_palette_text(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let user = glib::user_data_dir()
        .join("org.gnome.Ptyxis")
        .join("palettes");
    if let Ok(text) = std::fs::read_to_string(user.join(format!("{name}.palette"))) {
        return Some(text);
    }
    let binary = [
        "/usr/bin/ptyxis",
        "/usr/local/bin/ptyxis",
        "/var/lib/flatpak/exports/bin/org.gnome.Ptyxis",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).is_file())?;
    let output = std::process::Command::new("gresource")
        .args([
            "extract",
            binary,
            &format!("/org/gnome/Ptyxis/palettes/{name}.palette"),
        ])
        .output()
        .ok()?;
    if output.status.success() && !output.stdout.is_empty() {
        return String::from_utf8(output.stdout).ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::prelude::ToVariant;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeStore {
        values: HashMap<(String, Option<String>, String), glib::Variant>,
        palettes: HashMap<String, String>,
        terminals: Vec<String>,
    }

    impl FakeStore {
        fn set(&mut self, schema: &str, path: Option<&str>, key: &str, value: impl ToVariant) {
            self.values.insert(
                (schema.into(), path.map(str::to_string), key.into()),
                value.to_variant(),
            );
        }
        fn desktop(&mut self, scheme: &str, font: &str) {
            self.set(INTERFACE, None, "color-scheme", scheme);
            self.set(INTERFACE, None, "monospace-font-name", font);
        }
        /// Ptyxis installed, with its default profile `uuid`.
        fn ptyxis(&mut self, uuid: &str) {
            self.set(PTYXIS, None, "profile-uuids", vec![uuid]);
            self.set(PTYXIS, None, "default-profile-uuid", uuid);
        }
        fn ptyxis_profile(&mut self, uuid: &str, key: &str, value: impl ToVariant) {
            self.set(
                PTYXIS_PROFILE,
                Some(&format!("/org/gnome/Ptyxis/Profiles/{uuid}/")),
                key,
                value,
            );
        }
        fn gnome_terminal(&mut self, uuid: &str) {
            self.set(GT_PROFILES, None, "default", uuid);
            self.set(GT_PROFILES, None, "list", vec![uuid]);
        }
        fn gnome_profile(&mut self, uuid: &str, key: &str, value: impl ToVariant) {
            self.set(
                GT_PROFILE,
                Some(&format!("/org/gnome/terminal/legacy/profiles:/:{uuid}/")),
                key,
                value,
            );
        }
    }

    impl Store for FakeStore {
        fn value(&self, schema: &str, path: Option<&str>, key: &str) -> Option<glib::Variant> {
            self.values
                .get(&(
                    schema.to_string(),
                    path.map(str::to_string),
                    key.to_string(),
                ))
                .cloned()
        }
        fn preferred_terminals(&self) -> Vec<String> {
            self.terminals.clone()
        }
        fn ptyxis_palette(&self, name: &str) -> Option<String> {
            self.palettes.get(name).cloned()
        }
    }

    fn palette_file() -> String {
        let colors = |from: u8| {
            (0..16)
                .map(|i| format!("Color{i}=#{:02x}{:02x}{:02x}\n", from, i, i))
                .collect::<String>()
        };
        format!(
            "[Palette]\nName=Test\n\n[Light]\nForeground=#111111\nBackground=#fefefe\nCursor=#222222\n{}\n[Dark]\nForeground=#eeeeee\nBackground=#010101\nCursor=#dddddd\n{}",
            colors(0x10),
            colors(0x90)
        )
    }

    #[test]
    fn without_either_terminal_the_terminal_keeps_vtes_defaults_and_the_system_font() {
        let mut store = FakeStore::default();
        store.desktop("default", "Hack 11");
        let look = load(&store);
        assert_eq!(look.source, Source::Vte);
        assert_eq!(look.font.as_deref(), Some("Hack 11"));
        assert!(look.foreground.is_none() && look.background.is_none() && look.palette.is_empty());
        assert_eq!(look.scrollback_lines, None);
    }

    #[test]
    fn with_no_desktop_settings_at_all_nothing_is_set_and_nothing_fails() {
        let look = load(&FakeStore::default());
        assert_eq!(look.source, Source::Vte);
        assert!(look.font.is_none());
    }

    #[test]
    fn ptyxis_gives_the_dark_half_of_its_named_palette_and_its_own_choices() {
        let mut store = FakeStore::default();
        store.desktop("default", "Hack 11");
        store.ptyxis("u1");
        store.set(PTYXIS, None, "interface-style", "dark");
        store.set(PTYXIS, None, "cursor-shape", "ibeam");
        store.set(PTYXIS, None, "cursor-blink-mode", "off");
        store.ptyxis_profile("u1", "palette", "Test");
        store.ptyxis_profile("u1", "cell-height-scale", 1.2f64);
        store.ptyxis_profile("u1", "bold-is-bright", true);
        store.set(PTYXIS, None, "scrollbar-policy", "never");
        store.palettes.insert("Test".into(), palette_file());
        let look = load(&store);
        assert_eq!(look.source, Source::Ptyxis);
        assert_eq!(look.variant, Variant::Dark);
        assert_eq!(look.foreground.as_deref(), Some("#eeeeee"));
        assert_eq!(look.background.as_deref(), Some("#010101"));
        assert_eq!(look.cursor_background.as_deref(), Some("#dddddd"));
        assert_eq!(look.palette.len(), 16);
        assert_eq!(look.palette[3], "#900303");
        assert_eq!(look.cursor_shape, Shape::IBeam);
        assert_eq!(look.cursor_blink, Blink::Off);
        assert_eq!(look.cell_height_scale, 1.2);
        assert!(look.bold_is_bright);
        assert_eq!(look.scrollbar, Scrollbar::Never);
        assert_eq!(look.font.as_deref(), Some("Hack 11"));
    }

    #[test]
    fn ptyxis_with_the_system_style_follows_the_desktop_between_light_and_dark() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.set(PTYXIS, None, "interface-style", "system");
        store.ptyxis_profile("u1", "palette", "Test");
        store.palettes.insert("Test".into(), palette_file());
        store.desktop("prefer-dark", "Hack 11");
        assert_eq!(load(&store).background.as_deref(), Some("#010101"));
        store.desktop("default", "Hack 11");
        let light = load(&store);
        assert_eq!(light.variant, Variant::Light);
        assert_eq!(light.background.as_deref(), Some("#fefefe"));
        assert_eq!(light.palette[1], "#100101");
    }

    #[test]
    fn ptyxis_uses_its_own_font_only_when_it_is_told_not_to_use_the_system_one() {
        let mut store = FakeStore::default();
        store.desktop("default", "Hack 11");
        store.ptyxis("u1");
        store.set(PTYXIS, None, "font-name", "Fira Code 13");
        assert_eq!(load(&store).font.as_deref(), Some("Hack 11"));
        store.set(PTYXIS, None, "use-system-font", false);
        assert_eq!(load(&store).font.as_deref(), Some("Fira Code 13"));
    }

    #[test]
    fn ptyxis_scrollback_is_unlimited_when_the_limit_is_off() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.ptyxis_profile("u1", "scrollback-lines", 500i32);
        assert_eq!(load(&store).scrollback_lines, Some(500));
        store.ptyxis_profile("u1", "limit-scrollback", false);
        assert_eq!(load(&store).scrollback_lines, Some(-1));
    }

    #[test]
    fn a_ptyxis_palette_that_cannot_be_read_leaves_vtes_colours() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.ptyxis_profile("u1", "palette", "Missing");
        let look = load(&store);
        assert_eq!(look.source, Source::Ptyxis);
        assert!(look.foreground.is_none() && look.background.is_none() && look.palette.is_empty());
    }

    #[test]
    fn a_ptyxis_that_was_never_started_still_gives_its_schema_defaults() {
        let mut store = FakeStore::default();
        store.set(PTYXIS, None, "profile-uuids", Vec::<String>::new());
        store.set(PTYXIS, None, "default-profile-uuid", "");
        store.set(
            PTYXIS_PROFILE,
            Some(PTYXIS_NO_PROFILE_PATH),
            "palette",
            "Test",
        );
        store.palettes.insert("Test".into(), palette_file());
        assert_eq!(load(&store).palette.len(), 16);
    }

    #[test]
    fn the_terminal_the_desktop_names_wins_when_both_are_installed() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.gnome_terminal("g1");
        assert_eq!(load(&store).source, Source::Ptyxis);
        store.terminals = vec![
            "kitty.desktop".into(),
            "org.gnome.Terminal.desktop".into(),
            "org.gnome.Ptyxis.desktop".into(),
        ];
        assert_eq!(load(&store).source, Source::GnomeTerminal);
        store.terminals = vec!["org.gnome.Ptyxis.desktop".into()];
        assert_eq!(load(&store).source, Source::Ptyxis);
        // A preferred terminal that is not installed is passed over.
        let mut only_gnome = FakeStore::default();
        only_gnome.gnome_terminal("g1");
        only_gnome.terminals = vec!["org.gnome.Ptyxis.desktop".into()];
        assert_eq!(load(&only_gnome).source, Source::GnomeTerminal);
    }

    #[test]
    fn gnome_terminal_gives_the_default_profiles_colours_font_and_cursor() {
        let mut store = FakeStore::default();
        store.desktop("default", "Hack 11");
        store.gnome_terminal("g1");
        store.gnome_profile("g1", "use-theme-colors", false);
        store.gnome_profile("g1", "foreground-color", "#aaaaaa");
        store.gnome_profile("g1", "background-color", "#101010");
        store.gnome_profile(
            "g1",
            "palette",
            (0..16).map(|i| format!("#0000{i:02x}")).collect::<Vec<_>>(),
        );
        store.gnome_profile("g1", "use-system-font", false);
        store.gnome_profile("g1", "font", "Fira Mono 12");
        store.gnome_profile("g1", "cursor-shape", "underline");
        store.gnome_profile("g1", "cursor-blink-mode", "on");
        store.gnome_profile("g1", "cell-height-scale", 1.1f64);
        store.gnome_profile("g1", "scrollback-unlimited", true);
        let look = load(&store);
        assert_eq!(look.source, Source::GnomeTerminal);
        assert_eq!(look.foreground.as_deref(), Some("#aaaaaa"));
        assert_eq!(look.background.as_deref(), Some("#101010"));
        assert_eq!(look.palette[15], "#00000f");
        assert_eq!(look.font.as_deref(), Some("Fira Mono 12"));
        assert_eq!(look.cursor_shape, Shape::Underline);
        assert_eq!(look.cursor_blink, Blink::On);
        assert_eq!(look.cell_height_scale, 1.1);
        assert_eq!(look.scrollback_lines, Some(-1));
    }

    #[test]
    fn gnome_terminals_theme_colours_follow_its_light_or_dark_variant() {
        let mut store = FakeStore::default();
        store.desktop("default", "Hack 11");
        store.gnome_terminal("g1");
        store.set(GT_SETTINGS, None, "theme-variant", "system");
        let light = load(&store);
        assert_eq!(light.variant, Variant::Light);
        assert_eq!(light.background.as_deref(), Some("#ffffff"));
        store.desktop("prefer-dark", "Hack 11");
        let dark = load(&store);
        assert_eq!(dark.background.as_deref(), Some("#1e1e1e"));
        store.set(GT_SETTINGS, None, "theme-variant", "light");
        assert_eq!(load(&store).variant, Variant::Light);
    }

    #[test]
    fn gnome_terminal_cursor_highlight_and_bold_colours_apply_only_when_the_profile_sets_them() {
        let mut store = FakeStore::default();
        store.gnome_terminal("g1");
        store.gnome_profile("g1", "cursor-background-color", "#ff0000");
        store.gnome_profile("g1", "highlight-background-color", "#00ff00");
        store.gnome_profile("g1", "bold-color", "#0000ff");
        let off = load(&store);
        assert!(
            off.cursor_background.is_none()
                && off.highlight_background.is_none()
                && off.bold.is_none()
        );
        store.gnome_profile("g1", "cursor-colors-set", true);
        store.gnome_profile("g1", "highlight-colors-set", true);
        store.gnome_profile("g1", "bold-color-same-as-fg", false);
        let on = load(&store);
        assert_eq!(on.cursor_background.as_deref(), Some("#ff0000"));
        assert_eq!(on.highlight_background.as_deref(), Some("#00ff00"));
        assert_eq!(on.bold.as_deref(), Some("#0000ff"));
    }

    #[test]
    fn the_terminal_list_skips_comments_and_the_marks_and_actions_of_the_specification() {
        let text = "# the desktop's choice\n\n+org.gnome.Ptyxis.desktop\n^kitty.desktop:new-window\n-xterm.desktop\n";
        assert_eq!(
            parse_terminal_list(text),
            ["org.gnome.Ptyxis.desktop", "kitty.desktop", "xterm.desktop"]
        );
    }

    #[test]
    fn ptyxis_falls_back_to_its_gnome_palette_for_a_name_it_does_not_know() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.ptyxis_profile("u1", "palette", "Gone");
        store.palettes.insert("gnome".into(), palette_file());
        assert_eq!(load(&store).palette.len(), 16);
    }

    #[test]
    fn ptyxis_cursor_text_is_the_palettes_or_else_the_background() {
        let mut store = FakeStore::default();
        store.ptyxis("u1");
        store.set(PTYXIS, None, "interface-style", "dark");
        store.ptyxis_profile("u1", "palette", "Test");
        store.palettes.insert("Test".into(), palette_file());
        assert_eq!(load(&store).cursor_foreground.as_deref(), Some("#010101"));
        store.palettes.insert(
            "Test".into(),
            palette_file().replace(
                "Cursor=#dddddd",
                "CursorBackground=#dddddd\nCursorForeground=#abcdef",
            ),
        );
        let look = load(&store);
        assert_eq!(look.cursor_background.as_deref(), Some("#dddddd"));
        assert_eq!(look.cursor_foreground.as_deref(), Some("#abcdef"));
    }

    #[test]
    fn a_palette_of_the_wrong_length_is_ignored() {
        let mut store = FakeStore::default();
        store.gnome_terminal("g1");
        store.gnome_profile("g1", "palette", vec!["#000000", "#ffffff"]);
        assert!(load(&store).palette.is_empty());
    }

    #[test]
    fn a_schema_that_is_not_installed_is_answered_with_nothing_and_never_aborts() {
        let store = SystemStore;
        assert!(store
            .value("org.example.NoSuchSchema", None, "key")
            .is_none());
        assert!(store
            .value("org.example.NoSuchSchema", Some("/org/example/x/"), "key")
            .is_none());
        assert!(open("org.example.NoSuchSchema", None).is_none());
        // And a whole load on a machine like this one works, whatever is installed.
        let _ = load(&store);
    }
}
