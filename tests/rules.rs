//! The status rules through real checks: flapping, degraded, outages, recovery, partial outages
//! and maintenance.

mod common;

use laravel::http::client::{self, Request};
use laravel::testing::prelude::*;
use laravel_uptime::{Component, HttpProbe, NewMaintenance, Status, Uptime, UptimeServiceProvider};

use common::{API, check, fake};

async fn status(app: &Application, component: &str) -> Status {
    let summary = app.resolve::<Uptime>().await.summary().await.unwrap();
    summary
        .components
        .iter()
        .find(|summary| summary.slug == component)
        .unwrap()
        .status
}

#[laravel::test(app = common::create)]
async fn an_outage_takes_three_failures_in_a_row(app: Application) {
    let _http = fake(&[("api.test/*", 503)]);

    assert_eq!(check(&app, "api", 2).await.status, Status::Operational);
    let third = check(&app, "api", 1).await;

    assert_eq!(third.verdict, Status::MajorOutage);
    assert_eq!(third.status, Status::MajorOutage);
    assert_eq!(status(&app, "api").await, Status::MajorOutage);
}

#[laravel::test(app = common::create)]
async fn flapping_checks_keep_the_status(app: Application) {
    let _http = client::fake()
        .with(
            "api.test/*",
            client::sequence()
                .push(503)
                .push(200)
                .push(503)
                .push(200)
                .push(503)
                .push(503),
        )
        .prevent_stray_requests();

    for _ in 0..6 {
        assert_eq!(check(&app, "api", 1).await.status, Status::Operational);
    }
}

#[laravel::test(app = common::create)]
async fn recovery_takes_two_successes_in_a_row(app: Application) {
    let _http = client::fake()
        .with(
            "api.test/*",
            client::sequence()
                .push(503)
                .push(503)
                .push(503)
                .push(200)
                .push(503)
                .push(200)
                .push(200),
        )
        .prevent_stray_requests();

    let statuses: Vec<Status> = {
        let mut statuses = Vec::new();
        for _ in 0..7 {
            statuses.push(check(&app, "api", 1).await.status);
        }
        statuses
    };

    use Status::{MajorOutage as Down, Operational as Up};
    assert_eq!(statuses, [Up, Up, Down, Down, Down, Down, Up]);
}

fn with_latency_threshold() -> Application {
    common::configure_with(UptimeServiceProvider::new().component(
        Component::new("api", "API").probe(HttpProbe::get(API).degraded_after(1.seconds())),
    ))
    .create()
}

#[laravel::test(app = with_latency_threshold)]
async fn slow_answers_make_a_component_degraded(app: Application) {
    app.freeze_time();
    let clock = app.clone();
    let slow = move |_: &Request| {
        clock.travel(2.seconds());
        200
    };
    let _http = client::fake()
        .with(
            "api.test/*",
            client::sequence()
                .push(slow.clone())
                .push(slow.clone())
                .push(slow)
                .push(200)
                .push(200),
        )
        .prevent_stray_requests();

    let statuses: Vec<Status> = {
        let mut statuses = Vec::new();
        for _ in 0..5 {
            statuses.push(check(&app, "api", 1).await.status);
        }
        statuses
    };

    use Status::{DegradedPerformance as Slow, Operational as Up};
    assert_eq!(statuses, [Up, Up, Slow, Slow, Up]);
}

fn with_threshold() -> Application {
    common::configure_with(
        UptimeServiceProvider::new().component(
            Component::new("api", "API")
                .failures_before_outage(2)
                .successes_before_recovery(1)
                .probe(HttpProbe::get(API).degraded_after(1.seconds())),
        ),
    )
    .create()
}

#[laravel::test(app = with_threshold)]
async fn a_component_can_set_its_own_thresholds(app: Application) {
    app.freeze_time();
    let clock = app.clone();
    let _http = client::fake()
        .with(
            "api.test/*",
            client::sequence()
                .push(move |_: &Request| {
                    clock.travel(2.seconds());
                    200
                })
                .push(200)
                .push(503)
                .push(503)
                .push(200),
        )
        .prevent_stray_requests();

    // One slow check of two isn't enough, a failure after it is, and one success recovers...
    let first = check(&app, "api", 1).await;
    assert_eq!(
        (first.verdict, first.status),
        (Status::DegradedPerformance, Status::Operational)
    );
    assert_eq!(check(&app, "api", 1).await.status, Status::Operational);
    assert_eq!(check(&app, "api", 1).await.status, Status::Operational);
    assert_eq!(check(&app, "api", 1).await.status, Status::MajorOutage);
    assert_eq!(check(&app, "api", 1).await.status, Status::Operational);
}

#[laravel::test(app = common::create)]
async fn some_targets_down_is_a_partial_outage(app: Application) {
    let _http = fake(&[("eu.shop.test/*", 503)]);

    let result = check(&app, "shop", 3).await;

    assert_eq!(result.status, Status::PartialOutage);
    assert_eq!((result.probes, result.probes_up), (2, 1));
    assert_eq!(
        result.message.as_deref(),
        Some("eu: Returned 503 Service Unavailable")
    );
}

#[laravel::test(app = common::create)]
async fn maintenance_overrides_the_checks_and_opens_no_incident(app: Application) {
    let _http = fake(&[("api.test/*", 503)]);
    let uptime = app.resolve::<Uptime>().await;
    let now = laravel::now().timestamp();
    let window = uptime
        .schedule_maintenance(NewMaintenance {
            title: "Database upgrade".into(),
            message: None,
            components: vec!["api".into()],
            starts_at: now,
            ends_at: now.checked_add(1.hours()).unwrap(),
        })
        .await
        .unwrap();

    let during = check(&app, "api", 3).await;
    assert_eq!(during.status, Status::UnderMaintenance);
    assert!(during.maintenance);
    assert_eq!(status(&app, "api").await, Status::UnderMaintenance);
    assert!(uptime.summary().await.unwrap().incidents.is_empty());

    // The checks kept counting underneath, so the outage shows once the window ends...
    uptime.cancel_maintenance(window.id).await.unwrap();
    let after = check(&app, "api", 1).await;
    assert_eq!(after.status, Status::MajorOutage);
    assert_eq!(uptime.summary().await.unwrap().incidents.len(), 1);
}

#[laravel::test(app = common::create)]
async fn a_component_without_probes_follows_its_incidents(app: Application) {
    let uptime = app.resolve::<Uptime>().await;
    assert_eq!(status(&app, "support").await, Status::Operational);

    uptime
        .open_incident(laravel_uptime::NewIncident {
            title: "Support replies are slow".into(),
            impact: Status::DegradedPerformance,
            components: vec!["support".into()],
            message: "We're short-staffed today.".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(status(&app, "support").await, Status::DegradedPerformance);
    assert_eq!(
        uptime.summary().await.unwrap().status,
        Status::DegradedPerformance
    );
    assert!(
        uptime
            .check_all()
            .await
            .unwrap()
            .iter()
            .all(|result| result.component != "support")
    );
}
