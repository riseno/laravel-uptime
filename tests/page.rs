//! The default page, and an application's overrides of it, its partials and its stylesheet, as
//! Laravel Rust's packages guide has an app override a package's views.

mod common;

use std::path::{Path, PathBuf};

use laravel::testing::prelude::*;
use laravel_uptime::{NewMaintenance, Uptime};

use common::{assert_snapshot, between, check, fake};

/// The page at a fixed time, after `api` failed three checks and `shop` passed one, with a
/// maintenance window tomorrow.
async fn render(app: &Application) -> String {
    app.travel_to(
        "2026-12-09T10:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(app, "api", 3).await;
        check(app, "shop", 1).await;
    }
    app.resolve::<Uptime>()
        .await
        .schedule_maintenance(NewMaintenance {
            title: "Database upgrade".into(),
            message: Some("Writes pause for a minute.".into()),
            components: vec!["shop".into()],
            starts_at: "2026-12-10T02:00:00Z".parse().unwrap(),
            ends_at: "2026-12-10T03:00:00Z".parse().unwrap(),
        })
        .await
        .unwrap();

    let response = app.get("/status").await;
    response.assert_ok().assert_view_is("uptime::page");
    response.text()
}

#[laravel::test(app = common::create)]
async fn the_default_page_renders_its_parts(app: Application) {
    let html = render(&app).await;

    assert_snapshot(
        "banner.html",
        between(&html, "<section class=\"uptime-banner\"", "</section>"),
    );
    assert_snapshot(
        "happening-now.html",
        between(
            &html,
            "<section class=\"uptime-section uptime-now\"",
            "</section>",
        ),
    );
    assert_snapshot(
        "component-head.html",
        between(
            &html,
            "<li class=\"uptime-component\" data-status=\"major_outage\"",
            "<ol class=\"uptime-days\"",
        ),
    );
    let bar = between(&html, "id=\"component-api\"", "</ol>");
    let today = &bar[bar.rfind("<li class=\"uptime-day\"").unwrap()..];
    assert_snapshot("uptime-day.html", today);
    assert_snapshot(
        "maintenance.html",
        between(
            &html,
            "<section class=\"uptime-section\" aria-labelledby=\"uptime-maintenance\"",
            "</section>",
        ),
    );

    assert_eq!(bar.matches("<li class=\"uptime-day\"").count(), 90);
    assert!(html.starts_with("<!DOCTYPE html>"), "{}", &html[..80]);
    assert!(html.contains("<html lang=\"en\" data-theme=\"auto\">"));
    assert!(html.contains("<title>Major outage · Acme status</title>"));
    assert!(html.contains("<h3 class=\"uptime-group__title\">Platform</h3>"));
    assert!(html.contains("<h3 class=\"uptime-component__name\">Support desk</h3>"));
    assert!(html.contains("href=\"http://localhost/vendor/uptime/uptime.css?id="));
    assert!(html.contains("No incidents in the last 14 days."));
    // What the probes said stays with the operators...
    assert!(!html.contains("Returned 503"));
}

#[laravel::test(app = common::create)]
async fn the_stylesheet_is_served_under_vendor(app: Application) {
    app.get("/vendor/uptime/uptime.css")
        .await
        .assert_ok()
        .assert_header("content-type", "text/css")
        .assert_see(".uptime-banner");
}

#[laravel::test]
async fn the_title_description_and_theme_come_from_the_environment() {
    let app = common::configure()
        .with_envs([
            ("UPTIME_TITLE", "Acme <Cloud>"),
            ("UPTIME_DESCRIPTION", "What's up, and what isn't."),
            ("UPTIME_THEME", "dark"),
        ])
        .create();

    app.get("/status")
        .await
        .assert_ok()
        .assert_see("data-theme=\"dark\"")
        .assert_see("<a href=\"http://localhost/status\">Acme &lt;Cloud&gt;</a>")
        .assert_see("What&#039;s up, and what isn&#039;t.")
        .assert_see("All 3 components we watch are working normally.");
}

#[laravel::test]
async fn an_unknown_theme_or_a_duplicate_slug_stops_the_app() {
    let theme = common::configure()
        .with_env("UPTIME_THEME", "sepia")
        .create()
        .boot()
        .await
        .expect_err("the theme is invalid")
        .to_string();
    assert!(theme.contains("`UPTIME_THEME` is `sepia`"), "{theme}");

    let twice = common::configure_with(
        common::provider().component(laravel_uptime::Component::new("api", "API again")),
    )
    .create()
    .boot()
    .await
    .expect_err("the slug is taken")
    .to_string();
    assert!(
        twice.contains("Two components have the slug `api`."),
        "{twice}"
    );
}

#[laravel::test]
async fn components_can_come_from_the_configuration() {
    let app = common::configure()
        .with_config(|config, _| {
            config
                .section_mut::<laravel_uptime::UptimeConfig>()
                .components
                .push(
                    laravel_uptime::Component::new("docs", "Docs").description("From the config."),
                );
        })
        .create();

    let uptime = app.resolve::<Uptime>().await;
    let slugs: Vec<&str> = uptime
        .components()
        .iter()
        .map(|component| component.slug())
        .collect();
    assert_eq!(slugs, ["docs", "api", "shop", "support"]);
    app.get("/status")
        .await
        .assert_ok()
        .assert_see("From the config.");
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn overriding_the_page() -> Application {
    common::configure()
        .for_testing(fixture("page-override"))
        .create()
}

#[laravel::test(app = overriding_the_page)]
async fn an_app_view_replaces_the_page(app: Application) {
    let html = render(&app).await;

    assert!(
        html.contains("<h1 class=\"acme-status\">Major outage</h1>"),
        "{html}"
    );
    assert!(
        html.contains("<li>API: Major outage, 0.00% over 90 days</li>"),
        "{html}"
    );
    assert!(!html.contains("uptime-banner"));
}

fn overriding_a_partial() -> Application {
    common::configure()
        .for_testing(fixture("partial-override"))
        .create()
}

#[laravel::test(app = overriding_a_partial)]
async fn an_app_view_replaces_one_partial_and_an_app_file_the_stylesheet(app: Application) {
    let html = render(&app).await;

    assert!(
        html.contains("<section class=\"acme-banner\" data-status=\"major_outage\">"),
        "{html}"
    );
    assert!(html.contains("<p>1 of 3 components affected</p>"));
    assert!(!html.contains("uptime-banner__heading"));
    // The rest of the page is the crate's...
    assert!(html.contains("<li class=\"uptime-component\""));

    app.get("/vendor/uptime/uptime.css")
        .await
        .assert_ok()
        .assert_see("--uptime-ground: rebeccapurple;");
}

/// An empty base path of the test's own, under the system's temporary directory.
fn scratch() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "laravel-uptime-publish-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[laravel::test]
async fn publishing_copies_the_views_and_the_stylesheet_into_the_app() {
    let base = scratch();
    let app = common::configure().for_testing(&base).create();
    let views = base.join("resources/views/vendor/uptime");
    let css = base.join("public/vendor/uptime/uptime.css");

    app.command("uptime:publish --views")
        .await
        .assert_successful();
    assert!(views.join("partials/uptime-bar.html").is_file());
    assert!(!css.exists());

    app.command("uptime:publish")
        .await
        .assert_successful()
        .assert_error_output_contains("Skipped");
    assert_eq!(
        std::fs::read_to_string(&css).unwrap(),
        std::fs::read_to_string(fixture("../../public/uptime.css")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(views.join("page.html")).unwrap(),
        std::fs::read_to_string(fixture("../../resources/views/page.html")).unwrap()
    );

    // A published view is the app's to edit, and the page renders it...
    std::fs::write(
        views.join("partials/banner.html"),
        "<p class=\"edited\">{{ status.heading }}</p>",
    )
    .unwrap();
    app.get("/status")
        .await
        .assert_ok()
        .assert_see("<p class=\"edited\">All systems operational</p>");

    app.command("uptime:publish --views --force")
        .await
        .assert_successful();
    assert_eq!(
        std::fs::read_to_string(views.join("partials/banner.html")).unwrap(),
        std::fs::read_to_string(fixture("../../resources/views/partials/banner.html")).unwrap()
    );

    std::fs::remove_dir_all(&base).unwrap();
}
