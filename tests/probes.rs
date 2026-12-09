//! The probes, against `client::fake()` and local listeners: no network.

mod common;

use std::time::Duration;

use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::testing::prelude::*;
use laravel_uptime::{
    Component, HttpProbe, Outcome, Probe, TcpProbe, Uptime, UptimeServiceProvider, Verdict,
};
use tokio::net::TcpListener;

#[laravel::test(app = common::create)]
async fn an_expected_answer_is_up_with_its_latency(_app: Application) {
    let http = client::fake()
        .with("api.test/*", "ok")
        .prevent_stray_requests();

    let outcome = HttpProbe::get(common::API).check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Up);
    assert!(outcome.latency.is_some());
    http.assert_sent(|request| request.method() == Method::GET && request.url() == common::API);
}

#[laravel::test(app = common::create)]
async fn an_unexpected_status_is_down(_app: Application) {
    let _http = client::fake()
        .with("api.test/*", 503)
        .prevent_stray_requests();

    let outcome = HttpProbe::get(common::API).check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(
        outcome.message.as_deref(),
        Some("Returned 503 Service Unavailable")
    );
}

#[laravel::test(app = common::create)]
async fn the_expected_statuses_replace_any_2xx(_app: Application) {
    let _http = client::fake()
        .with("api.test/moved", 301)
        .with("api.test/created", 201)
        .prevent_stray_requests();

    let moved = HttpProbe::get("https://api.test/moved").expect_status(200..400);
    let created = HttpProbe::get("https://api.test/created").expect_status([200]);

    assert_eq!(moved.check().await.unwrap().verdict, Verdict::Up);
    let outcome = created.check().await.unwrap();
    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(outcome.message.as_deref(), Some("Returned 201 Created"));
}

#[laravel::test(app = common::create)]
async fn the_body_must_contain_the_expected_text(_app: Application) {
    let _http = client::fake()
        .with("api.test/*", r#"{"status":"degraded"}"#)
        .prevent_stray_requests();

    let ok = HttpProbe::get(common::API).expect_body(r#""status":"ok""#);
    let degraded = HttpProbe::get(common::API).expect_body("degraded");

    let outcome = ok.check().await.unwrap();
    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(
        outcome.message.as_deref(),
        Some(r#"The body doesn't contain `"status":"ok"`"#)
    );
    assert_eq!(degraded.check().await.unwrap().verdict, Verdict::Up);
}

#[laravel::test(app = common::create)]
async fn headers_and_methods_are_sent(_app: Application) {
    let http = client::fake()
        .with("api.test/*", 204)
        .prevent_stray_requests();

    HttpProbe::head(common::API)
        .header("authorization", "Bearer health")
        .check()
        .await
        .unwrap();

    http.assert_sent(|request| {
        request.method() == Method::HEAD && request.has_header("authorization", "Bearer health")
    });
}

#[laravel::test(app = common::create)]
async fn a_failed_connection_is_down(_app: Application) {
    let _http = client::fake()
        .with("api.test/*", client::failed_connection())
        .prevent_stray_requests();

    let outcome = HttpProbe::get(common::API).check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    assert!(outcome.message.unwrap().contains("api.test"));
}

#[laravel::test(app = common::create)]
async fn a_slow_answer_is_degraded(app: Application) {
    // The fake answers at once, so it moves the app's clock, which the probe measures with...
    app.freeze_time();
    let clock = app.clone();
    let _http = client::fake()
        .with("api.test/*", move |_: &Request| {
            clock.travel(1500.milliseconds());
            200
        })
        .prevent_stray_requests();

    let slow = HttpProbe::get(common::API).degraded_after(1.seconds());
    let outcome = slow.check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Degraded);
    assert_eq!(outcome.latency, Some(Duration::from_millis(1500)));
    assert_eq!(
        outcome.message.as_deref(),
        Some("Answered in 1500ms, over the 1000ms threshold")
    );
    let patient = HttpProbe::get(common::API).degraded_after(2.seconds());
    assert_eq!(patient.check().await.unwrap().verdict, Verdict::Up);
}

#[laravel::test(app = common::create)]
async fn an_answer_after_the_timeout_is_down(app: Application) {
    let clock = app.clone();
    let _http = client::fake()
        .with("api.test/*", move |_: &Request| {
            clock.travel(11.seconds());
            200
        })
        .prevent_stray_requests();

    let outcome = HttpProbe::get(common::API).check().await.unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(outcome.message.as_deref(), Some("Timed out after 10s"));
}

#[laravel::test(app = common::create)]
async fn a_server_that_never_answers_times_out(_app: Application) {
    // A local listener that accepts and then says nothing...
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let held = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            sockets.push(socket);
        }
    });
    let _http = client::fake().allow_stray_requests(["http://127.0.0.1:*"]);

    let outcome = HttpProbe::get(format!("http://{address}/health"))
        .timeout(200.milliseconds())
        .check()
        .await
        .unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    assert_eq!(outcome.message.as_deref(), Some("Timed out after 200ms"));
    held.abort();
}

#[laravel::test(app = common::create)]
async fn an_open_port_is_up_and_a_closed_one_down(_app: Application) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let open = listener.local_addr().unwrap();
    let closed = {
        let spare = TcpListener::bind("127.0.0.1:0").await.unwrap();
        spare.local_addr().unwrap()
    };

    assert_eq!(
        TcpProbe::new(open.to_string())
            .check()
            .await
            .unwrap()
            .verdict,
        Verdict::Up
    );
    let outcome = TcpProbe::new(closed.to_string()).check().await.unwrap();
    assert_eq!(outcome.verdict, Verdict::Down);
    assert!(
        outcome
            .message
            .unwrap()
            .starts_with(&format!("Couldn't connect to {closed}"))
    );
}

/// A probe of an app's own, as a queue depth check might be.
struct QueueDepth(usize);

#[async_trait::async_trait]
impl Probe for QueueDepth {
    async fn check(&self) -> laravel::Result<Outcome> {
        Ok(match self.0 {
            0..100 => Outcome::up(),
            100..1000 => Outcome::degraded(format!("{} jobs are waiting", self.0)),
            _ => Outcome::down(format!("{} jobs are waiting", self.0)),
        })
    }
}

fn custom() -> Application {
    common::configure_with(
        UptimeServiceProvider::new()
            .component(Component::new("queue", "Queue").probe(QueueDepth(250)))
            .component(Component::new("redis", "Redis").probe(|| async {
                Err::<Outcome, _>(laravel::abort_with(500, "Connection refused"))
            }))
            .component(
                Component::new("slow", "Slow")
                    .timeout(50.milliseconds())
                    .probe(|| async {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        Ok(Outcome::up())
                    }),
            ),
    )
    .create()
}

#[laravel::test(app = custom)]
async fn custom_probes_errors_and_hangs_have_outcomes(app: Application) {
    let uptime = app.resolve::<Uptime>().await;

    let queue = uptime.check("queue").await.unwrap();
    assert_eq!(queue.verdict, laravel_uptime::Status::DegradedPerformance);
    assert_eq!(queue.message.as_deref(), Some("250 jobs are waiting"));

    let redis = uptime.check("redis").await.unwrap();
    assert_eq!(redis.verdict, laravel_uptime::Status::MajorOutage);
    assert_eq!(redis.message.as_deref(), Some("Connection refused"));

    let slow = uptime.check("slow").await.unwrap();
    assert_eq!(slow.verdict, laravel_uptime::Status::MajorOutage);
    assert_eq!(slow.message.as_deref(), Some("Timed out after 50ms"));
}
