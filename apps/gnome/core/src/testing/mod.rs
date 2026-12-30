//! A fake Core that speaks docs/api.md over a real Unix socket. Used by the tests and by the
//! `switchyard-fake-core` binary that feeds the screenshots.

mod aws_sample;
mod fake_012;
mod fake_boards;
mod fake_calendar;
mod fake_copies;
mod fake_core;
mod fake_insight;
mod fake_kinds;
mod fake_plan;
mod fake_pulls;
mod fake_routines;
mod fake_search;
mod fake_servers;
mod fake_switch;
mod fake_telemetry;
mod fake_tickets;
mod fake_tools;
mod fake_watch;
mod inbox_sample;
mod insight_sample;
mod questions_sample;
mod sample;
mod workers_sample;

pub use aws_sample::{aws_items, aws_profiles, enable_aws};
pub use fake_012::{sample_later, FakeLater};
pub use fake_boards::{enable_boards, FakeBoards};
pub use fake_calendar::{enable_calendar, FakeCalendar};
pub use fake_copies::{enable_copies, FakeCopies};
pub use fake_core::{
    FakeCore, FakeData, FakeDocker, FakeSuggest, FakeUpdate, Insight, InstallOutcome,
};
pub use fake_insight::{enable_insight, FakeInstruments};
pub use fake_kinds::{enable_kinds, found, FakeKinds};
pub use fake_plan::{busy_plan, sample_plan};
pub use fake_pulls::{sample_pull, FakePulls};
pub use fake_routines::{enable_routines, routine, FakeRoutines, PROPOSED_AT};
pub use fake_search::{FakeConversation, FakeSearch};
pub use fake_servers::{
    changed_key_server, database_servers, enable_databases, enable_servers, no_servers,
    sample_servers, server, FakeServers, Tried, FINGERPRINT, OTHER_FINGERPRINT,
};
pub use fake_switch::{enable_engine_switch, FakeSwitch};
pub use fake_telemetry::{enable_telemetry, FakeTelemetry};
pub use fake_tickets::{enable_tickets, FakeTickets};
pub use fake_tools::{sample_tools, FakeTools};
pub use fake_watch::{sample_collision, FakeWatch};
pub use inbox_sample::slack_detail;
pub use insight_sample::{
    cut_usage_history, deleted_agent_entry, deleted_agent_session, mockup_usage_history,
    sample_docker, sample_machine, sample_tool_files, sample_usage_history, usage_history_ending,
    FakeToolFile,
};
pub use questions_sample::enable_questions;
pub use sample::{enable_projects, sample_data, sample_suggestion};
pub use workers_sample::{sample_worker_detail, sample_workers};
