//! StatusNotifierItem tray icon with the "Waiting on me" count and pending approvals (design 12.4).
//! Where no host exists (stock Debian GNOME without the AppIndicator extension) it degrades silently:
//! the sidebar count and the notifications carry the waiting count instead.

use app_core::updates::{UpdateMenuAction, UpdateMenuEntry};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{StandardItem, SubMenu};
use ksni::{MenuItem, Status, ToolTip, Tray};
use switchyard_proto::ApprovalDecision;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    ShowWindow,
    OpenAgent(String),
    Decide(String, ApprovalDecision),
    /// Raise the window on the update message.
    ShowUpdate,
    RestartApp,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrayApproval {
    pub approval_id: String,
    pub session_id: String,
    pub text: String,
    /// The approval carries a warning, or can only be allowed for a whole folder: it is read and
    /// answered in the app, and "Allow once" is not offered here.
    pub needs_reading: bool,
}

pub struct SwitchyardTray {
    waiting: usize,
    approvals: Vec<TrayApproval>,
    update: Option<UpdateMenuEntry>,
    commands: async_channel::Sender<TrayCommand>,
}

fn send(tx: &async_channel::Sender<TrayCommand>, command: TrayCommand) {
    let _ = tx.try_send(command);
}

impl Tray for SwitchyardTray {
    fn id(&self) -> String {
        "com.rcsslabs.switchyard".into()
    }
    fn title(&self) -> String {
        "Switchyard".into()
    }
    fn icon_name(&self) -> String {
        "com.rcsslabs.switchyard".into()
    }
    fn status(&self) -> Status {
        if self.waiting > 0 {
            Status::NeedsAttention
        } else {
            Status::Active
        }
    }
    fn attention_icon_name(&self) -> String {
        "com.rcsslabs.switchyard".into()
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Switchyard".into(),
            description: match self.waiting {
                0 => "No agents waiting on me".into(),
                1 => "1 agent waiting on me".into(),
                n => format!("{n} agents waiting on me"),
            },
            icon_name: String::new(),
            icon_pixmap: vec![],
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        send(&self.commands, TrayCommand::ShowWindow);
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![StandardItem {
            label: format!("Waiting on me: {}", self.waiting),
            enabled: false,
            ..Default::default()
        }
        .into()];
        for approval in self.approvals.iter().take(6) {
            let (open, once, deny) = (
                approval.session_id.clone(),
                approval.approval_id.clone(),
                approval.approval_id.clone(),
            );
            let mut submenu: Vec<MenuItem<Self>> = vec![
                StandardItem {
                    label: "Allow once".into(),
                    activate: Box::new(move |t: &mut Self| {
                        send(
                            &t.commands,
                            TrayCommand::Decide(once.clone(), ApprovalDecision::Once),
                        )
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Deny".into(),
                    activate: Box::new(move |t: &mut Self| {
                        send(
                            &t.commands,
                            TrayCommand::Decide(deny.clone(), ApprovalDecision::Deny),
                        )
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Open agent".into(),
                    activate: Box::new(move |t: &mut Self| {
                        send(&t.commands, TrayCommand::OpenAgent(open.clone()))
                    }),
                    ..Default::default()
                }
                .into(),
            ];
            if approval.needs_reading {
                // It has a warning to read first: only the app can allow it.
                submenu.remove(0);
            }
            items.push(
                SubMenu {
                    label: approval.text.clone(),
                    submenu,
                    ..Default::default()
                }
                .into(),
            );
        }
        if let Some(update) = &self.update {
            items.push(MenuItem::Separator);
            let command = match update.action {
                Some(UpdateMenuAction::Show) => Some(TrayCommand::ShowUpdate),
                Some(UpdateMenuAction::Restart) => Some(TrayCommand::RestartApp),
                None => None,
            };
            items.push(
                StandardItem {
                    label: update.label.clone(),
                    enabled: command.is_some(),
                    activate: Box::new(move |t: &mut Self| {
                        if let Some(command) = &command {
                            send(&t.commands, command.clone());
                        }
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Open Switchyard".into(),
                activate: Box::new(|t: &mut Self| send(&t.commands, TrayCommand::ShowWindow)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|t: &mut Self| send(&t.commands, TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

pub struct TrayHandle(Handle<SwitchyardTray>);

impl TrayHandle {
    pub fn update(
        &self,
        waiting: usize,
        approvals: Vec<TrayApproval>,
        update: Option<UpdateMenuEntry>,
    ) {
        self.0.update(|t| {
            t.waiting = waiting;
            t.approvals = approvals;
            t.update = update;
        });
    }
}

/// Starts the tray on a helper thread and sends the handle back once a host accepted it.
/// Nothing is reported when there is no host: that is a normal desktop configuration.
pub fn start(
    commands: async_channel::Sender<TrayCommand>,
    ready: async_channel::Sender<TrayHandle>,
) {
    let _ = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            let tray = SwitchyardTray {
                waiting: 0,
                approvals: vec![],
                update: None,
                commands,
            };
            if let Ok(handle) = tray.spawn() {
                let _ = ready.send_blocking(TrayHandle(handle));
            }
        });
}
