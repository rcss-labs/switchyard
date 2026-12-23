//! Brand colors on top of libadwaita (design 21). Text on Signal Orange is always Carbon Black.

use app_core::connectors;
use std::cell::RefCell;
use std::rc::Rc;

pub const GRAPHITE: &str = "#242424";
pub const SIGNAL_ORANGE: &str = "#F57400";
pub const OFF_WHITE: &str = "#FAF9F6";
pub const CARBON_BLACK: &str = "#111111";
/// Orange text on a light background needs the darker shade for 4.5:1 contrast.
pub const ORANGE_TEXT_ON_LIGHT: &str = "#A84F00";
const INFO_BLUE: &str = "#3584e4";

/// The colours of the orange bar and its dropdown: one surface, what is read on it, and the boxes on it.
pub struct Ask {
    pub fill: &'static str,
    pub text: &'static str,
    pub quiet: &'static str,
    pub accent: &'static str,
    pub boxed: &'static str,
}

pub fn ask_colours(dark: bool) -> Ask {
    if dark {
        Ask {
            fill: "#3B2A17",
            text: OFF_WHITE,
            quiet: "#D6C6B4",
            accent: SIGNAL_ORANGE,
            boxed: "#2A1D0F",
        }
    } else {
        Ask {
            fill: "#FFE8CF",
            text: CARBON_BLACK,
            quiet: "#5E4A37",
            accent: "#9A4800",
            boxed: "#FFF8F0",
        }
    }
}

fn stylesheet(dark: bool) -> String {
    let accent_text = if dark {
        SIGNAL_ORANGE
    } else {
        ORANGE_TEXT_ON_LIGHT
    };
    let panel_shadow = if dark { "0.5" } else { "0.14" };
    // The orange of Claude Code and the blue of Codex (and of the chosen agent), deeper on light backgrounds.
    let (tool_orange, tool_blue) = if dark {
        (SIGNAL_ORANGE, "#62a0ea")
    } else {
        ("#D96100", "#1c71d8")
    };
    let ink = |i: connectors::Ink| format!("#{:06x}", if dark { i.dark } else { i.light });
    let (ok, problem, quiet_ink) = (
        ink(connectors::OK),
        ink(connectors::PROBLEM),
        ink(connectors::QUIET),
    );
    let ask = ask_colours(dark);
    let Ask {
        fill,
        text,
        quiet,
        accent,
        boxed,
    } = ask;
    format!(
        r#"
@define-color accent_bg_color {SIGNAL_ORANGE};
@define-color accent_fg_color {CARBON_BLACK};
@define-color accent_color {accent_text};

.sy-chip {{
  padding: 1px 8px;
  border-radius: 999px;
  font-size: 0.85em;
  font-weight: 600;
  background: alpha(currentColor, 0.10);
}}
.sy-chip.state-waiting {{ background: {SIGNAL_ORANGE}; color: {CARBON_BLACK}; }}
.sy-chip.state-running, .sy-chip.state-preparing {{ background: alpha({INFO_BLUE}, 0.25); }}
.sy-chip.state-review {{ background: alpha(@success_bg_color, 0.30); }}
.sy-chip.state-done {{ opacity: 0.7; }}
.sy-chip.state-failed {{ background: @error_bg_color; color: @error_fg_color; }}
.sy-chip.agent {{ background: {GRAPHITE}; color: {OFF_WHITE}; }}

.sy-count {{
  background: {SIGNAL_ORANGE};
  color: {CARBON_BLACK};
  border-radius: 999px;
  padding: 0 7px;
  font-weight: 700;
  font-size: 0.85em;
}}
.sy-dot {{ min-width: 9px; min-height: 9px; border-radius: 999px; background: alpha(currentColor, 0.35); }}
.sy-dot.state-waiting {{ background: {SIGNAL_ORANGE}; }}
.sy-dot.state-running, .sy-dot.state-preparing {{ background: {INFO_BLUE}; }}
.sy-dot.state-review {{ background: @success_color; }}
.sy-dot.state-failed {{ background: @error_color; }}

.sy-group-header {{ font-weight: 700; font-size: 0.85em; opacity: 0.8; padding: 10px 12px 2px 12px; }}
.sy-group-header.waiting {{ color: {accent_text}; opacity: 1; }}

.sy-banner {{ padding: 4px 12px; min-height: 40px; }}
.sy-banner.warning {{ background: alpha({SIGNAL_ORANGE}, 0.20); border-bottom: 2px solid {SIGNAL_ORANGE}; }}
.sy-banner.info {{ background: alpha({INFO_BLUE}, 0.18); }}
.sy-banner.error {{ background: alpha(@error_bg_color, 0.30); }}

.sy-key {{ font-family: monospace; opacity: 0.7; }}
.sy-title {{ font-weight: 700; }}
.sy-terminal-frame {{ background: {CARBON_BLACK}; }}
.sy-mono {{ font-family: monospace; }}
.sy-conn-ok {{ color: {ok}; }}
.sy-conn-problem {{ color: {problem}; }}
.sy-conn-quiet {{ color: {quiet_ink}; }}
entry.sy-field, .sy-field-box {{ border: 1px solid alpha(currentColor, 0.3); border-radius: 6px; }}
entry.sy-field {{ min-height: 34px; }}
entry.sy-field.sy-bad {{ border-color: {problem}; }}
.sy-field-box textview, .sy-field-box textview text {{ background: transparent; }}
.sy-field-box textview {{ padding: 6px 8px; }}
button.sy-link {{ padding-left: 0; padding-right: 0; }}
.sy-problem {{ padding: 6px 12px; border-bottom: 1px solid alpha(currentColor, 0.12); }}
.sy-ask {{ background-color: {fill}; color: {text}; border-left: 3px solid {SIGNAL_ORANGE}; }}
.sy-ask-bar {{ padding: 6px 12px; min-height: 24px; border-radius: 0; font-weight: normal; }}
button.sy-ask-bar:hover {{ background-image: image(alpha({SIGNAL_ORANGE}, 0.10)); }}
.sy-ask-drop {{ border-bottom: 2px solid {SIGNAL_ORANGE}; box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3); outline: none; }}
.sy-ask-content {{ padding: 8px 14px 10px 14px; }}
.sy-ask-footer {{ padding: 8px 14px 12px 14px; }}
.sy-ask-accent {{ color: {accent}; font-weight: 600; }}
.sy-ask-quiet {{ color: {quiet}; font-size: 0.9em; font-weight: normal; }}
label.sy-ask-box {{ background-color: {boxed}; border: 1px solid alpha({text}, 0.15); border-radius: 6px; padding: 8px 10px; }}
button.sy-ask-button {{ background-color: {boxed}; color: {text}; border: 1px solid alpha({accent}, 0.55); border-radius: 6px; }}
button.sy-ask-button.picked {{ border: 2px solid {SIGNAL_ORANGE}; }}
button.sy-ask-button:hover {{ background-image: image(alpha({SIGNAL_ORANGE}, 0.08)); }}
button.sy-ask-primary {{ background-color: {SIGNAL_ORANGE}; color: {CARBON_BLACK}; border-radius: 6px; font-weight: 700; }}
.sy-ask-field {{ background-color: {boxed}; border: 1px solid alpha({text}, 0.25); border-radius: 6px; }}
.sy-ask-field:focus-within {{ border: 2px solid {SIGNAL_ORANGE}; }}
.sy-ask-field textview, .sy-ask-field textview > text {{ background-color: transparent; color: {text}; }}
.sy-side-strip {{ padding: 8px 4px; border-left: 1px solid alpha(currentColor, 0.15); }}
.sy-side-strip button {{ min-width: 30px; min-height: 30px; padding: 2px; }}
.sy-side-strip button:checked {{ background: alpha({SIGNAL_ORANGE}, 0.16); color: {accent_text}; }}
.sy-side-panel {{
  background-color: @window_bg_color;
  color: @window_fg_color;
  border-left: 1px solid alpha(currentColor, 0.15);
  box-shadow: -3px 0 12px rgba(0, 0, 0, {panel_shadow});
  outline: none;
}}
.sy-side-panel-head {{ padding: 2px 6px 2px 16px; min-height: 36px; }}
button.sy-worker {{
  padding: 0 9px;
  min-width: 0;
  min-height: 0;
  font-weight: normal;
  border-radius: 8px;
  border: 1px solid alpha(currentColor, 0.2);
  background-color: @card_bg_color;
}}
button.sy-worker:hover {{ background-image: image(alpha(currentColor, 0.05)); }}
button.sy-worker.done {{ background-color: transparent; border-color: alpha(currentColor, 0.12); }}
button.sy-worker.done label {{ opacity: 0.65; }}
button.sy-worker.selected {{ border: 2px solid {accent_text}; padding: 0 8px; }}
.sy-worker-title {{ font-size: 13px; font-weight: 700; }}
.done .sy-worker-title {{ font-weight: 400; }}
.sy-worker-line {{ font-size: 11px; font-feature-settings: "tnum"; opacity: 0.7; }}
.sy-worker-line.live {{ opacity: 1; }}
.sy-worker-fold {{
  border: 1px dashed alpha(currentColor, 0.4);
  border-radius: 8px;
  font-size: 12px;
  font-weight: 600;
  color: alpha(currentColor, 0.65);
}}
.sy-workers-zoom {{ margin: 10px; border-radius: 9px; background-color: @window_bg_color; }}
.sy-workers-details-head {{ padding: 8px 8px 8px 14px; }}
.sy-workers-details-body {{ padding: 14px; }}
.subtitle, .sy-secondary {{ font-size: 0.88em; }}
.sy-group-header.failed {{ color: @error_color; opacity: 1; }}
.sy-hint {{ font-size: 0.9em; opacity: 0.75; }}

.sy-panel {{ padding: 12px; }}
.sy-swatch {{ min-width: 9px; min-height: 9px; border-radius: 3px; }}
.sy-swatch.sy-claude {{ background: {tool_orange}; }}
.sy-swatch.sy-codex {{ background: {tool_blue}; }}
.sy-swatch.sy-grey {{ background: alpha(currentColor, 0.55); }}
.sy-swatch.sy-neutral {{ background: alpha(currentColor, 0.45); }}
.sy-swatch.sy-m-opus {{ background: #D96500; }}
.sy-swatch.sy-m-codex {{ background: #2F7FE0; }}
.sy-swatch.sy-m-sonnet {{ background: #1F9D8B; }}
.sy-swatch.sy-m-haiku {{ background: #A869D6; }}
.sy-swatch.sy-m-rose {{ background: #C2477F; }}
.sy-swatch.sy-m-olive {{ background: #6B7A1F; }}
progressbar.sy-m-rose > trough > progress {{ background: #C2477F; }}
progressbar.sy-m-olive > trough > progress {{ background: #6B7A1F; }}
progressbar.sy-m-opus > trough > progress {{ background: #D96500; }}
progressbar.sy-m-codex > trough > progress {{ background: #2F7FE0; }}
progressbar.sy-m-sonnet > trough > progress {{ background: #1F9D8B; }}
progressbar.sy-m-haiku > trough > progress {{ background: #A869D6; }}
progressbar.sy-share > trough {{ min-height: 4px; }}
progressbar.sy-share > trough > progress {{ min-height: 4px; }}
progressbar.sy-claude > trough > progress {{ background: {tool_orange}; }}
progressbar.sy-codex > trough > progress {{ background: {tool_blue}; }}
progressbar.sy-neutral > trough > progress {{ background: alpha(currentColor, 0.45); }}
columnview.sy-table {{ background: transparent; }}
columnview.sy-table > listview > row {{ min-height: 30px; }}

"#
    )
}

/// Installs the stylesheet and swaps it when the system switches between light and dark.
pub fn install() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    let manager = adw::StyleManager::default();
    provider.load_from_string(&stylesheet(manager.is_dark()));
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let provider = Rc::new(RefCell::new(provider));
    manager.connect_dark_notify(move |m| {
        provider.borrow().load_from_string(&stylesheet(m.is_dark()));
    });
}

/// Applies the owner's colour scheme choice at once. "System" follows the desktop.
pub fn apply_choice(theme: app_core::viewstate::Theme) {
    use app_core::viewstate::Theme;
    adw::StyleManager::default().set_color_scheme(match theme {
        Theme::System => adw::ColorScheme::Default,
        Theme::Light => adw::ColorScheme::ForceLight,
        Theme::Dark => adw::ColorScheme::ForceDark,
    });
}

pub fn state_css(state: switchyard_proto::SessionState) -> &'static str {
    use switchyard_proto::SessionState::*;
    match state {
        Preparing => "state-preparing",
        WaitingOnMe => "state-waiting",
        Review => "state-review",
        Done => "state-done",
        Failed => "state-failed",
        _ => "state-running",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG's relative luminance and contrast.
    fn luminance(colour: &str) -> f64 {
        let part = |at: usize| {
            let v = f64::from(u8::from_str_radix(&colour[at..at + 2], 16).unwrap()) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn what_the_orange_dropdown_says_can_be_read() {
        for dark in [false, true] {
            let c = ask_colours(dark);
            for surface in [c.fill, c.boxed] {
                for text in [c.text, c.quiet, c.accent] {
                    let ratio = contrast(text, surface);
                    assert!(ratio >= 4.5, "{text} on {surface}: {ratio:.2}");
                }
            }
        }
        assert!(contrast(CARBON_BLACK, SIGNAL_ORANGE) >= 4.5);
    }
}
