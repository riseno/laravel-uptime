//! `HealthProbe` turns spatie-laravel-health's latest stored results into outcomes.

mod common;

use std::sync::Arc;

use laravel::testing::prelude::*;
use laravel_uptime::{Component, HealthProbe, Probe, UptimeServiceProvider, Verdict};
use spatie_health::integration::HealthFactory;
use spatie_health::stores::ResultStore;
use spatie_health::{CheckResult, Health, Snapshot, Status};

/// A store whose latest snapshot finished `age` seconds before `now`.
struct Stored(Option<Snapshot>);

impl ResultStore for Stored {
    fn save(&mut self, _: &Snapshot) -> spatie_health::Result<()> {
        Ok(())
    }

    fn latest(&self) -> spatie_health::Result<Option<Snapshot>> {
        Ok(self.0.clone())
    }
}

fn result(name: &str, status: Status, summary: &str) -> CheckResult {
    CheckResult {
        name: name.into(),
        label: name.to_uppercase(),
        short_summary: summary.into(),
        status,
        ..CheckResult::make()
    }
}

fn with_health(age: u64, empty: bool) -> Application {
    common::configure_with(
        UptimeServiceProvider::new()
            .component(Component::new("app", "App").probe(HealthProbe::all())),
    )
    .with_services(move |app| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let finished_at = now.as_secs() - age;
        let snapshot = (!empty).then(|| Snapshot {
            finished_at,
            check_results: vec![
                result("database", Status::Ok, "Connected"),
                result("disk", Status::Warning, "91% used"),
                result("queue", Status::Failed, "1,204 jobs waiting"),
                result("schedule", Status::Skipped, ""),
            ],
        });
        app.instance(HealthFactory(Arc::new(move || {
            let mut health = Health::new();
            health.stores.push(Box::new(Stored(snapshot.clone())));
            Ok(health)
        })));
    })
    .create()
}

fn fresh() -> Application {
    with_health(30, false)
}

fn stale() -> Application {
    with_health(3600, false)
}

fn empty() -> Application {
    with_health(0, true)
}

#[laravel::test(app = fresh)]
async fn each_check_maps_to_an_outcome(_app: Application) {
    let check = |name: &str| HealthProbe::check(name);

    assert_eq!(
        check("database").check().await.unwrap().verdict,
        Verdict::Up
    );
    assert_eq!(
        check("schedule").check().await.unwrap().verdict,
        Verdict::Up
    );
    let disk = check("disk").check().await.unwrap();
    assert_eq!(disk.verdict, Verdict::Degraded);
    assert_eq!(disk.message.as_deref(), Some("DISK: 91% used"));
    let queue = check("queue").check().await.unwrap();
    assert_eq!(queue.verdict, Verdict::Down);
    assert_eq!(queue.message.as_deref(), Some("QUEUE: 1,204 jobs waiting"));
    let missing = check("cache").check().await.unwrap();
    assert_eq!(missing.verdict, Verdict::Down);
    assert_eq!(
        missing.message.as_deref(),
        Some("There's no health check named `cache`")
    );

    let all = HealthProbe::all().check().await.unwrap();
    assert_eq!(all.verdict, Verdict::Down);
}

#[laravel::test(app = stale)]
async fn stale_results_are_down(_app: Application) {
    let outcome = HealthProbe::check("database").check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(
        outcome.message.as_deref(),
        Some("The latest health results are 1h old")
    );
    let patient = HealthProbe::check("database").max_age(2.hours());
    assert_eq!(patient.check().await.unwrap().verdict, Verdict::Up);
}

#[laravel::test(app = empty)]
async fn no_results_yet_is_down(app: Application) {
    let outcome = HealthProbe::all().check().await.unwrap();
    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(
        outcome.message.as_deref(),
        Some("spatie-laravel-health has no results yet")
    );

    app.command("uptime:check app")
        .await
        .assert_successful()
        .assert_output_contains("spatie-laravel-health has no results yet");
}
