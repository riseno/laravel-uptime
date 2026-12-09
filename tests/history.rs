//! Uptime over 24 hours, 7, 30 and 90 days, from real checks rolled up by day.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::{NewMaintenance, Uptime, Uptimes};

use common::{check, fake};

async fn uptime_of(app: &Application, component: &str) -> Uptimes {
    let summary = app.resolve::<Uptime>().await.summary().await.unwrap();
    summary
        .components
        .iter()
        .find(|summary| summary.slug == component)
        .unwrap()
        .uptime
}

#[laravel::test(app = common::create)]
async fn uptime_counts_checks_not_minutes(app: Application) {
    app.travel_to(
        "2026-09-01T00:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );

    // 85 days ago: 4 checks, 1 down...
    {
        let _http = fake(&[]);
        check(&app, "api", 3).await;
    }
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 1).await;
    }
    // 20 days ago: 10 checks, 5 down, over a minute each, which an hour-long outage would be too...
    app.travel(65.days());
    {
        let _http = fake(&[]);
        check(&app, "api", 5).await;
    }
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 5).await;
    }
    // Today: 2 checks, both up...
    app.travel(20.days());
    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }

    let uptimes = uptime_of(&app, "api").await;
    assert_eq!(uptimes.day, Some(100.0));
    assert_eq!(uptimes.week, Some(100.0));
    // 7 of 12 checks...
    assert_eq!(uptimes.month, Some(58.33));
    // 10 of 16 checks...
    assert_eq!(uptimes.quarter, Some(62.5));
    assert_eq!(uptime_of(&app, "support").await, Uptimes::default());
}

#[laravel::test(app = common::create)]
async fn the_last_24_hours_roll_over_at_any_time_of_day(app: Application) {
    app.travel_to(
        "2026-12-09T08:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 1).await;
    }
    app.travel(23.hours());
    {
        let _http = fake(&[]);
        check(&app, "api", 1).await;
    }
    assert_eq!(uptime_of(&app, "api").await.day, Some(50.0));

    // A day and a minute after the failure, it's out of the last 24 hours, but not the week...
    app.travel(1.hours());
    let uptimes = uptime_of(&app, "api").await;
    assert_eq!(uptimes.day, Some(100.0));
    assert_eq!(uptimes.week, Some(50.0));
}

#[laravel::test(app = common::create)]
async fn a_partial_outage_counts_the_regions_that_answered(app: Application) {
    let _http = fake(&[("us.shop.test/*", 503)]);

    check(&app, "shop", 3).await;

    let uptimes = uptime_of(&app, "shop").await;
    assert_eq!(uptimes.day, Some(50.0));
    assert_eq!(uptimes.quarter, Some(50.0));
}

#[laravel::test(app = common::create)]
async fn checks_during_maintenance_dont_count(app: Application) {
    let uptime = app.resolve::<Uptime>().await;
    let _ok = fake(&[]);
    check(&app, "api", 2).await;
    drop(_ok);

    let now = laravel::now().timestamp();
    uptime
        .schedule_maintenance(NewMaintenance {
            title: "Upgrade".into(),
            message: None,
            components: Vec::new(),
            starts_at: now,
            ends_at: now.checked_add(1.hours()).unwrap(),
        })
        .await
        .unwrap();
    let _down = fake(&[("api.test/*", 503)]);
    check(&app, "api", 5).await;

    assert_eq!(uptime_of(&app, "api").await.day, Some(100.0));
    let summary = uptime.summary().await.unwrap();
    let today = summary.components[0].days.last().unwrap();
    assert_eq!(today.status, Some(laravel_uptime::Status::UnderMaintenance));
}

#[laravel::test(app = common::create)]
async fn each_day_keeps_its_worst_status_and_its_incidents(app: Application) {
    app.travel_to(
        "2026-12-01T12:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }
    app.travel(2.days());

    let summary = app.resolve::<Uptime>().await.summary().await.unwrap();
    let days = &summary.components[0].days;
    assert_eq!(days.len(), 90);
    let [.., outage, quiet, today] = days.as_slice() else {
        unreachable!()
    };
    assert_eq!(outage.date.to_string(), "2026-12-01");
    assert_eq!(outage.status, Some(laravel_uptime::Status::MajorOutage));
    assert_eq!(outage.uptime, Some(40.0));
    assert_eq!(outage.failed, 3);
    assert_eq!(outage.incidents, ["API: major outage"]);
    assert_eq!(quiet.status, None);
    assert_eq!(today.status, None);
}
