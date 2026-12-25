//! Which SSO profiles there are, and connecting AWS.

use crate::dispatch::Conn;
use crate::engine::*;
use switchyard_proto::AwsProfiles;
use switchyard_secrets::{AwsCli, SsoLogin, SsoProfile};

/// The answer of what is not built yet.
pub(in crate::engine) fn not_yet() -> RpcError {
    rpc(
        error_code::CONNECTOR_REFUSED,
        "AWS cannot be connected yet.",
    )
}

impl Engine {
    pub(in crate::engine) fn aws_profiles(&self) -> AwsProfiles {
        AwsProfiles::default()
    }

    pub(in crate::engine) async fn aws_connect(&self, _conn: &Conn) -> ApiResult {
        Err(not_yet())
    }
}

/// What connecting gives the rounds. Until it is built they find no profile to ask.
#[allow(dead_code)] // Task 5 calls these and removes this.
impl Engine {
    /// The profiles that are on, read from the owner's file as it is now.
    pub(in crate::engine) fn aws_asked(&self) -> Vec<SsoProfile> {
        Vec::new()
    }

    /// The profiles to ask about costs: of those that are on, the ones named in
    /// `cost_profiles`, or all of them when it is empty.
    pub(in crate::engine) fn aws_cost_asked(&self) -> Vec<SsoProfile> {
        Vec::new()
    }

    /// The regions to look for alarms in: the setting, else those of the profiles that are
    /// on, else `us-east-1`.
    pub(in crate::engine) fn aws_regions(&self) -> Vec<String> {
        Vec::new()
    }

    /// `profile` found `login` expired: the state, the sentence and the command of every
    /// profile of the login, and one notice for it, not one for each profile or round.
    pub(in crate::engine) fn aws_login_expired(&self, _login: &SsoLogin, _profile: &str) {}

    /// `login` answered: what was said of its expiry goes, and the next one is told again.
    pub(in crate::engine) fn aws_login_works(&self, _login: &SsoLogin) {}

    /// What is wrong with this one profile, such as a permission it lacks; `None` when
    /// nothing is any more.
    pub(in crate::engine) fn aws_profile_problem(&self, _profile: &str, _problem: Option<String>) {}

    /// AWS could not be asked at all; `why` is the sentence of the entry.
    pub(in crate::engine) fn aws_unreachable(&self, _why: &str) {}

    /// The `aws` command, run by the broker's command runner: a test puts a stand-in there.
    pub(in crate::engine) fn aws_cli(&self) -> AwsCli {
        self.broker.aws_cli()
    }
}
