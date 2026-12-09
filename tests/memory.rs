//! `MemoryStore`, for apps without a database, keeps what `DatabaseStore` keeps.

mod common;

use laravel::testing::prelude::*;
use laravel_uptime::{IncidentStatus, MemoryStore, NewMaintenance, Status, Uptime};

use common::{check, fake};

fn in_memory() -> Application {
    common::configure_with(common::provider().store(MemoryStore::default())).create()
}

#[laravel::test(app = in_memory)]
async fn checks_incidents_maintenance_and_uptime_live_in_memory(app: Application) {
    let uptime = app.resolve::<Uptime>().await;
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    {
        let _http = fake(&[]);
        check(&app, "api", 1).await;
    }
    app.assert_database_empty("uptime_checks").await;

    let summary = uptime.summary().await.unwrap();
    assert_eq!(summary.status, Status::MajorOutage);
    assert_eq!(summary.components[0].uptime.day, Some(25.0));
    let [incident] = summary.incidents.try_into().unwrap();
    assert_eq!(incident.title, "API: major outage");

    {
        let _http = fake(&[]);
        check(&app, "api", 1).await;
    }
    let incident = uptime.store().incident(incident.id).await.unwrap().unwrap();
    assert_eq!(incident.status, IncidentStatus::Resolved);

    let now = laravel::now().timestamp();
    let window = uptime
        .schedule_maintenance(NewMaintenance {
            title: "Upgrade".into(),
            message: None,
            components: vec!["api".into()],
            starts_at: now,
            ends_at: now.checked_add(1.hours()).unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        uptime.summary().await.unwrap().components[0].status,
        Status::UnderMaintenance
    );
    uptime.cancel_maintenance(window.id).await.unwrap();

    app.travel(40.days());
    assert_eq!(uptime.prune().await.unwrap(), 5);
    assert_eq!(
        uptime.summary().await.unwrap().components[0].uptime.quarter,
        Some(40.0)
    );
}
