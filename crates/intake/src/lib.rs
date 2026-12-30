//! Intake: source polling (Jira, GitHub, Slack), task briefs, finish actions,
//! Obsidian export and token usage parsing.

pub mod adf;
pub mod aws;
pub mod brief;
pub mod calendar;
pub mod check;
pub mod error;
pub mod finish;
pub mod github;
pub mod http;
pub mod jira;
pub mod jira_boards;
pub mod markdown;
pub mod mrkdwn;
pub mod obsidian;
pub mod pulls;
pub mod slack;
pub mod source;
pub mod yumdrake;
pub use switchyard_usage as usage;

pub use error::IntakeError;
pub use http::{FakeHttp, HttpClient, HttpRequest, HttpResponse, ReqwestClient, RetryPolicy};
pub use source::{Source, Token};
