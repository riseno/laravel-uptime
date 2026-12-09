//! Notifications of status changes and incident updates, to the configured subscribers, once per
//! cooldown.

mod common;

use laravel::notification::{self, Slack};
use laravel::testing::prelude::*;
use laravel_uptime::{
    IncidentUpdated, NewIncident, NewUpdate, Status, StatusChanged, Subscriber, Uptime,
};

use common::{check, fake};

fn subscribed() -> Application {
    common::configure()
        .with_envs([
            ("UPTIME_NOTIFY_MAIL", "ops@acme.test, oncall@acme.test"),
            ("UPTIME_NOTIFY_SLACK", "#ops"),
        ])
        .create()
}

fn mail(address: &str) -> Subscriber {
    Subscriber {
        mail: Some(address.into()),
        slack: None,
    }
}

fn slack() -> Subscriber {
    Subscriber {
        mail: None,
        slack: Some("#ops".into()),
    }
}

#[laravel::test(app = subscribed)]
async fn a_new_status_goes_to_every_subscriber(app: Application) {
    let notifications = notification::fake();
    let _http = fake(&[("api.test/*", 503)]);

    check(&app, "api", 2).await;
    notifications.assert_nothing_sent();
    check(&app, "api", 1).await;

    notifications.assert_sent_times::<StatusChanged>(3);
    notifications.assert_sent_to_where::<StatusChanged>(&mail("ops@acme.test"), |sent| {
        let changed = sent.notification();
        let email = sent.mail().unwrap();
        changed.from == Status::Operational
            && changed.to == Status::MajorOutage
            && email.subject() == "API: Major outage"
            && email
                .text()
                .unwrap()
                .contains("The last check said: Returned 503 Service Unavailable")
            && email.text().unwrap().contains("http://localhost/status")
    });
    notifications.assert_sent_to::<StatusChanged>(&mail("oncall@acme.test"));
    notifications.assert_sent_to_where::<StatusChanged>(&slack(), |sent| {
        sent.message::<Slack>()
            .is_some_and(|message| message.text().contains("API: Major outage"))
    });
}

#[laravel::test(app = subscribed)]
async fn a_cooldown_holds_back_flapping_and_then_sends_the_latest_status(app: Application) {
    let notifications = notification::fake();
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    // Recovered two minutes later, inside the ten-minute cooldown...
    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    assert_eq!(notifications.sent::<StatusChanged>().len(), 3);

    // Still down when the cooldown ends, so nothing changed since the last notification...
    app.travel(10.minutes());
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 1).await;
    }
    assert_eq!(notifications.sent::<StatusChanged>().len(), 3);

    // Recovered, and the cooldown is over: the change goes out at once...
    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }
    let sent = notifications.sent::<StatusChanged>();
    assert_eq!(sent.len(), 6);
    let last = sent.last().unwrap().notification();
    assert_eq!(
        (last.from, last.to),
        (Status::MajorOutage, Status::Operational)
    );
}

#[laravel::test(app = subscribed)]
async fn a_change_inside_the_cooldown_goes_out_with_the_first_check_after_it(app: Application) {
    let notifications = notification::fake();
    {
        let _http = fake(&[("api.test/*", 503)]);
        check(&app, "api", 3).await;
    }
    {
        let _http = fake(&[]);
        check(&app, "api", 2).await;
    }
    assert_eq!(notifications.sent::<StatusChanged>().len(), 3);

    app.travel(10.minutes());
    {
        let _http = fake(&[]);
        check(&app, "api", 1).await;
    }
    let sent = notifications.sent::<StatusChanged>();
    assert_eq!(sent.len(), 6);
    assert_eq!(sent[5].notification().to, Status::Operational);
}

#[laravel::test(app = subscribed)]
async fn incident_updates_by_hand_are_announced(app: Application) {
    let notifications = notification::fake();
    let uptime = app.resolve::<Uptime>().await;

    let incident = uptime
        .open_incident(NewIncident {
            title: "Payments are slow".into(),
            impact: Status::DegradedPerformance,
            components: vec!["api".into()],
            message: "We're looking into it.".into(),
            ..NewIncident::default()
        })
        .await
        .unwrap();
    uptime
        .update_incident(
            incident.id,
            NewUpdate {
                status: laravel_uptime::IncidentStatus::Resolved,
                message: "Payments are fast again.".into(),
                impact: None,
            },
        )
        .await
        .unwrap();

    notifications.assert_sent_times::<IncidentUpdated>(6);
    notifications.assert_sent_to_where::<IncidentUpdated>(&mail("ops@acme.test"), |sent| {
        sent.mail()
            .is_some_and(|email| email.subject() == "[Resolved] Payments are slow")
            && sent.notification().incident.updates[0].message == "Payments are fast again."
    });
}

#[laravel::test(app = common::create)]
async fn without_subscribers_only_the_events_go_out(app: Application) {
    let notifications = notification::fake();
    let events = laravel::event::fake();
    let _http = fake(&[("api.test/*", 503)]);

    check(&app, "api", 3).await;

    events.assert_dispatched_where::<StatusChanged>(|changed| {
        changed.component == "api" && changed.to == Status::MajorOutage
    });
    // The automatic incident is announced by the status change alone...
    events.assert_not_dispatched::<IncidentUpdated>();
    notifications.assert_nothing_sent();
}
