//! What telemetry reads: the usage of each agent and model over all days.

use super::*;

/// What one agent used with one model, all days together.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageOfModel {
    pub session_id: String,
    pub model: String,
    pub usage: TokenUsage,
}

impl Store {
    /// One row for each agent and model. A read only.
    pub fn usage_by_agent_and_model(&self) -> Result<Vec<UsageOfModel>> {
        // Not built yet.
        Ok(Vec::new())
    }
}
