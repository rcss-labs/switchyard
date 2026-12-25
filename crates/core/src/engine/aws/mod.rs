//! Firing CloudWatch alarms and unusual costs in the Inbox, read with the owner's SSO profiles
//! (docs/superpowers/specs/2026-12-25-aws-inbox-design.md).

mod connect;
mod rounds;
mod start;

pub(super) use connect::AwsState;
pub(super) use rounds::{aws_loop, Rounds};
pub(super) use start::for_a_host;
