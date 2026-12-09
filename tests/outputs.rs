//! The JSON, the Atom feed and the badges.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::{NewIncident, Status, Uptime};

use common::{check, fake};

#[laravel::test(app = common::create)]
async fn the_json_summarises_every_component(app: Application) {
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
        check(&app, "shop", 1).await;
    }

    let response = app.get("/status.json").await;
    response
        .assert_ok()
        .assert_header("content-type", "application/json")
        .assert_header("cache-control", "public, max-age=30")
        .assert_json_path("page.title", "Acme status")
        .assert_json_path("page.url", "http://localhost/status")
        .assert_json_path("status.indicator", "major_outage")
        .assert_json_path("status.description", "Major outage")
        .assert_json_count_at("components", 3)
        .assert_json_path("components.0.slug", "api")
        .assert_json_path("components.0.group", "Platform")
        .assert_json_path("components.0.status", "major_outage")
        .assert_json_path("components.0.uptime.24h", 0.0)
        .assert_json_path("components.1.status", "operational")
        .assert_json_path("components.1.uptime.90d", 100.0)
        .assert_json_path("components.2.slug", "support")
        .assert_json_path("components.2.checked_at", serde_json::Value::Null)
        .assert_json_path("components.2.uptime.30d", serde_json::Value::Null)
        .assert_json_path("incidents.0.title", "API: major outage")
        .assert_json_path("incidents.0.updates.0.status", "investigating")
        .assert_json_count_at("maintenances", 0);
    // What the probes said stays with the operators...
    response.assert_dont_see("Returned 503");
}

#[laravel::test(app = common::create)]
async fn the_feed_lists_incidents_as_atom_entries(app: Application) {
    let uptime = app.resolve::<Uptime>().await;
    let incident = uptime
        .open_incident(NewIncident {
            title: "Search & <filters> are slow".into(),
            impact: Status::DegradedPerformance,
            components: vec!["api".into()],
            message: "We're looking into it.".into(),
            ..NewIncident::default()
        })
        .await
        .unwrap();

    let response = app.get("/status/feed.atom").await;
    response
        .assert_ok()
        .assert_header("content-type", "application/atom+xml; charset=utf-8")
        .assert_see(r#"<feed xmlns="http://www.w3.org/2005/Atom">"#)
        .assert_see("<title>Acme status</title>")
        .assert_see("<id>http://localhost/status</id>")
        .assert_see(r#"<link rel="self" type="application/atom+xml" href="http://localhost/status/feed.atom"/>"#)
        .assert_see(&format!("<id>http://localhost/status#incident-{}</id>", incident.id))
        .assert_see("<title>Search &amp; &lt;filters&gt; are slow</title>")
        .assert_see("<summary>Investigating: Degraded performance</summary>")
        .assert_see("&lt;strong&gt;Investigating&lt;/strong&gt; We&amp;apos;re looking into it.");
    assert_eq!(response.text().matches("<entry>").count(), 1);
}

#[laravel::test(app = common::create)]
async fn badges_show_the_overall_and_each_components_status(app: Application) {
    app.get("/status/badge.svg")
        .await
        .assert_ok()
        .assert_header("content-type", "image/svg+xml")
        .assert_see(r#"aria-label="status: operational""#)
        .assert_see("#2f9e5b");

    {
        let _http = fake(&[("eu.shop.test/*", 503)]);
        check(&app, "shop", 3).await;
    }
    app.get("/status/badge/shop.svg")
        .await
        .assert_ok()
        .assert_see(r#"aria-label="Shop: partial outage""#)
        .assert_see("#dd6b20");
    app.get("/status/badge.svg")
        .await
        .assert_see("<title>status: partial outage</title>");
    app.get("/status/badge/api.svg")
        .await
        .assert_see(r#"aria-label="API: operational""#);

    app.get("/status/badge/nope.svg").await.assert_not_found();
    app.get("/status/badge/api.png").await.assert_not_found();
}

fn at_root() -> Application {
    common::configure().with_env("UPTIME_PATH", "/").create()
}

#[laravel::test(app = at_root)]
async fn the_routes_follow_the_page_path(app: Application) {
    app.get("/")
        .await
        .assert_ok()
        .assert_see("All 3 components we watch are working normally.");
    app.get("/status.json")
        .await
        .assert_ok()
        .assert_json_path("page.url", "http://localhost");
    app.get("/feed.atom").await.assert_ok();
    app.get("/badge.svg").await.assert_ok();
    app.get("/badge/api.svg").await.assert_ok();
    app.get("/status").await.assert_not_found();
}
