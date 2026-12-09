//! Pruning deletes old check results and keeps the daily rollups behind the uptimes.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::Uptime;

use common::{check, fake};

fn keeping_a_week() -> Application {
    common::configure()
        .with_env("UPTIME_RETENTION_DAYS", "7")
        .create()
}

#[laravel::test(app = keeping_a_week)]
async fn pruning_deletes_results_past_the_retention_and_keeps_the_days(app: Application) {
    let _http = fake(&[]);
    app.travel_to(
        "2026-11-01T12:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );
    check(&app, "api", 3).await;
    app.travel(10.days());
    check(&app, "api", 2).await;
    app.assert_database_count("uptime_checks", 5).await;

    app.command("uptime:prune")
        .await
        .assert_successful()
        .assert_error_output_contains("Pruned 3 check results older than 7 days.");

    app.assert_database_count("uptime_checks", 2).await;
    app.assert_database_count("uptime_days", 2).await;
    let summary = app.resolve::<Uptime>().await.summary().await.unwrap();
    let days = &summary.components[0].days;
    assert_eq!(days.iter().filter(|day| day.status.is_some()).count(), 2);

    app.command("uptime:prune")
        .await
        .assert_error_output_contains("Pruned 0 check results");
}
