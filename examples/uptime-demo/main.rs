//! A status page set up the way the README says, to see the crate on your machine. The README's
//! "Trying it out" shows how to run it.
//!
//! Three components watch routes of this same app: `website` is always up, `search` answers in
//! 1.2 seconds, over its 800ms threshold, so it's degraded, and `payments` returns `503`, so it
//! falls into a major outage and opens an incident. `demo:seed` fills their last 90 days with
//! synthetic history, a resolved incident and a maintenance window tomorrow, so the page has
//! something to show at once. None of it is real data.

use std::process::ExitCode;
use std::time::Duration;

use laravel::console::{Console, clap};
use laravel::container::Inject;
use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel_uptime::{
    CheckResult, Component, HttpProbe, IncidentStatus, NewIncident, NewMaintenance, NewUpdate,
    Probe, Status, Uptime, UptimeServiceProvider,
};

fn main() -> ExitCode {
    configure().run()
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(
                UptimeServiceProvider::new()
                    .component(
                        Component::new("website", "Website")
                            .description("The marketing site and the docs.")
                            .group("Public")
                            .every(10.seconds())
                            .probe(local("/demo/up", None)),
                    )
                    .component(
                        Component::new("search", "Search API")
                            .description("Answers in about 1.2 seconds, over its 800ms threshold.")
                            .group("Public")
                            .every(10.seconds())
                            .probe(local("/demo/slow", Some(800))),
                    )
                    .component(
                        Component::new("payments", "Payments")
                            .description(
                                "Card payments and invoices. Its health check returns 503.",
                            )
                            .group("Billing")
                            .every(10.seconds())
                            .probe(local("/demo/down", None)),
                    ),
            );
        })
        .with_commands(|commands, _| {
            commands.add::<Seed>();
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/", async || Redirect::to("/status"));
                route.get("/demo/up", async || "ok");
                route.get("/demo/slow", async || {
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    "ok"
                });
                route.get("/demo/down", async || {
                    (StatusCode::SERVICE_UNAVAILABLE, "down")
                });
            });
        })
}

/// An [`HttpProbe`] of one of this app's own routes, at `APP_URL`, which the checks read when
/// they run.
fn local(path: &'static str, degraded_after_ms: Option<u64>) -> impl Probe {
    move || async move {
        let mut probe = HttpProbe::get(laravel::url::to(path)).timeout(5.seconds());
        if let Some(threshold) = degraded_after_ms {
            probe = probe.degraded_after(Duration::from_millis(threshold));
        }
        probe.check().await
    }
}

/// Fill the last 90 days with synthetic history, a resolved incident and a maintenance window.
#[derive(clap::Parser)]
#[command(name = "demo:seed")]
struct Seed;

#[laravel::console::command]
impl Seed {
    async fn handle(self, console: &mut Console, uptime: Inject<Uptime>) -> laravel::Result<()> {
        let store = uptime.store();
        let now = laravel::now().timestamp();

        for day in 1..90_i64 {
            for hour in (0..24).step_by(2) {
                let at = now.saturating_sub((day * 24 - hour).hours())?;
                for (component, status) in [
                    ("website", website(day, hour)),
                    ("search", search(day, hour)),
                    ("payments", payments(day, hour)),
                ] {
                    store.record(&result(component, at, status)).await?;
                }
            }
        }

        let opened = now.saturating_sub((12 * 24 - 3).hours())?;
        let incident = store
            .open_incident(
                &NewIncident {
                    title: "Payments are failing for some cards".into(),
                    status: IncidentStatus::Investigating,
                    impact: Status::PartialOutage,
                    components: vec!["payments".into()],
                    message: "Some card payments fail with a timeout. We're looking into it."
                        .into(),
                    ..NewIncident::default()
                },
                opened,
            )
            .await?;
        for (minutes, status, message) in [
            (
                25,
                IncidentStatus::Identified,
                "Our card processor's EU region is timing out. We're moving traffic to the US region.",
            ),
            (
                50,
                IncidentStatus::Monitoring,
                "Payments go through the US region now. We're watching the error rate.",
            ),
            (
                95,
                IncidentStatus::Resolved,
                "Payments have worked normally for 45 minutes. This incident is resolved.",
            ),
        ] {
            let update = NewUpdate {
                status,
                message: message.into(),
                impact: None,
            };
            store
                .update_incident(incident.id, &update, opened.checked_add(minutes.minutes())?)
                .await?;
        }

        let tomorrow = now.checked_add(30.hours())?;
        uptime
            .schedule_maintenance(NewMaintenance {
                title: "Search index rebuild".into(),
                message: Some("Search answers may be slow while the index is rebuilt.".into()),
                components: vec!["search".into()],
                starts_at: tomorrow,
                ends_at: tomorrow.checked_add(2.hours())?,
            })
            .await?;

        console.success(
            "Seeded 90 days of synthetic history, a resolved incident and a maintenance window.",
        );
        Ok(())
    }
}

fn result(component: &str, at: Timestamp, status: Status) -> CheckResult {
    let down = status.is_outage();
    CheckResult {
        component: component.into(),
        checked_at: at,
        verdict: status,
        status,
        probes: 1,
        probes_up: i64::from(!down),
        latency_ms: Some(if status == Status::DegradedPerformance {
            1200
        } else {
            90
        }),
        message: down.then(|| "Returned 503 Service Unavailable".into()),
        maintenance: status == Status::UnderMaintenance,
    }
}

// Synthetic history, the same on every run...

fn website(day: i64, hour: i64) -> Status {
    match (day, hour) {
        (63, 4) => Status::MajorOutage,
        (31, 2..=6) => Status::UnderMaintenance,
        _ => Status::Operational,
    }
}

fn search(day: i64, hour: i64) -> Status {
    match (day % 17, hour) {
        (3, 10..=14) | (9, 18) => Status::DegradedPerformance,
        _ if day == 44 && hour < 8 => Status::PartialOutage,
        _ => Status::Operational,
    }
}

fn payments(day: i64, hour: i64) -> Status {
    match (day, hour) {
        (12, 2..=4) => Status::PartialOutage,
        (57, 8..=12) => Status::MajorOutage,
        (21, 14) => Status::DegradedPerformance,
        _ => Status::Operational,
    }
}
