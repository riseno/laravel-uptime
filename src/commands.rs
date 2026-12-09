use laravel::console::{Console, clap};
use laravel::container::Inject;
use laravel::time::{Span, Timestamp, civil, tz::TimeZone};

use crate::{IncidentStatus, NewIncident, NewMaintenance, NewUpdate, Status, Uptime, UptimeConfig};

/// Check components now, as the scheduler does, and print what each check found.
#[derive(clap::Parser)]
#[command(name = "uptime:check")]
pub struct CheckCommand {
    /// The slug of the component to check. Every component with probes by default.
    component: Option<String>,
}

#[laravel::console::command]
impl CheckCommand {
    async fn handle(self, console: &mut Console, uptime: Inject<Uptime>) -> laravel::Result<()> {
        let results = match &self.component {
            Some(slug) => vec![uptime.check(slug).await?],
            None => uptime.check_all().await?,
        };
        if results.is_empty() {
            console.info("No component has probes to check.");
            return Ok(());
        }
        console.table(
            ["Component", "Check", "Status", "Latency", "Message"],
            results.iter().map(|result| {
                [
                    result.component.clone(),
                    result.verdict.label().to_owned(),
                    result.status.label().to_owned(),
                    result
                        .latency_ms
                        .map_or_else(String::new, |latency| format!("{latency}ms")),
                    result.message.clone().unwrap_or_default(),
                ]
            }),
        );
        Ok(())
    }
}

/// Delete the check results older than `UPTIME_RETENTION_DAYS`. The daily rollups stay.
#[derive(clap::Parser)]
#[command(name = "uptime:prune")]
pub struct PruneCommand;

#[laravel::console::command]
impl PruneCommand {
    async fn handle(self, console: &mut Console, uptime: Inject<Uptime>) -> laravel::Result<()> {
        let pruned = uptime.prune().await?;
        let days = laravel::config()
            .section::<UptimeConfig>()
            .retention_days
            .max(1);
        console.success(format!(
            "Pruned {pruned} check results older than {days} days."
        ));
        Ok(())
    }
}

/// Open, update, resolve and list incidents.
#[derive(clap::Parser)]
#[command(name = "uptime:incident")]
pub struct IncidentCommand {
    #[command(subcommand)]
    action: IncidentAction,
}

#[derive(clap::Subcommand)]
enum IncidentAction {
    /// Open an incident.
    Create {
        /// What the page shows, as in "Payments are slow".
        title: String,
        /// The first update.
        #[arg(long, short)]
        message: String,
        /// A component it affects, by slug. Repeat it for several.
        #[arg(long = "component", short)]
        components: Vec<String>,
        /// How bad it is for them: none, degraded, partial or major.
        #[arg(long, default_value = "none", value_parser = impact)]
        impact: Status,
        /// Where it stands: investigating, identified or monitoring.
        #[arg(long, default_value = "investigating", value_parser = incident_status)]
        status: IncidentStatus,
    },
    /// Post an update on an incident.
    Update {
        /// The incident's ID.
        id: i64,
        /// What happened.
        #[arg(long, short)]
        message: String,
        /// Where it stands now: investigating, identified, monitoring or resolved.
        #[arg(long, default_value = "identified", value_parser = incident_status)]
        status: IncidentStatus,
        /// A new impact: none, degraded, partial or major.
        #[arg(long, value_parser = impact)]
        impact: Option<Status>,
    },
    /// Resolve an incident.
    Resolve {
        /// The incident's ID.
        id: i64,
        /// The last update.
        #[arg(long, short, default_value = "This incident has been resolved.")]
        message: String,
    },
    /// List the open incidents, and those resolved recently.
    List,
}

#[laravel::console::command]
impl IncidentCommand {
    async fn handle(self, console: &mut Console, uptime: Inject<Uptime>) -> laravel::Result<()> {
        let incident = match self.action {
            IncidentAction::Create {
                title,
                message,
                components,
                impact,
                status,
            } => {
                uptime
                    .open_incident(NewIncident {
                        title,
                        status,
                        impact,
                        components,
                        message,
                        ..NewIncident::default()
                    })
                    .await?
            }
            IncidentAction::Update {
                id,
                message,
                status,
                impact,
            } => {
                uptime
                    .update_incident(
                        id,
                        NewUpdate {
                            status,
                            message,
                            impact,
                        },
                    )
                    .await?
            }
            IncidentAction::Resolve { id, message } => {
                uptime
                    .update_incident(
                        id,
                        NewUpdate {
                            status: IncidentStatus::Resolved,
                            message,
                            impact: None,
                        },
                    )
                    .await?
            }
            IncidentAction::List => {
                let summary = uptime.summary().await?;
                console.table(
                    ["ID", "Title", "Status", "Impact", "Components", "Opened"],
                    summary.incidents.iter().map(|incident| {
                        [
                            incident.id.to_string(),
                            incident.title.clone(),
                            incident.status.label().to_owned(),
                            incident.impact.label().to_owned(),
                            incident.components.join(", "),
                            incident
                                .created_at
                                .strftime("%Y-%m-%d %H:%M UTC")
                                .to_string(),
                        ]
                    }),
                );
                return Ok(());
            }
        };
        console.success(format!(
            "Incident {} \"{}\" is {}.",
            incident.id,
            incident.title,
            incident.status.label().to_lowercase()
        ));
        Ok(())
    }
}

/// Schedule, list and cancel maintenance windows.
#[derive(clap::Parser)]
#[command(name = "uptime:maintenance")]
pub struct MaintenanceCommand {
    #[command(subcommand)]
    action: MaintenanceAction,
}

#[derive(clap::Subcommand)]
enum MaintenanceAction {
    /// Schedule a maintenance window.
    Schedule {
        /// What the page shows, as in "Database upgrade".
        title: String,
        /// When it starts, in UTC, as in "2026-12-10 02:00" or "2026-12-10T02:00:00Z". Now by
        /// default.
        #[arg(long, value_parser = time)]
        starts: Option<Timestamp>,
        /// How long it lasts, as in "2h" or "90m".
        #[arg(long = "for", default_value = "1h", value_parser = span)]
        duration: Span,
        /// A component it covers, by slug. Repeat it for several. Every component by default.
        #[arg(long = "component", short)]
        components: Vec<String>,
        /// What people should expect.
        #[arg(long, short)]
        message: Option<String>,
    },
    /// List the windows that are running or coming.
    List,
    /// Cancel a maintenance window.
    Cancel {
        /// The window's ID.
        id: i64,
    },
}

#[laravel::console::command]
impl MaintenanceCommand {
    async fn handle(self, console: &mut Console, uptime: Inject<Uptime>) -> laravel::Result<()> {
        match self.action {
            MaintenanceAction::Schedule {
                title,
                starts,
                duration,
                components,
                message,
            } => {
                let starts_at = starts.unwrap_or_else(|| laravel::now().timestamp());
                let ends_at = starts_at.checked_add(duration)?;
                let window = uptime
                    .schedule_maintenance(NewMaintenance {
                        title,
                        message,
                        components,
                        starts_at,
                        ends_at,
                    })
                    .await?;
                console.success(format!(
                    "Maintenance {} \"{}\" runs from {} to {}.",
                    window.id, window.title, window.starts_at, window.ends_at
                ));
            }
            MaintenanceAction::List => {
                let maintenances = uptime
                    .store()
                    .maintenances(laravel::now().timestamp())
                    .await?;
                console.table(
                    ["ID", "Title", "Components", "Starts", "Ends"],
                    maintenances.iter().map(|window| {
                        [
                            window.id.to_string(),
                            window.title.clone(),
                            if window.components.is_empty() {
                                "all".to_owned()
                            } else {
                                window.components.join(", ")
                            },
                            window.starts_at.to_string(),
                            window.ends_at.to_string(),
                        ]
                    }),
                );
            }
            MaintenanceAction::Cancel { id } => {
                uptime.cancel_maintenance(id).await?;
                console.success(format!("Maintenance {id} is cancelled."));
            }
        }
        Ok(())
    }
}

fn impact(name: &str) -> Result<Status, String> {
    match name {
        "none" | "operational" => Ok(Status::Operational),
        "degraded" | "degraded_performance" => Ok(Status::DegradedPerformance),
        "partial" | "partial_outage" => Ok(Status::PartialOutage),
        "major" | "major_outage" => Ok(Status::MajorOutage),
        _ => Err("expected none, degraded, partial or major".to_owned()),
    }
}

fn incident_status(name: &str) -> Result<IncidentStatus, String> {
    IncidentStatus::parse(name)
        .ok_or_else(|| "expected investigating, identified, monitoring or resolved".to_owned())
}

/// A time in UTC: RFC 3339, or a date and time without an offset.
fn time(text: &str) -> Result<Timestamp, String> {
    text.parse::<Timestamp>()
        .or_else(|_| {
            text.parse::<civil::DateTime>()
                .and_then(|time| time.to_zoned_datetime(TimeZone::UTC))
                .map(|time| time.timestamp())
        })
        .map_err(|_| "expected a time such as 2026-12-10 02:00 or 2026-12-10T02:00:00Z".to_owned())
}

fn span(text: &str) -> Result<Span, String> {
    text.parse::<Span>()
        .map_err(|_| "expected a length of time such as 2h or 90m".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_without_an_offset_are_utc() {
        let expected: Timestamp = "2026-12-10T02:00:00Z".parse().unwrap();
        assert_eq!(time("2026-12-10 02:00"), Ok(expected));
        assert_eq!(time("2026-12-10T02:00:00Z"), Ok(expected));
        assert_eq!(time("2026-12-10T03:00:00+01:00"), Ok(expected));
        assert!(time("tomorrow").is_err());
    }

    #[test]
    fn impacts_have_short_names() {
        assert_eq!(impact("major"), Ok(Status::MajorOutage));
        assert_eq!(impact("none"), Ok(Status::Operational));
        assert!(impact("maintenance").is_err());
        assert!(span("90m").is_ok());
    }
}
