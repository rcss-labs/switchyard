//! What can be opened in a panel over an agent's terminal (docs/design.md 12.1). The terminal keeps
//! its size: a panel is laid over its right side.

/// One panel, with its icon in the strip beside the terminal. A new one is one more variant here and
/// one more page on the agent screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Brief,
    Diff,
    Rules,
    Info,
    Workers,
    PullRequest,
    Files,
    Environment,
    Servers,
    Bundles,
}

impl Panel {
    pub const ALL: [Panel; 10] = [
        Panel::Brief,
        Panel::Diff,
        Panel::Rules,
        Panel::Info,
        Panel::Workers,
        Panel::PullRequest,
        Panel::Files,
        Panel::Environment,
        Panel::Servers,
        Panel::Bundles,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Panel::Brief => "brief",
            Panel::Diff => "diff",
            Panel::Rules => "rules",
            Panel::Info => "info",
            Panel::Workers => "workers",
            Panel::PullRequest => "pull",
            Panel::Files => "files",
            Panel::Environment => "environment",
            Panel::Servers => "servers",
            Panel::Bundles => "bundles",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Panel::Brief => "Brief",
            Panel::Diff => "Diff",
            Panel::Rules => "Rules",
            Panel::Info => "Info",
            Panel::Workers => "Workers",
            Panel::PullRequest => "Pull request",
            Panel::Files => "Files",
            Panel::Environment => "Environment",
            Panel::Servers => "Servers",
            Panel::Bundles => "Bundles",
        }
    }

    /// The icon of the strip, from the desktop's icon theme.
    pub fn icon(self) -> &'static str {
        match self {
            Panel::Brief => "text-x-generic-symbolic",
            Panel::Diff => "view-dual-symbolic",
            Panel::Rules => "view-list-bullet-symbolic",
            Panel::Info => "help-about-symbolic",
            Panel::Workers => "network-workgroup-symbolic",
            Panel::PullRequest => "network-transmit-receive-symbolic",
            Panel::Files => "folder-open-symbolic",
            Panel::Environment => "utilities-terminal-symbolic",
            Panel::Servers => "network-server-symbolic",
            Panel::Bundles => "package-x-generic-symbolic",
        }
    }

    pub fn from_name(name: &str) -> Option<Panel> {
        Panel::ALL.into_iter().find(|p| p.name() == name)
    }

    /// How wide the panel is over a terminal area of this width: 720 for a diff and the workers, 560 for a pull request, 440 for the
    /// others,
    /// and never more than the area.
    pub fn width(self, area: i32) -> i32 {
        let wanted = match self {
            Panel::Diff | Panel::Workers => 720,
            Panel::PullRequest | Panel::Files => 560,
            _ => 440,
        };
        wanted.min(area).max(0)
    }

    /// How far a card on the terminal area (Start, Continue) moves aside for this panel. It stays put
    /// when what would be left is too narrow to read; the terminal itself never moves.
    pub fn card_inset(self, area: i32) -> i32 {
        let covered = self.width(area);
        if area - covered >= 200 {
            covered
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_panel_has_a_name_a_title_and_an_icon_and_the_terminal_is_not_one() {
        assert_eq!(
            Panel::ALL.map(Panel::name),
            [
                "brief",
                "diff",
                "rules",
                "info",
                "workers",
                "pull",
                "files",
                "environment",
                "servers",
                "bundles"
            ]
        );
        assert_eq!(
            Panel::ALL.map(Panel::title),
            [
                "Brief",
                "Diff",
                "Rules",
                "Info",
                "Workers",
                "Pull request",
                "Files",
                "Environment",
                "Servers",
                "Bundles"
            ]
        );
        for panel in Panel::ALL {
            assert!(panel.icon().ends_with("-symbolic"), "{panel:?}");
            assert_eq!(Panel::from_name(panel.name()), Some(panel));
        }
        assert_eq!(Panel::from_name("terminal"), None);
    }

    #[test]
    fn a_diff_is_wider_and_no_panel_is_wider_than_the_terminal_area() {
        assert_eq!(Panel::Diff.width(1000), 720);
        assert_eq!(Panel::Workers.width(1000), 720);
        assert_eq!(Panel::PullRequest.width(1000), 560);
        for panel in [Panel::Brief, Panel::Rules, Panel::Info] {
            assert_eq!(panel.width(1000), 440);
        }
        for panel in Panel::ALL {
            assert_eq!(panel.width(300), 300);
            assert_eq!(panel.width(0), 0);
            assert_eq!(panel.width(-1), 0);
        }
    }

    #[test]
    fn a_card_moves_aside_only_when_there_is_room_left_to_read_it() {
        assert_eq!(Panel::Info.card_inset(1000), 440);
        assert_eq!(Panel::Diff.card_inset(920), 720);
        assert_eq!(Panel::Diff.card_inset(919), 0);
        assert_eq!(Panel::Info.card_inset(300), 0);
    }
}
