//! Starting an agent on an alarm or a cost.

use crate::engine::Engine;
use switchyard_intake::brief;
use switchyard_proto::SourceItem;

impl Engine {
    /// The brief of an agent on an AWS item: for now only what the item holds.
    pub(in crate::engine) async fn aws_brief(&self, item: &SourceItem) -> String {
        brief::render(item, &[])
    }
}
