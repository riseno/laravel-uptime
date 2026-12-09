use async_trait::async_trait;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::{Incident, Maintenance, NewIncident, NewMaintenance, NewUpdate, Status};

/// Where the crate keeps check results, daily rollups, component state, incidents and
/// maintenance windows.
///
/// With the `database` feature, [`DatabaseStore`](crate::DatabaseStore), on the application's
/// database, is the default. [`MemoryStore`](crate::MemoryStore) keeps everything in the process,
/// for tests and for apps without a database. Pick one with
/// [`UptimeServiceProvider::store`](crate::UptimeServiceProvider::store).
#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// Every component's state.
    async fn states(&self) -> laravel::Result<Vec<ComponentState>>;

    /// One component's state, or `None` before its first check.
    async fn state(&self, component: &str) -> laravel::Result<Option<ComponentState>>;

    /// Save a component's state.
    async fn save_state(&self, state: &ComponentState) -> laravel::Result<()>;

    /// Keep a check's result, and add it to its component's day.
    async fn record(&self, result: &CheckResult) -> laravel::Result<()>;

    /// Each component's probes and passing probes since `since`, leaving out maintenance.
    async fn totals_since(&self, since: Timestamp) -> laravel::Result<Vec<Totals>>;

    /// Each component's days from `first` on.
    async fn days_since(&self, first: Date) -> laravel::Result<Vec<Day>>;

    /// Delete the check results from before `before`, and say how many there were. Days stay.
    async fn prune(&self, before: Timestamp) -> laravel::Result<u64>;

    /// Open an incident with its first update, at `now`.
    async fn open_incident(
        &self,
        incident: &NewIncident,
        now: Timestamp,
    ) -> laravel::Result<Incident>;

    /// Post an update on an incident, at `now`, or `None` when there's no such incident.
    async fn update_incident(
        &self,
        id: i64,
        update: &NewUpdate,
        now: Timestamp,
    ) -> laravel::Result<Option<Incident>>;

    /// One incident, with its updates.
    async fn incident(&self, id: i64) -> laravel::Result<Option<Incident>>;

    /// The open incidents, and those resolved from `since` on, newest first.
    async fn incidents(&self, since: Timestamp) -> laravel::Result<Vec<Incident>>;

    /// Schedule a maintenance window.
    async fn schedule_maintenance(
        &self,
        maintenance: &NewMaintenance,
    ) -> laravel::Result<Maintenance>;

    /// The windows that end after `now`, soonest first.
    async fn maintenances(&self, now: Timestamp) -> laravel::Result<Vec<Maintenance>>;

    /// Cancel a maintenance window, and say whether there was one.
    async fn cancel_maintenance(&self, id: i64) -> laravel::Result<bool>;
}

/// What the crate remembers about a component between its checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentState {
    /// The component's slug.
    pub component: String,
    /// The status its checks give it, before maintenance and incidents.
    pub status: Status,
    /// Its latest verdicts, oldest first, as the status rules read them.
    pub recent: Vec<Status>,
    /// When it was last checked.
    pub checked_at: Option<Timestamp>,
    /// How long its slowest target took then, in milliseconds.
    pub latency_ms: Option<i64>,
    /// Why its last check wasn't operational.
    pub message: Option<String>,
    /// The status the last notification announced.
    pub notified: Status,
    /// When that notification went out.
    pub notified_at: Option<Timestamp>,
    /// The automatic incident its outage opened, until it recovers.
    pub incident_id: Option<i64>,
}

impl ComponentState {
    /// The state of a component that was never checked.
    #[must_use]
    pub fn new(component: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            status: Status::Operational,
            recent: Vec::new(),
            checked_at: None,
            latency_ms: None,
            message: None,
            notified: Status::Operational,
            notified_at: None,
            incident_id: None,
        }
    }
}

/// One check of a component: its verdict, its status after the rules, and how many of its
/// targets' probes passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// The component's slug.
    pub component: String,
    /// When it ran.
    pub checked_at: Timestamp,
    /// What the check alone said.
    pub verdict: Status,
    /// The page's status for the component after the check.
    pub status: Status,
    /// How many targets were probed.
    pub probes: i64,
    /// How many of them were up or degraded.
    pub probes_up: i64,
    /// How long the slowest target took, in milliseconds.
    pub latency_ms: Option<i64>,
    /// Why it wasn't operational.
    pub message: Option<String>,
    /// Whether a maintenance window covered it, which leaves it out of the uptime.
    pub maintenance: bool,
}

/// A component's probes and passing probes over a window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totals {
    /// The component's slug.
    pub component: String,
    /// How many probes ran, outside maintenance.
    pub probes: i64,
    /// How many of them were up or degraded.
    pub probes_up: i64,
}

/// A component's checks on one day, in UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// The component's slug.
    pub component: String,
    /// The day.
    pub day: Date,
    /// How many probes ran, outside maintenance.
    pub probes: i64,
    /// How many of them were up or degraded.
    pub probes_up: i64,
    /// How many checks ended `Operational`.
    pub operational: i64,
    /// How many checks ended `DegradedPerformance`.
    pub degraded: i64,
    /// How many checks ended `PartialOutage`.
    pub partial: i64,
    /// How many checks ended `MajorOutage`.
    pub major: i64,
    /// How many checks ran during maintenance.
    pub maintenance: i64,
}

impl Day {
    /// An empty day.
    #[must_use]
    pub fn new(component: impl Into<String>, day: Date) -> Self {
        Self {
            component: component.into(),
            day,
            probes: 0,
            probes_up: 0,
            operational: 0,
            degraded: 0,
            partial: 0,
            major: 0,
            maintenance: 0,
        }
    }

    /// The day with `result` added.
    pub(crate) fn add(&mut self, result: &CheckResult) {
        if !result.maintenance {
            self.probes += result.probes;
            self.probes_up += result.probes_up;
        }
        *match result.status {
            Status::Operational => &mut self.operational,
            Status::UnderMaintenance => &mut self.maintenance,
            Status::DegradedPerformance => &mut self.degraded,
            Status::PartialOutage => &mut self.partial,
            Status::MajorOutage => &mut self.major,
        } += 1;
    }

    /// The worst status any check ended in, or `None` for a day without checks.
    #[must_use]
    pub fn worst(&self) -> Option<Status> {
        [
            (Status::MajorOutage, self.major),
            (Status::PartialOutage, self.partial),
            (Status::DegradedPerformance, self.degraded),
            (Status::UnderMaintenance, self.maintenance),
            (Status::Operational, self.operational),
        ]
        .into_iter()
        .find_map(|(status, count)| (count > 0).then_some(status))
    }
}

/// The UTC day of a time.
pub(crate) fn day_of(time: Timestamp) -> Date {
    time.to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
        .date()
}
