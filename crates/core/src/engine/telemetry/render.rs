//! The figures as an OTLP `ExportMetricsServiceRequest` in JSON. What leaves is built here and
//! only from the values of the spec's table.

// The renderer's and the sender's tasks remove this.
#![allow(dead_code)]

use super::{Copy, Extra, Leaves};
use std::collections::BTreeMap;
use switchyard_proto::{AgentKind, TelemetryNames};

/// The resource of a request; `service.name` is always `switchyard`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Resource {
    /// `service.version`.
    pub version: String,
    /// `service.instance.id`.
    pub installation_id: String,
    /// `os.type`.
    pub os: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub body: String,
    /// How many data points the body has.
    pub figures: u32,
}

/// Two renders of one copy are equal byte for byte.
pub(crate) fn render(
    _copy: &Copy,
    _extra: &Extra,
    _names: &TelemetryNames,
    _leaves: &BTreeMap<AgentKind, Leaves>,
    _resource: &Resource,
) -> Rendered {
    // Not built yet.
    Rendered::default()
}

/// As `render`; a body above `most_bytes` is built again without the names of agents, which the
/// second value says.
pub(crate) fn render_within(
    copy: &Copy,
    extra: &Extra,
    names: &TelemetryNames,
    leaves: &BTreeMap<AgentKind, Leaves>,
    resource: &Resource,
    _most_bytes: usize,
) -> (Rendered, bool) {
    // Not built yet.
    (render(copy, extra, names, leaves, resource), false)
}
