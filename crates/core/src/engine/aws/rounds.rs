//! The rounds that ask AWS. They have a loop of their own: their times are not the other
//! sources'.

use crate::engine::Engine;
use std::sync::Arc;

/// Asks nothing yet.
pub(in crate::engine) async fn aws_loop(_engine: Arc<Engine>) {}
