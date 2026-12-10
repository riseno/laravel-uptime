//! Uptime tracking and a status page for Laravel Rust: probes that the scheduler runs, status
//! rules that don't flap, history with daily rollups and uptime percentages, automatic and
//! manual incidents, maintenance windows, notifications, and a default status page that an
//! application overrides with views of its own.
//!
//! [`UptimeServiceProvider`] registers [`Component`]s, each checked at its own interval by its
//! targets' [`Probe`]s: [`HttpProbe`] through Laravel's HTTP client, so `client::fake()` answers
//! it in tests, [`TlsProbe`] for a certificate's expiry, [`TcpProbe`] for a port, and your own
//! for the database, Redis or a queue. With the `spatie-health` feature, [`HealthProbe`] reads
//! spatie-laravel-health's results.
//!
//! Each check gives a verdict, and the status follows the verdicts once enough of them in a row
//! agree, as [`UptimeConfig::failures`] and [`UptimeConfig::successes`] set. Slow answers are
//! [`Status::DegradedPerformance`], some targets down a [`Status::PartialOutage`], all of them a
//! [`Status::MajorOutage`], and a [`Maintenance`] window overrides them all. An outage opens an
//! [`Incident`], and recovery resolves it; people open others with `uptime:incident` or the API.
//!
//! The [`Store`], the database's [`DatabaseStore`] with the default `database` feature, keeps
//! every [`CheckResult`] and a [`Day`] per component, for uptime over 24 hours, 7, 30 and 90 days,
//! counted [per probe](#uptime), not per minute. The [page](page()), the [JSON](api::summary),
//! the [Atom feed](feed()) and the [badges](badge) read [`Uptime::summary`].
//!
//! Status changes and incident updates dispatch [`StatusChanged`] and [`IncidentUpdated`], which
//! go out as notifications by mail and Slack to `UPTIME_NOTIFY_MAIL` and `UPTIME_NOTIFY_SLACK`,
//! once per `UPTIME_NOTIFY_COOLDOWN`.
//!
//! # Uptime
//!
//! Each check probes each of its component's targets once, and the uptime is the share of those
//! probes that were up or degraded, outside maintenance. A check of three regions, one down,
//! counts three probes and two passing ones. The 24 hour uptime adds up the stored checks of the
//! last 24 hours, and the 7, 30 and 90 day uptimes add up the days of the last 7, 30 or 90 UTC
//! days, today included. Percentages round down to two decimals, so 100% means no probe failed.

mod config;
mod console;
mod history;
mod http;
mod models;
mod notify;
mod probes;
mod provider;
mod rules;
mod stores;
mod uptime;

pub use config::UptimeConfig;
pub use console::commands::{CheckCommand, IncidentCommand, MaintenanceCommand, PruneCommand};
pub use console::publish::PublishCommand;
pub use history::{Bar, Uptimes};
pub use http::feed::feed;
pub use http::page::page;
pub use http::{api, badge};
pub use models::component::Component;
pub use models::incident::{Incident, IncidentStatus, IncidentUpdate, NewIncident, NewUpdate};
pub use models::maintenance::{Maintenance, NewMaintenance};
pub use models::status::Status;
pub use notify::{IncidentUpdated, StatusChanged, Subscriber};
#[cfg(feature = "spatie-health")]
pub use probes::health::HealthProbe;
pub use probes::http::HttpProbe;
pub use probes::probe::{Outcome, Probe, Verdict};
pub use probes::tcp::TcpProbe;
pub use probes::tls::TlsProbe;
pub use provider::UptimeServiceProvider;
#[cfg(feature = "database")]
pub use stores::database::DatabaseStore;
pub use stores::memory::MemoryStore;
pub use stores::store::{CheckResult, ComponentState, Day, Store, Totals};
pub use uptime::{ComponentSummary, Summary, Uptime};
