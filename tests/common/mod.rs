//! A test app with a component of each kind, on SQLite in memory, and helpers that check them
//! against `client::fake()`.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::path::Path;

use laravel::foundation::ApplicationBuilder;
use laravel::http::client::{self, HttpFake};
use laravel::testing::prelude::*;
use laravel_uptime::{CheckResult, Component, HttpProbe, Uptime, UptimeServiceProvider};

pub const API: &str = "https://api.test/health";
pub const EU: &str = "https://eu.shop.test/health";
pub const US: &str = "https://us.shop.test/health";

/// The components: `api` with one target, `shop` with two regions, and `support`, which nothing
/// probes, so incidents and maintenance alone set its status.
pub fn provider() -> UptimeServiceProvider {
    UptimeServiceProvider::new()
        .component(
            Component::new("api", "API")
                .description("The public API.")
                .group("Platform")
                .http(API),
        )
        .component(
            Component::new("shop", "Shop")
                .group("Platform")
                .target("eu", HttpProbe::get(EU))
                .target("us", HttpProbe::get(US)),
        )
        .component(Component::new("support", "Support desk").order(10))
}

pub fn configure() -> ApplicationBuilder {
    configure_with(provider())
}

pub fn configure_with(provider: UptimeServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", "sqlite::memory:"), ("APP_NAME", "Acme")])
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

/// Answer every probe: `api` and both regions with `200`, unless a pattern given first answers.
pub fn fake(overrides: &[(&str, u16)]) -> HttpFake {
    let mut http = client::fake();
    for (pattern, status) in overrides {
        http = http.with(pattern, *status);
    }
    http.with("*.test/*", 200).prevent_stray_requests()
}

/// Check `component` `times` times, a minute apart by the app's clock, and return the last
/// result.
pub async fn check(app: &Application, component: &str, times: usize) -> CheckResult {
    let uptime = app.resolve::<Uptime>().await;
    let mut last = None;
    for _ in 0..times {
        app.travel(1.minutes());
        last = Some(uptime.check(component).await.unwrap());
    }
    last.unwrap()
}

/// Compare `actual` with `tests/snapshots/{name}`, or write it there when it's missing or
/// `UPDATE_SNAPSHOTS` is set.
#[track_caller]
pub fn assert_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(name);
    let actual = normalize(actual);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap();
    assert!(
        expected == actual,
        "{} doesn't match; run with UPDATE_SNAPSHOTS=1 to accept the change.\n--- expected\n{expected}\n--- actual\n{actual}",
        path.display()
    );
}

/// The markup between `start` and the `end` that closes it, as in a section of the page.
pub fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html
        .find(start)
        .unwrap_or_else(|| panic!("no `{start}` in the page"));
    let to = html[from..]
        .find(end)
        .unwrap_or_else(|| panic!("no `{end}` after `{start}`"))
        + from
        + end.len();
    &html[from..to]
}

/// Markup with each line trimmed and blank lines dropped, so indentation changes don't count.
fn normalize(html: &str) -> String {
    let mut lines: Vec<&str> = html
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.push("");
    lines.join("\n")
}
