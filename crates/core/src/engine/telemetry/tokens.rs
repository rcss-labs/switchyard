//! Tokens and cost: the growth of the store's totals, and `<data>/telemetry.json`, which keeps
//! the installation's id and what was counted.

// The tokens' and the sender's tasks remove this.
#![allow(dead_code)]

use super::TokenRow;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::io;
use std::path::Path;
use switchyard_proto::AgentKind;
use switchyard_store::UsageOfModel;

#[derive(Default)]
pub(crate) struct Counted {}

impl Counted {
    /// A file that is missing or cannot be read counts as a first look.
    pub(crate) fn load(_data_dir: &Path) -> Counted {
        // Not built yet.
        Counted::default()
    }

    /// Random, made once.
    pub(crate) fn installation_id(&mut self) -> String {
        // Not built yet.
        String::new()
    }

    /// Adds the growth since the last look to the running totals and gives them. `kinds` says
    /// the tool of each session. A row's `since` is the time of the look before its first
    /// growth, or one second before `now` at the first growth after a start of Core.
    pub(crate) fn grow(
        &mut self,
        _now_totals: &[UsageOfModel],
        _kinds: &HashMap<String, AgentKind>,
        _now: DateTime<Utc>,
    ) -> Vec<TokenRow> {
        // Not built yet.
        Vec::new()
    }

    /// Only the sender calls this, and only while the switch is on.
    pub(crate) fn save(&self) -> io::Result<()> {
        // Not built yet.
        Ok(())
    }
}
