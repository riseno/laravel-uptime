use std::fmt;

use serde::{Deserialize, Serialize};

/// A component's status, and the page's overall status, from best to worst.
///
/// The order is the order the page ranks them in, so the worst of several is their `max`.
/// Maintenance ranks above `Operational` and below every problem: a page with one component in
/// maintenance says so, and a page with an outage says that instead.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Every check passes.
    #[default]
    Operational,
    /// A maintenance window covers the component.
    UnderMaintenance,
    /// The component answers, but slowly or with warnings.
    DegradedPerformance,
    /// Some of the component's targets fail, such as one region of several.
    PartialOutage,
    /// Every target fails.
    MajorOutage,
}

impl Status {
    /// The name in JSON, the database and CSS classes, as in `partial_outage`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operational => "operational",
            Self::UnderMaintenance => "under_maintenance",
            Self::DegradedPerformance => "degraded_performance",
            Self::PartialOutage => "partial_outage",
            Self::MajorOutage => "major_outage",
        }
    }

    /// The name people read, as in `Partial outage`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Operational => "Operational",
            Self::UnderMaintenance => "Under maintenance",
            Self::DegradedPerformance => "Degraded performance",
            Self::PartialOutage => "Partial outage",
            Self::MajorOutage => "Major outage",
        }
    }

    /// Whether this is `PartialOutage` or `MajorOutage`, which open an incident.
    #[must_use]
    pub const fn is_outage(self) -> bool {
        matches!(self, Self::PartialOutage | Self::MajorOutage)
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_status_is_the_greatest() {
        let statuses = [
            Status::Operational,
            Status::MajorOutage,
            Status::UnderMaintenance,
        ];

        assert_eq!(statuses.into_iter().max(), Some(Status::MajorOutage));
        assert!(Status::UnderMaintenance < Status::DegradedPerformance);
    }

    #[test]
    fn json_uses_the_same_names() {
        for status in [
            Status::Operational,
            Status::UnderMaintenance,
            Status::DegradedPerformance,
            Status::PartialOutage,
            Status::MajorOutage,
        ] {
            assert_eq!(
                serde_json::to_value(status).unwrap(),
                serde_json::json!(status.as_str())
            );
        }
    }
}
