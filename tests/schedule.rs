//! The scheduler runs each component's checks at its own interval, and prunes daily.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::{Component, UptimeServiceProvider};
use serde_json::Value;

fn intervals() -> Application {
    common::configure_with(
        UptimeServiceProvider::new()
            .component(Component::new("minute", "Minute").http(common::API))
            .component(
                Component::new("thirty", "Thirty")
                    .every(30.seconds())
                    .http(common::API),
            )
            .component(
                Component::new("odd", "Odd")
                    .every(45.seconds())
                    .http(common::API),
            )
            .component(
                Component::new("five", "Five")
                    .every(5.minutes())
                    .http(common::API),
            )
            .component(
                Component::new("hours", "Hours")
                    .every(2.hours())
                    .http(common::API),
            )
            .component(Component::new("manual", "Manual")),
    )
    .create()
}

#[laravel::test(app = intervals)]
async fn each_component_is_checked_at_its_interval(app: Application) {
    let listed = app.command("schedule:list --json").await;
    listed.assert_successful();
    let tasks: Vec<Value> = serde_json::from_str(listed.output().trim()).unwrap();
    let task = |command: &str| {
        tasks
            .iter()
            .find(|task| task["command"] == command)
            .unwrap_or_else(|| panic!("no task `{command}` in {tasks:?}"))
            .clone()
    };

    assert_eq!(task("uptime:check minute")["expression"], "* * * * *");
    assert_eq!(task("uptime:check minute")["repeat_seconds"], Value::Null);
    assert_eq!(task("uptime:check thirty")["repeat_seconds"], 30);
    // Rounded down to what the scheduler repeats at...
    assert_eq!(task("uptime:check odd")["repeat_seconds"], 30);
    assert_eq!(task("uptime:check five")["expression"], "*/5 * * * *");
    assert_eq!(task("uptime:check hours")["expression"], "0 */2 * * *");
    assert_eq!(task("uptime:check minute")["on_one_server"], true);
    assert_eq!(task("uptime:prune")["expression"], "0 0 * * *");
    assert!(
        tasks
            .iter()
            .all(|task| task["command"] != "uptime:check manual")
    );
}

#[laravel::test(app = common::create)]
async fn uptime_check_runs_every_probed_component_now(app: Application) {
    let _http = common::fake(&[("api.test/*", 503)]);

    app.command("uptime:check")
        .await
        .assert_successful()
        .assert_output_contains("api")
        .assert_output_contains("Returned 503 Service Unavailable")
        .assert_output_contains("shop")
        .assert_output_missing("support");
    app.command("uptime:check shop")
        .await
        .assert_successful()
        .assert_output_missing("Returned 503");
    app.command("uptime:check nope").await.assert_failed();
    app.command("uptime:check support")
        .await
        .assert_failed()
        .assert_error_output_contains("`support` has no probes to check.");
}
