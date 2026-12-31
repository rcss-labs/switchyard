//! Brand colors on top of libadwaita (design 21). Text on Signal Orange and on teal is Carbon Black.

use app_core::connectors;
use std::cell::RefCell;
use std::rc::Rc;

pub const GRAPHITE: &str = "#242424";
pub const SIGNAL_ORANGE: &str = "#F57400";
pub const OFF_WHITE: &str = "#FAF9F6";
pub const CARBON_BLACK: &str = "#111111";
/// Orange text on a light background needs the darker shade for 4.5:1 contrast.
pub const ORANGE_TEXT_ON_LIGHT: &str = "#A84F00";
/// A finished turn waits too, but asks nothing: teal where a question is orange.
pub const TEAL: &str = "#14B8A6";
pub const TEAL_TEXT_ON_LIGHT: &str = "#0F766E";
pub const TEAL_TEXT_ON_DARK: &str = "#2DD4BF";
const INFO_BLUE: &str = "#3584e4";

/// The colours of a waiting agent's bar and its dropdown: one surface, what is read on it, and the boxes on it.
pub struct Ask {
    pub fill: &'static str,
    pub text: &'static str,
    pub quiet: &'static str,
    pub accent: &'static str,
    pub boxed: &'static str,
    /// The edge, the chosen answer, the main button and the focus ring.
    pub edge: &'static str,
}

/// Orange for a question, teal for a finished turn.
pub fn ask_colours(dark: bool, finished: bool) -> Ask {
    if finished && dark {
        Ask {
            fill: "#15302C",
            text: OFF_WHITE,
            quiet: "#B4D3CD",
            accent: TEAL_TEXT_ON_DARK,
            boxed: "#0E221F",
            edge: TEAL,
        }
    } else if finished {
        Ask {
            fill: "#E3F6F3",
            text: CARBON_BLACK,
            quiet: "#37544F",
            accent: TEAL_TEXT_ON_LIGHT,
            boxed: "#F6FCFB",
            edge: TEAL,
        }
    } else if dark {
        Ask {
            fill: "#3B2A17",
            text: OFF_WHITE,
            quiet: "#D6C6B4",
            accent: SIGNAL_ORANGE,
            boxed: "#2A1D0F",
            edge: SIGNAL_ORANGE,
        }
    } else {
        Ask {
            fill: "#FFE8CF",
            text: CARBON_BLACK,
            quiet: "#5E4A37",
            accent: "#9A4800",
            boxed: "#FFF8F0",
            edge: SIGNAL_ORANGE,
        }
    }
}

/// The colours of the bar and its dropdown, for a question or, under `.finished`, a finished turn.
fn ask_css(dark: bool, finished: bool) -> String {
    let Ask {
        fill,
        text,
        quiet,
        accent,
        boxed,
        edge,
    } = ask_colours(dark, finished);
    // On the bar or the dropdown itself, and on what is in them.
    let (own, under) = if finished {
        (".finished", ".sy-ask.finished ")
    } else {
        ("", "")
    };
    let mut css = format!(
        r#"
.sy-ask{own} {{ background-color: {fill}; color: {text}; border-left: 3px solid {edge}; }}
button.sy-ask-bar{own}:hover {{ background-image: image(alpha({edge}, 0.10)); }}
.sy-ask-drop{own} {{ border-bottom: 2px solid {edge}; }}
{under}.sy-ask-accent {{ color: {accent}; font-weight: 600; }}
{under}.sy-ask-quiet {{ color: {quiet}; font-size: 0.9em; font-weight: normal; }}
{under}label.sy-ask-box {{ background-color: {boxed}; border: 1px solid alpha({text}, 0.15); border-radius: 6px; padding: 8px 10px; }}
{under}button.sy-ask-button {{ background-color: {boxed}; color: {text}; border: 1px solid alpha({accent}, 0.55); border-radius: 6px; }}
{under}button.sy-ask-button.picked {{ border: 2px solid {edge}; }}
{under}button.sy-ask-button:hover {{ background-image: image(alpha({edge}, 0.08)); }}
{under}button.sy-ask-primary {{ background-color: {edge}; color: {CARBON_BLACK}; border-radius: 6px; font-weight: 700; }}
{under}.sy-ask-field {{ background-color: {boxed}; border: 1px solid alpha({text}, 0.25); border-radius: 6px; }}
{under}.sy-ask-field:focus-within {{ border: 2px solid {edge}; }}
{under}.sy-ask-field textview, {under}.sy-ask-field textview > text {{ background-color: transparent; color: {text}; }}
"#
    );
    // The theme's focus ring has the accent colour, which is orange.
    if finished {
        css.push_str(&format!(
            "button.sy-ask-bar.finished:focus-visible, {under}button:focus-visible {{ outline-color: {accent}; }}\n"
        ));
    }
    css
}

fn stylesheet(dark: bool) -> String {
    let accent_text = if dark {
        SIGNAL_ORANGE
    } else {
        ORANGE_TEXT_ON_LIGHT
    };
    let panel_shadow = if dark { "0.5" } else { "0.14" };
    // The orange of Claude Code and the blue of Codex (and of the chosen agent), deeper on light backgrounds.
    // OpenCode's is a green, for the same reason.
    let (tool_orange, tool_blue, tool_green) = if dark {
        (SIGNAL_ORANGE, "#62a0ea", "#57e389")
    } else {
        ("#D96100", "#1c71d8", "#26a269")
    };
    let ink = |i: connectors::Ink| format!("#{:06x}", if dark { i.dark } else { i.light });
    let (ok, problem, quiet_ink) = (
        ink(connectors::OK),
        ink(connectors::PROBLEM),
        ink(connectors::QUIET),
    );
    let (orange_ask, teal_ask) = (ask_css(dark, false), ask_css(dark, true));
    let teal_text = if dark {
        TEAL_TEXT_ON_DARK
    } else {
        TEAL_TEXT_ON_LIGHT
    };
    let inbox = inbox_css(dark);
    let projects: String = app_core::grouping::COLORS
        .iter()
        .map(|(_, name, light, on_dark)| {
            let shade = if dark { on_dark } else { light };
            format!(
                ".sy-project-bar.sy-project-{name}, .sy-swatch.sy-project-{name} {{ background-color: #{shade:06x}; }}\n\
                 .sy-q-line.sy-edge-{name}, .sy-ask.sy-q-card.sy-edge-{name} {{ border-left-color: #{shade:06x}; }}\n"
            )
        })
        .collect();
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
.sy-chip.state-finished {{ background: {TEAL}; color: {CARBON_BLACK}; }}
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
.sy-dot.state-finished {{ background: {TEAL}; }}
.sy-dot.state-running, .sy-dot.state-preparing {{ background: {INFO_BLUE}; }}
.sy-dot.state-review {{ background: @success_color; }}
.sy-dot.state-failed {{ background: @error_color; }}
.sy-plan-dot {{ min-width: 10px; min-height: 10px; border-radius: 999px; border: 2px solid alpha(currentColor, 0.45); }}
.sy-plan-dot.state-done {{ border-color: @success_color; background: @success_color; }}
.sy-plan-dot.state-running {{ border-color: @success_color; background: @success_color; }}
.sy-plan-wait-card {{ border: 1px solid alpha({SIGNAL_ORANGE}, 0.7); }}
.sy-plan-wait-card:focus-visible {{ outline: 2px solid @accent_color; outline-offset: 1px; }}
.sy-plan-section {{ text-transform: uppercase; }}
.sy-plan-line .sy-plan-more {{ opacity: 0; }}
.sy-plan-line:hover .sy-plan-more, .sy-plan-line:focus-within .sy-plan-more {{ opacity: 1; }}
.sy-plan-dot.state-waiting {{ border-color: @warning_color; }}
.sy-plan-dot.state-failed {{ border-color: @error_color; background: @error_color; }}
.sy-plan-dot.state-stale {{ border-style: dashed; }}
.sy-plan-dot.state-skipped {{ border-color: alpha(currentColor, 0.2); }}
button.sy-plan-step {{ font-weight: normal; padding: 3px 8px; }}
.sy-plan-source {{ font-style: italic; }}
.sy-plan-dot.state-unknown {{ border-style: dotted; }}
button.sy-plan-earlier {{ font-weight: normal; padding: 1px 8px; min-height: 0; opacity: 0.7; }}
.sy-plan-marked {{ background: alpha({SIGNAL_ORANGE}, 0.18); border-radius: 8px; }}
.sy-plan-count-done {{ color: @success_color; }}
.sy-plan-count-running, .sy-plan-yours {{ color: {accent_text}; }}
.sy-plan-count-failed {{ color: @error_color; }}

.sy-timeline-next {{ border-top: 1px solid alpha(currentColor, 0.07); }}
.sy-timeline-focused {{ outline: 2px solid alpha(@accent_color, 0.7); outline-offset: -2px; border-radius: 6px; }}

.sy-reader {{ font-family: monospace; font-size: 0.92em; }}
.sy-reader-row {{ padding: 0 8px; }}
.sy-reader-row.sy-reader-error {{ background: alpha(@error_bg_color, 0.20); }}
.sy-reader-row.sy-reader-warning {{ background: alpha(@warning_bg_color, 0.20); }}
.sy-reader-row.sy-reader-chosen {{ background: alpha(@accent_bg_color, 0.35); }}
.sy-reader:focus-visible {{ outline: 2px solid alpha(@accent_color, 0.6); outline-offset: -2px; }}

.sy-group-header {{ font-weight: 700; font-size: 0.85em; opacity: 0.8; padding: 10px 12px 2px 12px; }}
.sy-project-bar {{ min-width: 3px; border-radius: 2px; }}
button.sy-flush {{ padding: 0 2px; min-height: 0; margin-left: -2px; }}
button.sy-flush label {{ font-weight: normal; }}
.sy-swatch {{ min-width: 9px; min-height: 9px; border-radius: 3px; }}
.sy-swatch-large {{ min-width: 16px; min-height: 16px; border-radius: 999px; }}
.sy-swatch.sy-project-none {{ border: 2px solid alpha(currentColor, 0.45); min-width: 12px; min-height: 12px; }}
button.sy-swatch-button {{ padding: 4px; min-width: 24px; min-height: 24px; border: 2px solid transparent; border-radius: 999px; }}
button.sy-swatch-button.chosen {{ border-color: @accent_color; }}
{projects}
.sy-group-header.waiting {{ color: {accent_text}; opacity: 1; }}
.sy-group-header.finished {{ color: {teal_text}; opacity: 1; }}

.sy-banner {{ padding: 4px 12px; min-height: 40px; }}
.sy-banner.warning {{ background: alpha({SIGNAL_ORANGE}, 0.20); border-bottom: 2px solid {SIGNAL_ORANGE}; }}
.sy-banner.info {{ background: alpha({INFO_BLUE}, 0.18); }}
.sy-banner.error {{ background: alpha(@error_bg_color, 0.30); }}
.sy-banner.sy-circles {{ padding: 8px 12px; background: alpha(@warning_bg_color, 0.20); border-bottom: 2px solid @warning_bg_color; }}
.sy-collision {{ margin-top: 6px; margin-bottom: 2px; }}
progressbar.sy-limit-high > trough > progress {{ background: @error_bg_color; }}

.sy-key {{ font-family: monospace; opacity: 0.7; }}
{inbox}
.sy-title {{ font-weight: 700; }}
.sy-terminal-frame {{ background: {CARBON_BLACK}; }}
.sy-mono {{ font-family: monospace; }}
.sy-conn-ok {{ color: {ok}; }}
.sy-conn-problem {{ color: {problem}; }}
.sy-board-drop {{ background: alpha(@accent_bg_color, 0.15); border-radius: 12px; }}
.sy-conn-quiet {{ color: {quiet_ink}; }}
.sy-servers-column > :not(:first-child) {{ margin-top: 10px; }}
/* Its own class: "warning" would colour the words too, too faintly to read. */
.sy-banner.sy-servers-note {{ background: alpha({SIGNAL_ORANGE}, 0.20); border-bottom: 2px solid {SIGNAL_ORANGE}; }}
/* Narrow enough for a window of 360. */
#sy-servers button, .sy-servers-form .linked button {{ padding-left: 8px; padding-right: 8px; }}
#sy-aws-card .dim-label {{ color: {quiet_ink}; opacity: 1; }}
.dim-label.sy-kind-note, .sy-kind-line .subtitle {{ color: {quiet_ink}; opacity: 1; }}
#sy-telemetry .dim-label, #sy-telemetry row .subtitle, #sy-telemetry-preview .dim-label {{ color: {quiet_ink}; opacity: 1; }}
#sy-aws-card row .subtitle {{ color: {quiet_ink}; opacity: 1; }}
#sy-calendar-card .dim-label, #sy-calendar-card row .subtitle {{ color: {quiet_ink}; opacity: 1; }}
#sy-aws-card row.error .subtitle, #sy-aws-card row.sy-conn-problem .subtitle {{ color: {problem}; }}
entry.sy-field, .sy-field-box {{ border: 1px solid alpha(currentColor, 0.3); border-radius: 6px; }}
entry.sy-field {{ min-height: 34px; }}
entry.sy-field.sy-bad {{ border-color: {problem}; }}
.sy-field-box textview, .sy-field-box textview text {{ background: transparent; }}
.sy-field-box textview {{ padding: 6px 8px; }}
button.sy-link {{ padding-left: 0; padding-right: 0; }}
.sy-problem {{ padding: 6px 12px; border-bottom: 1px solid alpha(currentColor, 0.12); }}
.sy-ask-bar {{ padding: 6px 12px; min-height: 24px; border-radius: 0; font-weight: normal; }}
.sy-ask-drop {{ box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3); outline: none; }}
.sy-ask-content {{ padding: 8px 14px 10px 14px; }}
.sy-ask.sy-q-card {{ border-radius: 9px; border-left-width: 3px; }}
.sy-q-head {{ padding: 10px 14px 0 14px; }}
.sy-jump-shade {{ background-color: rgba(0, 0, 0, 0.32); }}
.sy-jump {{ background-color: @dialog_bg_color; color: @dialog_fg_color; border-radius: 12px; padding: 8px; box-shadow: 0 8px 32px rgba(0, 0, 0, 0.4); }}
.sy-jump list {{ background: transparent; }}
.sy-jump-group {{ padding: 8px 12px 2px 12px; }}
.sy-q-line {{ padding: 7px 14px 7px 11px; border-radius: 9px; border-left: 3px solid transparent; font-weight: normal; }}
.sy-key-hint {{ font-size: 0.8em; font-weight: 700; padding: 0 6px; border-radius: 4px; background: alpha(currentColor, 0.14); }}
.sy-count.finished {{ background: {TEAL}; }}
button.sy-q-finished {{ color: {teal_text}; }}
.sy-ask-footer {{ padding: 8px 14px 12px 14px; }}
{orange_ask}{teal_ask}.sy-side-strip {{ padding: 8px 4px; border-left: 1px solid alpha(currentColor, 0.15); }}
.sy-side-strip button {{ min-width: 30px; min-height: 30px; padding: 2px; }}
.sy-hit {{ background: alpha(currentColor, 0.05); border-radius: 8px; padding: 12px; }}
.sy-search-index {{ padding: 6px 16px; }}
.sy-conversation {{ background: transparent; }}
.sy-conversation > row {{ padding: 0 12px; background: transparent; }}
.sy-message {{ margin-top: 0; padding: 2px 12px; border-left: 2px solid transparent; border-right: 2px solid transparent; }}
.sy-message.sy-first {{ margin-top: 10px; padding-top: 8px; border-top-left-radius: 8px; border-top-right-radius: 8px; }}
.sy-message.sy-last {{ padding-bottom: 8px; border-bottom-left-radius: 8px; border-bottom-right-radius: 8px; }}
.sy-message.sy-owner {{ background: alpha(currentColor, 0.06); }}
.sy-message.sy-current {{ border-left-color: {SIGNAL_ORANGE}; border-right-color: {SIGNAL_ORANGE}; }}
button.sy-message {{ margin: 8px 0; padding: 4px 14px; }}
.sy-pull-list {{ background: transparent; }}
.sy-pull-list > row {{ padding: 0; background: transparent; }}
.sy-pull-thread {{ background: alpha(currentColor, 0.05); border-radius: 8px; padding: 10px; }}
.sy-log, .sy-log textview, .sy-log text {{ background: alpha(#e01b24, 0.07); border-radius: 6px; }}
.sy-side-strip button:checked {{ background: alpha({SIGNAL_ORANGE}, 0.16); color: {accent_text}; }}
.sy-side-strip button.sy-needs-you {{ background-image: radial-gradient(circle at 78% 22%, {SIGNAL_ORANGE} 4px, transparent 5px); }}
.sy-side-panel {{
  background-color: @window_bg_color;
  color: @window_fg_color;
  border-left: 1px solid alpha(currentColor, 0.15);
  box-shadow: -3px 0 12px rgba(0, 0, 0, {panel_shadow});
  outline: none;
}}
button.sy-row-servers {{ padding: 0 6px; min-height: 0; }}
.sy-insight-card {{ padding: 10px 12px; }}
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
.sy-swatch.sy-opencode {{ background: {tool_green}; }}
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
progressbar.sy-opencode > trough > progress {{ background: {tool_green}; }}
progressbar.sy-neutral > trough > progress {{ background: alpha(currentColor, 0.45); }}
columnview.sy-table {{ background: transparent; }}
columnview.sy-table > listview > row {{ min-height: 30px; }}

"#
    )
}

/// The fill and the text of a chip of each tone: info, good, bad, attention.
pub fn tone_colours(dark: bool) -> [(&'static str, &'static str); 4] {
    if dark {
        [
            ("#1F3350", "#A6C8FA"),
            ("#1C3D2A", "#8FF0A4"),
            ("#4A2325", "#FFB1A8"),
            ("#4A2F0E", "#FFC27A"),
        ]
    } else {
        [
            ("#DCEAFB", "#14539E"),
            ("#D5F0DC", "#17602F"),
            ("#FBDEDD", "#A11921"),
            ("#FFE4C4", "#833F00"),
        ]
    }
}

/// The inbox: chips by tone, the facts, the sections and what Markdown is drawn with.
fn inbox_css(dark: bool) -> String {
    let [info, good, bad, attention] = tone_colours(dark);
    let mut css: String = [
        ("info", info),
        ("good", good),
        ("bad", bad),
        ("attention", attention),
    ]
    .iter()
    .map(|(tone, (fill, text))| {
        format!(".sy-chip.sy-tone-{tone} {{ background: {fill}; color: {text}; }}\n")
    })
    .collect();
    css.push_str(&format!(
        r#"
.sy-info-text {{ color: {info_text}; }}
.sy-bad-text {{ color: {bad_text}; }}
.sy-inbox-row {{ padding: 4px 0; }}
.sy-pick {{ opacity: 0; }}
row:hover .sy-pick, .sy-picking .sy-pick, .sy-pick:checked, .sy-pick:focus-visible {{ opacity: 1; }}
.sy-writing {{ padding: 12px; border-radius: 12px; background-color: alpha(currentColor, 0.05); }}
/* The files of a form, while one of them has the keyboard. */
.sy-files:focus-within {{ outline: 2px solid alpha(@accent_color, 0.6); outline-offset: 2px; border-radius: 12px; }}
button.sy-row-link {{ min-height: 0; min-width: 0; padding: 2px; margin: -3px -2px -3px 0; -gtk-icon-size: 13px; opacity: 0.55; }}
button.sy-row-link:hover, button.sy-row-link:focus-visible {{ opacity: 1; }}
.sy-item-title {{ font-size: 1.55em; font-weight: 800; line-height: 1.2; }}
.sy-facts {{ padding: 12px 16px; border-radius: 12px; background: alpha(currentColor, 0.05); }}
.sy-quiet-line {{ color: alpha(currentColor, 0.75); }}
.sy-changes {{ padding: 8px 14px; border-radius: 9px; background: alpha({SIGNAL_ORANGE}, 0.10); }}
.sy-digest {{ padding: 10px 14px; border-radius: 9px; }}
.sy-digest.working {{ background: {info_fill}; color: {info_text}; }}
.sy-digest.failed {{ background: {bad_fill}; color: {bad_text}; }}
.sy-section {{ margin-top: 14px; padding-top: 16px; border-top: 1px solid alpha(currentColor, 0.14); }}
.sy-section-title {{ font-size: 1.2em; font-weight: 800; }}
button.sy-section-toggle {{ padding: 4px 8px; margin-left: -8px; min-height: 0; }}
/* Open is the normal state of a section: no pressed-in look. */
button.sy-section-toggle:checked {{ background: transparent; }}
button.sy-section-toggle:checked:hover {{ background: alpha(currentColor, 0.07); }}
.sy-link-row {{ padding: 9px 12px; }}
.sy-comment {{ padding: 12px 0 12px 9px; border-left: 3px solid transparent; }}
.sy-comment.sy-marked {{ border-left-color: {SIGNAL_ORANGE}; background: alpha({SIGNAL_ORANGE}, 0.09); border-radius: 0 9px 9px 0; padding-right: 12px; }}
.sy-md label {{ line-height: 1.4; }}
.sy-md label.sy-h1 {{ font-size: 1.3em; font-weight: 800; margin-top: 8px; }}
.sy-md label.sy-h2 {{ font-size: 1.15em; font-weight: 800; margin-top: 8px; }}
.sy-md label.sy-h3 {{ font-size: 1em; font-weight: 800; margin-top: 4px; }}
.sy-md label.sy-h4 {{ font-weight: 700; opacity: 0.8; }}
.sy-md label.sy-code-text {{ line-height: 1.35; font-size: 0.92em; }}
.sy-code {{ padding: 10px 14px; border-radius: 9px; background: alpha(currentColor, 0.06); border: 1px solid alpha(currentColor, 0.08); }}
.sy-code-language {{ font-size: 0.8em; margin-bottom: 4px; }}
.sy-quote {{ padding: 2px 14px; border-left: 3px solid alpha(currentColor, 0.25); }}
.sy-quote:dir(rtl) {{ border-left: none; border-right: 3px solid alpha(currentColor, 0.25); }}
.sy-callout {{ padding: 10px 14px; border-radius: 0 9px 9px 0; }}
.sy-callout-title {{ font-weight: 700; }}
.sy-callout.sy-info, .sy-callout.sy-note {{ background: alpha({INFO_BLUE}, 0.12); border-color: {INFO_BLUE}; }}
.sy-callout.sy-warning {{ background: alpha({SIGNAL_ORANGE}, 0.13); border-color: {SIGNAL_ORANGE}; }}
.sy-callout.sy-success {{ background: alpha(@success_color, 0.12); border-color: @success_color; }}
.sy-callout.sy-error {{ background: alpha(@error_color, 0.12); border-color: @error_color; }}
.sy-task {{ min-width: 14px; min-height: 14px; margin-top: 3px; margin-left: 2px; margin-right: 2px; border-radius: 4px; border: 1.5px solid alpha(currentColor, 0.45); }}
.sy-task.done {{ background: {SIGNAL_ORANGE}; border-color: {SIGNAL_ORANGE}; color: {CARBON_BLACK}; }}
.sy-table-frame {{ border: 1px solid alpha(currentColor, 0.15); border-radius: 9px; }}
.sy-md label.sy-cell {{ padding: 7px 11px; border-bottom: 1px solid alpha(currentColor, 0.10); }}
.sy-md label.sy-cell.sy-head {{ font-weight: 700; background: alpha(currentColor, 0.06); border-bottom-color: alpha(currentColor, 0.2); }}
"#,
        info_fill = info.0,
        info_text = info.1,
        bad_fill = bad.0,
        bad_text = bad.1,
    ));
    css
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

pub fn state_css(session: &switchyard_proto::Session) -> &'static str {
    use switchyard_proto::SessionState::*;
    if app_core::questions::finished_turn(session) {
        return "state-finished";
    }
    match session.state {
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
    fn what_the_aws_card_says_quietly_can_be_read() {
        for dark in [false, true] {
            let css = stylesheet(dark);
            let rule = css
                .lines()
                .find(|l| l.starts_with("#sy-aws-card .dim-label"))
                .expect("a rule for the quiet words of the card");
            assert!(rule.contains("opacity: 1"), "{rule}");
            let colour = rule
                .split("color: ")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap();
            let card = if dark { "#36363a" } else { "#ffffff" };
            assert!(contrast(colour, card) >= 4.5, "{colour} on {card}");
        }
    }

    #[test]
    fn the_captions_of_the_aws_card_can_be_read() {
        for dark in [false, true] {
            let css = stylesheet(dark);
            // The captions of entry rows and what an expander says under itself.
            let rule = css
                .lines()
                .find(|l| l.starts_with("#sy-aws-card row .subtitle"))
                .expect("a rule for the captions");
            assert!(rule.contains("opacity: 1"), "{rule}");
        }
    }

    #[test]
    fn what_the_orange_and_the_teal_dropdown_say_can_be_read() {
        for dark in [false, true] {
            for finished in [false, true] {
                let c = ask_colours(dark, finished);
                for surface in [c.fill, c.boxed] {
                    for text in [c.text, c.quiet, c.accent] {
                        let ratio = contrast(text, surface);
                        assert!(ratio >= 4.5, "{text} on {surface}: {ratio:.2}");
                    }
                }
                assert!(contrast(CARBON_BLACK, c.edge) >= 4.5);
            }
        }
        // A finished turn is teal, on the bar and where it is only text: the sidebar's and the
        // window's surfaces.
        assert_eq!(ask_colours(false, true).fill, "#E3F6F3");
        assert_eq!(ask_colours(true, true).fill, "#15302C");
        assert_eq!(ask_colours(false, true).edge, "#14B8A6");
        for surface in ["#FFFFFF", OFF_WHITE, "#EBEBED"] {
            assert!(contrast(TEAL_TEXT_ON_LIGHT, surface) >= 4.5, "{surface}");
        }
        for surface in [GRAPHITE, "#2E2E32"] {
            assert!(contrast(TEAL_TEXT_ON_DARK, surface) >= 4.5, "{surface}");
        }
    }

    #[test]
    fn the_coloured_chips_can_be_read_light_and_dark() {
        for dark in [false, true] {
            for (fill, text) in tone_colours(dark) {
                let ratio = contrast(text, fill);
                assert!(ratio >= 4.5, "{text} on {fill}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn chip_and_dot_of_a_finished_turn_are_not_those_of_a_question() {
        use switchyard_proto::WaitingReason;
        let mut s = app_core::testing::sample_data().sessions.remove(0);
        s.state = switchyard_proto::SessionState::WaitingOnMe;
        s.question = None;
        s.waiting_reason = Some(WaitingReason::Question);
        assert_eq!(state_css(&s), "state-finished");
        s.waiting_reason = Some(WaitingReason::Terminal);
        assert_eq!(state_css(&s), "state-waiting");
    }
}
