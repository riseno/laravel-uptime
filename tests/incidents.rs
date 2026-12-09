//! Incidents: opened and resolved by the checks, and by hand through the commands and the API.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::{IncidentStatus, Status, Uptime};
use serde_json::json;

use common::{check, fake};

async fn incidents(app: &Application) -> Vec<laravel_uptime::Incident> {
    app.resolve::<Uptime>()
        .await
        .summary()
        .await
        .unwrap()
        .incidents
}

#[laravel::test(app = common::create)]
async fn an_outage_opens_an_incident_and_recovery_resolves_it(app: Application) {
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 2).await;
        assert!(incidents(&app).await.is_empty());
        check(&app, "api", 1).await;
    }

    let [opened] = incidents(&app).await.try_into().unwrap();
    assert!(opened.automatic && opened.is_open());
    assert_eq!(opened.title, "API: major outage");
    assert_eq!(opened.impact, Status::MajorOutage);
    assert_eq!(opened.components, ["api"]);
    assert_eq!(
        opened.updates[0].message,
        "API is failing its checks. We're looking into it."
    );

    // A worse outage stays one incident, and a check that keeps failing adds nothing...
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    assert_eq!(incidents(&app).await[0].updates.len(), 1);

    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }
    let [resolved] = incidents(&app).await.try_into().unwrap();
    assert_eq!(resolved.id, opened.id);
    assert_eq!(resolved.status, IncidentStatus::Resolved);
    assert!(resolved.resolved_at.is_some());
    assert_eq!(resolved.updates[0].message, "API has recovered.");
    assert_eq!(resolved.updates.len(), 2);
}

#[laravel::test(app = common::create)]
async fn a_changing_outage_updates_its_incident(app: Application) {
    {
        let _http = fake(&[("eu.shop.test/*", 503)]);
        check(&app, "shop", 3).await;
    }
    {
        let _http = fake(&[("shop.test/*", 503)]);
        check(&app, "shop", 3).await;
    }

    let [incident] = incidents(&app).await.try_into().unwrap();
    assert_eq!(incident.title, "Shop: partial outage");
    assert_eq!(incident.impact, Status::MajorOutage);
    assert_eq!(incident.status, IncidentStatus::Investigating);
    assert_eq!(
        incident.updates[0].message,
        "Shop is now in a major outage."
    );
}

#[laravel::test(app = common::create)]
async fn the_commands_open_update_resolve_and_list_incidents(app: Application) {
    app.command(r#"uptime:incident create "Support replies are slow" --component support --impact degraded -m "We're short-staffed.""#)
        .await
        .assert_successful()
        .assert_error_output_contains("is investigating");

    let [incident] = incidents(&app).await.try_into().unwrap();
    assert!(!incident.automatic);
    assert_eq!(incident.impact, Status::DegradedPerformance);

    app.command_args([
        "uptime:incident",
        "update",
        &incident.id.to_string(),
        "--status",
        "monitoring",
        "--impact",
        "partial",
        "-m",
        "More people are on it.",
    ])
    .await
    .assert_successful();
    app.command("uptime:incident list")
        .await
        .assert_successful()
        .assert_output_contains("Support replies are slow")
        .assert_output_contains("Monitoring")
        .assert_output_contains("Partial outage");

    app.command(&format!("uptime:incident resolve {}", incident.id))
        .await
        .assert_successful()
        .assert_error_output_contains("is resolved");
    let [resolved] = incidents(&app).await.try_into().unwrap();
    assert_eq!(resolved.status, IncidentStatus::Resolved);
    assert_eq!(
        resolved.updates[0].message,
        "This incident has been resolved."
    );
    assert_eq!(resolved.updates.len(), 3);

    app.command("uptime:incident create Oops -m hi --component nope")
        .await
        .assert_failed();
    app.command("uptime:incident update 999 -m hi")
        .await
        .assert_failed();
}

#[laravel::test(app = common::create)]
async fn the_commands_schedule_list_and_cancel_maintenance(app: Application) {
    app.travel_to(
        "2026-12-09T12:00:00Z"
            .parse::<laravel::time::Timestamp>()
            .unwrap(),
    );

    app.command(r#"uptime:maintenance schedule "Database upgrade" --starts "2026-12-10 02:00" --for 90m -c api -m "Writes pause.""#)
        .await
        .assert_successful()
        .assert_error_output_contains("runs from 2026-12-10T02:00:00Z to 2026-12-10T03:30:00Z");
    app.command("uptime:maintenance list")
        .await
        .assert_successful()
        .assert_output_contains("Database upgrade");

    let window = app
        .resolve::<Uptime>()
        .await
        .summary()
        .await
        .unwrap()
        .maintenances
        .remove(0);
    assert_eq!(window.components, ["api"]);
    assert_eq!(window.message.as_deref(), Some("Writes pause."));

    app.command(&format!("uptime:maintenance cancel {}", window.id))
        .await
        .assert_successful();
    assert!(
        app.resolve::<Uptime>()
            .await
            .summary()
            .await
            .unwrap()
            .maintenances
            .is_empty()
    );
    app.command("uptime:maintenance schedule Later --starts tomorrow")
        .await
        .assert_failed();
}

fn with_api() -> Application {
    common::configure()
        .with_env("UPTIME_API_TOKEN", "secret-token")
        .create()
}

#[laravel::test(app = with_api)]
async fn the_api_needs_the_token(app: Application) {
    let body = json!({ "title": "Slow", "message": "Looking." });

    app.post("/status/api/incidents")
        .json(body.clone())
        .await
        .assert_status(401);
    app.post("/status/api/incidents")
        .header("authorization", "Bearer wrong")
        .json(body)
        .await
        .assert_status(401);
}

#[laravel::test(app = common::create)]
async fn the_api_is_off_without_a_token(app: Application) {
    app.post("/status/api/incidents")
        .header("authorization", "Bearer ")
        .json(json!({ "title": "Slow", "message": "Looking." }))
        .await
        .assert_not_found();
}

#[laravel::test(app = with_api)]
async fn the_api_opens_updates_and_resolves_incidents(app: Application) {
    let created = app
        .post("/status/api/incidents")
        .header("authorization", "Bearer secret-token")
        .json(json!({
            "title": "Payments are slow",
            "impact": "degraded_performance",
            "components": ["api"],
            "message": "We're looking into it.",
        }))
        .await;
    created
        .assert_status(201)
        .assert_json_path("title", "Payments are slow")
        .assert_json_path("status", "investigating")
        .assert_json_path("automatic", false);
    let id = created.json()["id"].as_i64().unwrap();

    app.post(format!("/status/api/incidents/{id}/updates"))
        .header("authorization", "Bearer secret-token")
        .json(json!({ "status": "resolved", "message": "Fixed." }))
        .await
        .assert_ok()
        .assert_json_path("status", "resolved")
        .assert_json_path("updates.0.message", "Fixed.");

    let token = ("authorization", "Bearer secret-token");
    app.post("/status/api/incidents")
        .header(token.0, token.1)
        .json(json!({ "title": "Nope", "message": "x", "components": ["nope"] }))
        .await
        .assert_status(422);
    app.post("/status/api/incidents")
        .header(token.0, token.1)
        .json(json!({ "title": "", "message": "x" }))
        .await
        .assert_status(422);
    app.post("/status/api/incidents/999/updates")
        .header(token.0, token.1)
        .json(json!({ "message": "x" }))
        .await
        .assert_not_found();
}

#[laravel::test(app = with_api)]
async fn the_api_schedules_and_cancels_maintenance(app: Application) {
    let token = ("authorization", "Bearer secret-token");
    let created = app
        .post("/status/api/maintenances")
        .header(token.0, token.1)
        .json(json!({
            "title": "Database upgrade",
            "components": ["api"],
            "starts_at": "2030-01-01T02:00:00Z",
            "ends_at": "2030-01-01T03:00:00Z",
        }))
        .await;
    created
        .assert_status(201)
        .assert_json_path("title", "Database upgrade");
    let id = created.json()["id"].as_i64().unwrap();

    app.post("/status/api/maintenances")
        .header(token.0, token.1)
        .json(json!({
            "title": "Backwards",
            "starts_at": "2030-01-01T03:00:00Z",
            "ends_at": "2030-01-01T02:00:00Z",
        }))
        .await
        .assert_status(422);

    app.delete(format!("/status/api/maintenances/{id}"))
        .header(token.0, token.1)
        .await
        .assert_no_content();
    app.delete(format!("/status/api/maintenances/{id}"))
        .header(token.0, token.1)
        .await
        .assert_not_found();
}
