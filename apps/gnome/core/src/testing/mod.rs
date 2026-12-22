//! A fake Core that speaks docs/api.md over a real Unix socket. Used by the tests and by the
//! `switchyard-fake-core` binary that feeds the screenshots.

mod fake_core;
mod sample;

pub use fake_core::{FakeCore, FakeData, FakeUpdate, InstallOutcome};
pub use sample::sample_data;
