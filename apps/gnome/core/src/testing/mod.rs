//! A fake Core that speaks docs/api.md over a real Unix socket. Used by the tests and by the
//! `switchyard-fake-core` binary that feeds the screenshots.

mod fake_core;
mod insight_sample;
mod questions_sample;
mod sample;
mod workers_sample;

pub use fake_core::{
    FakeCore, FakeData, FakeDocker, FakeSuggest, FakeUpdate, Insight, InstallOutcome,
};
pub use insight_sample::{
    cut_usage_history, deleted_agent_entry, deleted_agent_session, mockup_usage_history,
    sample_docker, sample_machine, sample_tool_files, sample_usage_history, usage_history_ending,
    FakeToolFile,
};
pub use sample::{sample_data, sample_suggestion};
pub use workers_sample::{sample_worker_detail, sample_workers};
pub use questions_sample::enable_questions;
