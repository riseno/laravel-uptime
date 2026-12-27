# laravel-uptime

Uptime monitoring and a public status page for [Laravel Rust](https://laravel.com/rust).

## Why

Watch your services from the app you already run, and show what you find on a page your users can read. The crate builds on the framework: the scheduler runs the probes, Laravel's HTTP client sends them, so `client::fake()` answers them in tests, the database keeps the history, and views you can override render the page. Statuses don't flap, outages open and resolve incidents, and status changes go out by mail and Slack.

## Requirements

Rust 1.99 or newer and `laravel-rust` 0.7.0. For `laravel-rust` 0.5, use laravel-uptime 0.4.x; for 0.4, use 0.3.x; for 0.3, use 0.2.x; for 0.2, use 0.1.x. The default `database` feature needs your app's database driver, such as `laravel-rust`'s `database-postgres`.

## Install

```toml
laravel-uptime = "0.5"
```

With the `spatie-health` feature, spatie-laravel-health accepts any `laravel-rust` from 0.3 up, so an older lockfile can keep `laravel-rust` 0.5.0 next to 0.7.0. If `Cargo.lock` still lists `laravel-rust` 0.5.0 after `cargo update -p laravel-rust`, run `cargo update -p laravel-rust@0.5.0 --precise 0.7.0`.

## At a glance

```rust
// src/app.rs: the provider, and what to watch.
providers.add(
    UptimeServiceProvider::new()
        .component(Component::new("website", "Website").http("https://example.com"))
        .component(
            Component::new("api", "API")
                .group("Platform")
                .every(30.seconds())
                .probe(HttpProbe::get("https://api.example.com/health").degraded_after(800.milliseconds())),
        )
        .component(Component::new("certificate", "Certificate").probe(TlsProbe::new("example.com")))
        .component(Component::new("database", "Database").probe(|| async {
            db::query!("SELECT 1").scalar::<i64>().await?; // an async closure is a probe too
            Ok(Outcome::up())
        })),
);

// Anywhere with Inject<Uptime>: check now, and read what the page shows.
let result = uptime.check("api").await?;
let summary = uptime.summary().await?;
```

```shell
your-app migrate   # the uptime_* tables; keep schedule:run in cron for the checks
your-app uptime:incident create "Payments are slow" -c payments --impact degraded -m "We're looking into it."
your-app uptime:incident resolve 7 -m "Payments are fast again."
your-app uptime:maintenance schedule "Database upgrade" --starts "2026-12-10 02:00" --for 2h -c api
```

The page is at `/status`, with `/status.json`, `/status/feed.atom` and `/status/badge.svg` beside it. Every public item, setting, route, command and table is in [docs/api.md](docs/api.md), and on [docs.rs](https://docs.rs/laravel-uptime).

## Contents

- [Setting up](#setting-up)
- [Defining components](#defining-components)
- [Choosing probes](#choosing-probes)
- [How status and uptime are decided](#how-status-and-uptime-are-decided)
- [Posting incidents](#posting-incidents)
- [Scheduling maintenance](#scheduling-maintenance)
- [The status page](#the-status-page)
- [Overriding the page](#overriding-the-page)
- [Moving or protecting the page](#moving-or-protecting-the-page)
- [JSON, feed and badges](#json-feed-and-badges)
- [Notifications](#notifications)
- [Storage](#storage)
- [Testing your app](#testing-your-app)
- [Trying it out](#trying-it-out)
- [Running a status page on its own](#running-a-status-page-on-its-own)
- [Limits](#limits)
- [Testing the crate](#testing-the-crate)

## Setting up

Register the provider in `src/app.rs` with your components, then run the migrations and the scheduler.

```rust
use laravel_uptime::{Component, TlsProbe, UptimeServiceProvider};

.with_providers(|providers| {
    providers.add(
        UptimeServiceProvider::new()
            .component(Component::new("website", "Website").http("https://example.com"))
            .component(Component::new("certificate", "Certificate").probe(TlsProbe::new("example.com"))),
    );
})
```

- `migrate` creates the `uptime_*` tables with your app's own.
- Keep `schedule:run` in cron, as Laravel's [scheduler](https://laravel.com/rust/docs/scheduling) asks, or run `schedule:work`. The provider schedules `uptime:check {slug}` for each component, which `schedule:list` shows, and `uptime:prune` daily.
- Each task runs `on_one_runner`, so with several servers running the scheduler, set `CACHE_STORE=database` (with Laravel's `laravel::cache::tables!()` migration) or Redis, as the scheduler's warning says.
- Open `/status`. `uptime:check` checks every component now, or one with `uptime:check api`, and prints what each check found.

## Defining components

A component is one thing the page reports on, such as a service, an API, a queue or a third party, checked by its probes at its own interval.

```rust
Component::new("search", "Search")
    .description("Full-text search across the docs.")
    .group("Docs")
    .order(2)
    .every(5.minutes())
    .timeout(20.seconds())
    .failures_before_outage(2)
    .successes_before_recovery(3)
    .http("https://search.example.com/health")
```

A component with several targets, such as one URL per region, is in a partial outage when some of them fail and a major outage when all of them do:

```rust
Component::new("shop", "Shop")
    .target("eu", HttpProbe::get("https://eu.shop.example.com/health"))
    .target("us", HttpProbe::get("https://us.shop.example.com/health"))
```

- The slug, in lowercase letters, digits, `-` and `_`, is for URLs and the API. The name and the description are for the page.
- Groups follow their first component. Components sort by `order`, then in the order you add them.
- A component without probes, such as a support desk, is never checked: its incidents and maintenance windows set its status.
- `every` is a minute by default. Under a minute, the scheduler repeats a task every 1, 2, 5, 10, 15, 20 or 30 seconds, so another interval rounds down to one of those. From a minute up it rounds down to whole minutes, and from an hour up to whole hours.
- Components can come from configuration too, listed before the provider's: push them onto `config.section_mut::<UptimeConfig>().components` in `with_config`.

## Choosing probes

A probe checks one target and says whether it's up, degraded or down. The crate has four, and anything else is a `Probe` of your own.

| Probe | Up | Degraded | Down |
| --- | --- | --- | --- |
| `HttpProbe::get(url)`, `::head`, `::new(method, url)` | An expected status, `2xx` unless `expect_status([200, 204])` or `expect_status(200..400)`, and the `expect_body("…")` text if set | Slower than `degraded_after(…)` | Another status, the text missing, a failed connection, or slower than `timeout(…)`, 10 seconds by default |
| `TlsProbe::new(host)`, `.port(8443)` | The certificate expires in `warn_days(…)` or more, 14 by default | It expires sooner | The handshake fails, as it does for an expired or untrusted certificate, or takes longer than `timeout(…)` |
| `TcpProbe::new("db.internal:5432")` | The port accepts the connection | Slower than `degraded_after(…)` | Refused, or slower than `timeout(…)`, 5 seconds by default |
| `HealthProbe::check("database")`, `HealthProbe::all()`, with the `spatie-health` feature | `ok` or `skipped` | `warning` | `failed` or `crashed`, no stored results, or results older than `max_age(…)`, 10 minutes by default |

- `HttpProbe` sends its requests through Laravel's HTTP client, so `header("authorization", "Bearer …")` reaches a private health endpoint, and `client::fake()` answers it in tests.
- `TlsProbe` trusts the system's roots and any you add with `trust(der)`, such as an internal CA's, and reads the expiry of the certificate the host sends first.
- `HealthProbe` reads the results that [spatie-laravel-health](https://crates.io/crates/spatie-laravel-health)'s `health:check` stored last, a check's or the worst of them, and runs no check itself.

For the database, Redis, a queue or another health crate such as [laravel-health](https://crates.io/crates/laravel-health), implement `Probe`, or pass an async closure. An error is down, with its message:

```rust
use async_trait::async_trait;
use laravel::db;
use laravel_uptime::{Outcome, Probe};

struct QueueDepth;

#[async_trait]
impl Probe for QueueDepth {
    async fn check(&self) -> laravel::Result<Outcome> {
        let waiting = db::query!("SELECT COUNT(*) FROM jobs").scalar::<i64>().await?.unwrap_or(0);
        Ok(match waiting {
            0..1000 => Outcome::up(),
            _ => Outcome::degraded(format!("{waiting} jobs are waiting")),
        })
    }
}

Component::new("queue", "Queue").probe(QueueDepth);
Component::new("database", "Database").probe(|| async {
    db::query!("SELECT 1").scalar::<i64>().await?;
    Ok(Outcome::up())
});
```

- A check runs a component's probes at once, and gives up on any after the component's `timeout`, 30 seconds by default.
- It measures each probe's latency with `laravel::now()`, unless the outcome carries one, so tests can move the clock instead of waiting.
- A probe's message is for operators: the CLI and the notifications show it, but the page, the JSON and the feed never do, since it may name internal hosts.

## How status and uptime are decided

The status follows the checks without flapping, and the uptime counts every probe. With the defaults, a component with one target falls into an outage after three failed checks in a row, and recovers after two passing ones:

| Check | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Verdict | up | down | up | down | down | down | up | up |
| Status | operational | operational | operational | operational | operational | major outage | major outage | operational |

- **Verdicts.** Each check is operational, degraded performance when a target is slow or warns, a partial outage when some targets are down, or a major outage when all are.
- **Worse.** The status gets worse once the last `UPTIME_FAILURES` checks, 3 by default, are all at least that bad. One failed check, or failures that alternate with passing ones, change nothing.
- **Better.** It gets better once the last `UPTIME_SUCCESSES` checks, 2 by default, are all better, to the worst of them.
- **Incidents and maintenance.** An open incident that names the component makes its status at least as bad as its impact. A maintenance window that covers it wins over everything; its checks keep counting underneath, so an outage that outlasts the window shows when it ends.
- **Overall.** The page's status is the worst component's status, or an open incident's impact.

Uptime counts probes, not minutes. Each check probes each of the component's targets once, and the uptime is the share of those probes that were up or degraded, outside maintenance. A check of three regions, one of them down, adds three probes and two passing ones.

- The 24-hour uptime adds up the stored checks of the last 24 hours. The 7, 30 and 90-day uptimes add up the daily rollups of the last 7, 30 or 90 days in UTC, today included.
- Percentages round down to two decimals, so 100% means no probe failed. A component without checks has none, shown as `—`.
- The uptime follows the checks, not the status: one failed check counts against it, though it doesn't change the status. Each component's uptime compares only its own checks, however often it's checked.

## Posting incidents

The crate opens incidents for outages by itself, and you post the others from the command line or the API.

```shell
your-app uptime:incident create "Payments are slow" --component payments --impact degraded -m "We're looking into it."
your-app uptime:incident update 7 --status identified -m "A card processor is timing out."
your-app uptime:incident update 7 --status monitoring --impact partial -m "Traffic moved to the US region."
your-app uptime:incident resolve 7 -m "Payments are fast again."
your-app uptime:incident list
```

```shell
curl -X POST https://example.com/status/api/incidents \
  -H "Authorization: Bearer $UPTIME_API_TOKEN" -H "Content-Type: application/json" \
  -d '{"title": "Payments are slow", "impact": "degraded_performance", "components": ["payments"], "message": "We are looking into it."}'
```

- When a component falls into a partial or major outage, the crate opens an incident, such as `API: major outage`, investigating, with that impact. It posts an update when the outage changes, and resolves the incident when the component recovers. Its updates say what happened in plain words, never the probe's message. Maintenance windows open none.
- The API exists when `UPTIME_API_TOKEN` is set, and takes it as a bearer token. Its [routes and bodies](docs/api.md#routes) cover incidents and maintenance windows.
- Impacts are the statuses' names: `operational` (no impact, the default), `degraded_performance`, `partial_outage` and `major_outage`. The commands take `none`, `degraded`, `partial` and `major`.
- An unknown component, or an empty title or message, is a `422`.

## Scheduling maintenance

A maintenance window puts the components it covers under maintenance, so their failing checks open no incident and don't count against their uptime.

```shell
your-app uptime:maintenance schedule "Database upgrade" --starts "2026-12-10 02:00" --for 2h -c api -m "Writes pause for a minute."
your-app uptime:maintenance list
your-app uptime:maintenance cancel 3
```

Times without an offset are UTC. Without `-c`, the window covers every component. The page lists the windows that are coming, and the running ones under **Happening now**. The API schedules and cancels them too.

## The status page

`GET /status` renders the overall status, what's happening now, the components by group with their uptimes and a bar a day for the last 90 days, scheduled maintenance, and the incidents of the last 14 days with their timelines.

![The default page in a light theme on a desktop: a red "Major outage" banner, an incident under Happening now, three components with 90 daily bars each, a scheduled maintenance window and a resolved incident's timeline](docs/screenshots/desktop-light.webp)

- It's server-rendered, with one stylesheet and no JavaScript. The screenshots come from the demo app with 90 days of synthetic history.
- Each component's line has its state in the margin, as a word and a shape as well as a colour, its four uptimes on the right, and its days as bars, pale green on days without trouble so the bad days stand out.
- When every component is operational, the banner is quiet: a hairline frame with a green lamp, "All systems operational", and how many components are watched.
- The dark theme follows the visitor's system, or `UPTIME_THEME=dark`. Every colour is a `light-dark()` pair, so the status inks keep their contrast on both grounds.
- On a phone, the margin moves above each line, and the bars keep the last 30 days, wide enough to tap.
- Hovering or tapping a day shows its date, its worst status and uptime, how many checks failed, and the incidents open that day. Screen readers read the same text from the list of days.

![The same page in a dark theme](docs/screenshots/desktop-dark.webp)

<img src="docs/screenshots/mobile-light.webp" alt="The page on a phone in a light theme: the banner, then each component with its uptimes above 30 daily bars" width="260"> <img src="docs/screenshots/mobile-dark.webp" alt="The page on a phone in a dark theme" width="260">

![A day's tooltip in the dark theme: Tue, Oct 13, 2026, major outage, 75% uptime, 3 failed checks](docs/screenshots/tooltip-dark.webp)

## Overriding the page

Replace any of the page's views, or only its stylesheet, from your app. For example, a banner with your own markup, in `resources/views/vendor/uptime/partials/banner.html`:

```html
<section class="acme-status acme-status--{{ status.key }}">
    <img src="/images/logo.svg" alt="Acme" width="32" height="32">
    <h2>{{ status.heading }}</h2>
    {% if status.affected %}
        <p>{{ status.affected }} of {{ status.total }} services affected. <a href="#uptime-now">What's happening</a></p>
    {% endif %}
</section>
```

Or the whole page in your app's own layout, in `resources/views/vendor/uptime/page.html`, reusing the crate's partials:

```html
{% extends "layouts.app" %}

{% block content %}
    <h1>{{ status.heading }}</h1>
    {% for group in groups %}
        {% for component in group.components %}
            <h2>{{ component.name }}: {{ component.label }}</h2>
            {% include "uptime::partials.uptime-bar" %}
        {% endfor %}
    {% endfor %}
    {% include "uptime::partials.incidents" %}
{% endblock %}
```

- The page follows [Laravel Rust's package views](https://laravel.com/rust/docs/packages#views): the crate embeds its views under the `uptime` namespace, and Laravel looks in your app's `resources/views/vendor/uptime/` first. A file there replaces the view with its path, and the crate's others still render around it.
- [The views](docs/api.md#views) and [the data they get](docs/api.md#view-data) are listed in docs/api.md. Every view gets the same data. Times are ISO 8601 in UTC, for the `date` filter, as in `{{ incident.created_at|date("%b %-d, %H:%M") }}`.
- A variable a view doesn't get is an error in MiniJinja, so test `{% if x is defined %}` in a partial you render elsewhere.
- `uptime:publish` copies the views and the stylesheet into your app to start from, `--views` or `--assets` only one kind, and `--force` replaces files already there. In debug mode Laravel reads your views on every render; outside it, it reads them once.
- The stylesheet is served as [a package asset](https://laravel.com/rust/docs/packages#assets) at `/vendor/uptime/uptime.css`, and a file at `public/vendor/uptime/uptime.css` replaces it.

To keep the crate's page and change its look, override the `--uptime-*` custom properties on `.uptime` from a stylesheet of your own, linked from an overridden `layout.html`'s `head` block:

```css
.uptime {
    --uptime-font: "Inter", system-ui, sans-serif;
    --uptime-ground: light-dark(#fbfaf7, #0d1117);
    --uptime-major: light-dark(#b42318, #f97066);
}
```

## Moving or protecting the page

The page sits at `UPTIME_PATH`, `/status` by default, with the JSON, the feed, the badges and the API under it, and you can put middleware in front of it, such as a check of your own for a private page:

```rust
use laravel::http::{Next, Request, Response, middleware};

#[middleware]
pub async fn staff_only(request: Request, next: Next) -> laravel::Result<Response> {
    if request.header("x-staff-token") != Some("…") {
        laravel::abort!(403);
    }
    Ok(next.run(request).await)
}

UptimeServiceProvider::new().middleware(staff_only)
```

- `UPTIME_PATH=/` makes the app a status page, with the JSON at `/status.json`. `UPTIME_TITLE` sets the title, `{APP_NAME} status` by default.
- The routes run outside the `web` and `api` groups, so they set no session cookie and a CDN can cache them.
- Call `middleware` again to add more. They run on the page, the JSON, the feed and the badges, not on the API, which has its token. Middleware that needs the session, such as `Authenticate`, finds none here.

## JSON, feed and badges

The same summary as the page, for scripts, feed readers and READMEs.

```json
{
  "page": { "title": "Acme status", "url": "https://acme.test/status", "updated_at": "2026-12-09T10:00:00Z" },
  "status": { "indicator": "operational", "description": "All systems operational" },
  "components": [
    {
      "slug": "api", "name": "API", "description": "The public REST API.", "group": "Platform",
      "status": "operational", "checked_at": "2026-12-09T09:59:30Z", "latency_ms": 84,
      "uptime": { "24h": 100.0, "7d": 99.98, "30d": 99.95, "90d": 99.97 }
    }
  ],
  "incidents": [],
  "maintenances": []
}
```

```markdown
![API status](https://acme.test/status/badge/api.svg)
```

- `GET /status.json` has the overall status, each component's status, last check, latency and uptimes, the open and recent incidents and the maintenance windows, cached publicly for 30 seconds.
- `GET /status/feed.atom` is an Atom feed of the incidents, each entry with its timeline. The page links it for feed readers.
- `GET /status/badge.svg` is a badge of the overall status, `status | operational`, and `GET /status/badge/{component}.svg` one of a component, with its name.

## Notifications

Status changes and incidents posted by hand go out by mail and Slack, and as events your app can listen to.

```rust
use laravel::event::Event;
use laravel::notification;
use laravel_uptime::StatusChanged;

.with_events(|events, _| {
    events.listen(async |changed: Event<StatusChanged>| -> laravel::Result<()> {
        let admins = User::admins().await?;
        notification::to(&admins).send(ComponentDown::from(&*changed)).await
    });
})
```

- A status change, as the page shows it, dispatches `StatusChanged`, and an incident opened or updated by hand dispatches `IncidentUpdated`. Their fields are in [docs/api.md](docs/api.md#events-and-notifications).
- The crate sends both as [notifications](https://laravel.com/rust/docs/notifications) by mail to each address in `UPTIME_NOTIFY_MAIL`, and on Slack to `UPTIME_NOTIFY_SLACK`, a channel for `SLACK_BOT_TOKEN` or an incoming webhook's URL. Mail and Slack use the framework's own settings.
- `UPTIME_NOTIFY_COOLDOWN`, 10 minutes by default, is the least time between two status notifications of a component. A change inside it waits for the first check after it, and goes out from the status the last notification announced, so flapping sends one notification and the latest status is always announced. The events carry the cooldown too.
- Automatic incidents don't dispatch `IncidentUpdated`: their status change says it.

## Storage

The `database` feature, on by default, keeps everything in the app's default database connection; without it, the store is `MemoryStore`, which keeps everything in the process until it stops. `schedule:run` is a process of its own, so with `MemoryStore`, run the checks in the server's process instead, from a [tick](https://laravel.com/rust/docs/tasks#ticks):

```rust
use laravel::container::Inject;
use laravel_uptime::Uptime;

.with_ticks(|ticks, _| {
    ticks
        .every(1.minutes(), async |uptime: Inject<Uptime>| uptime.check_all().await.map(drop))
        .name("uptime-checks")
        .when(|host| host.is_server());
})
```

- That checks every component each minute, whatever its interval.
- The `database` feature's migrations create [the `uptime_*` tables](docs/api.md#database-tables), and `migrate` runs them with the app's.
- `uptime:prune`, which the provider schedules daily, deletes the checks older than `UPTIME_RETENTION_DAYS`, 30 by default. The daily rollups stay, so the 90-day uptime and bars outlive the checks; keep at least a day so the 24-hour uptime has its checks.
- Any other store implements `Store`, and `UptimeServiceProvider::store(…)` picks it.

## Testing your app

Fake the HTTP probes with `client::fake()`, and run checks with `Uptime::check`, or `uptime:check`:

```rust
use laravel::http::client;
use laravel_uptime::{Status, Uptime};

#[laravel::test]
async fn the_api_goes_down_after_three_failed_checks(app: Application) {
    let _http = client::fake().with("api.example.com/*", 503);
    let uptime = app.resolve::<Uptime>().await;

    for _ in 0..3 {
        app.travel(1.minutes());
        uptime.check("api").await.unwrap();
    }

    app.get("/status.json").await.assert_json_path("status.indicator", "major_outage");
}
```

A probe measures latency with `laravel::now()`, so a fake that moves the clock, `move |_: &Request| { app.travel(2.seconds()); 200 }`, makes a slow answer without waiting.

## Trying it out

`examples/uptime-demo` is an app set up as this README says, with three components that check routes of the same app. CI builds it.

```shell
cp examples/uptime-demo/.env.example .env
cargo run --example uptime-demo -- migrate
cargo run --example uptime-demo -- demo:seed
cargo run --example uptime-demo -- serve
# In a second terminal, the checks every 10 seconds:
cargo run --example uptime-demo -- schedule:work
```

- `website` is always up, `search` answers in 1.2 seconds, over its 800ms threshold, and `payments` returns `503`.
- `demo:seed` fills their last 90 days with synthetic history, a resolved incident and a maintenance window tomorrow.
- Open http://127.0.0.1:8000/status. After three checks, Search is degraded, and Payments is in a major outage with an incident.

## Running a status page on its own

A status page should stay up when what it watches goes down, so it's best as an app of its own, on other hosting. Here is how status.atomesh.io would watch [packages.atomesh.io](https://packages.atomesh.io), the list of Laravel Rust packages, which runs as one Cloudflare Container that sleeps after 10 idle minutes and answers `/up` for health checks. It isn't deployed.

```rust
use laravel::time::ToSpan;
use laravel_uptime::{Component, HttpProbe, TlsProbe, UptimeServiceProvider};

providers.add(
    UptimeServiceProvider::new()
        .component(
            Component::new("site", "packages.atomesh.io")
                .description("The list of Laravel Rust packages.")
                .group("Packages")
                .every(5.minutes())
                // A cold container takes a few seconds to start...
                .probe(HttpProbe::get("https://packages.atomesh.io/up").degraded_after(3.seconds())),
        )
        .component(
            Component::new("listing", "Package listing")
                .description("The crates, as crates.io lists them.")
                .group("Packages")
                .every(5.minutes())
                .probe(HttpProbe::get("https://packages.atomesh.io/").expect_body("laravel-").degraded_after(3.seconds())),
        )
        .component(
            Component::new("certificate", "Certificate")
                .group("Packages")
                .every(1.hours())
                .probe(TlsProbe::new("packages.atomesh.io").warn_days(21)),
        )
        .component(
            Component::new("crates-io", "crates.io")
                .description("Where the listing comes from.")
                .group("Third parties")
                .every(15.minutes())
                .probe(
                    HttpProbe::get("https://crates.io/api/v1/crates/laravel-uptime")
                        .header("user-agent", "status.atomesh.io (ops@atomesh.io)")
                        .expect_status([200, 404]),
                ),
        ),
);
```

1. Make the app with `laravel new atomesh-status`, add `laravel-uptime` and `laravel-rust`'s `database-postgres` feature, and register the provider above in `src/app.rs`.
2. Set `UPTIME_PATH=/`, `UPTIME_TITLE="Atomesh status"`, `APP_URL=https://status.atomesh.io`, `DATABASE_URL` to a Postgres database outside Cloudflare, `UPTIME_NOTIFY_MAIL`, and `UPTIME_API_TOKEN` for posting incidents from CI.
3. Host it somewhere other than packages.atomesh.io's Cloudflare account, such as a small VM. Run `migrate` on deploy, the server, and `schedule:run` every minute from cron, or `schedule:work` as a second process.
4. Point `status.atomesh.io` at it, add `![status](https://status.atomesh.io/badge.svg)` to the packages' READMEs, and link the feed from packages.atomesh.io's footer.

Checking every 5 minutes keeps the container awake. Checking less often than every 10 minutes wakes a sleeping container at each check, which `degraded_after` then has to allow for.

## Limits

Not supported yet:

- Probes from several locations: every check runs where `schedule:run` does.
- Setting a component's status by hand without an incident, as in setting one to degraded from the API.
- Subscriptions for visitors: notifications go to the configured addresses and channel, or wherever your listeners send them.
- Incident and maintenance pages of their own, and a history beyond the incidents of the last `UPTIME_INCIDENT_DAYS`.
- Translations of the page's text, other than by overriding its views.
- Response time charts: the page shows uptime, and the JSON the last latency.
- Notifications when a maintenance window starts or ends, other than the status change they cause.

Out of scope: performance monitoring, such as slow requests, queries and latency percentiles, which [laravel-pulse](https://crates.io/crates/laravel-pulse), [laravel-rust-monitor](https://crates.io/crates/laravel-rust-monitor) and [monitor-for-laravel-rust](https://crates.io/crates/monitor-for-laravel-rust) do. laravel-uptime asks whether things answer, and how fast, from the outside.

## Testing the crate

```shell
cargo test                  # SQLite in memory, from the dev-dependencies
cargo test --all-features   # adds HealthProbe
UPDATE_SNAPSHOTS=1 cargo test --test page   # accepts a changed page
```

Nothing touches the network. The unit tests sit next to their code: the status rules, uptime percentages and bars, certificate expiry read from DER, the commands' times and impacts, the config's paths and redaction, badge widths, XML escaping and the lists of embedded views.

| Test | Covers |
| --- | --- |
| `tests/probes.rs` | The HTTP probe against `client::fake()`: statuses, bodies, headers, a failed connection, latency, and timeouts by moving the clock and against a listener that never answers. Then the TCP probe and probes of an app's own |
| `tests/tls.rs` | Certificates from a test CA on a local listener: far from expiry, close to it, expired, untrusted and misnamed |
| `tests/rules.rs` | Flapping, degraded, outages, recovery, per-component thresholds, partial outages and maintenance, through real checks |
| `tests/history.rs` | The uptime math over 24 hours, 7, 30 and 90 days |
| `tests/incidents.rs` | Automatic incidents, and the commands and the API |
| `tests/outputs.rs` | The JSON, the feed and the badges |
| `tests/page.rs` | The page's key HTML against snapshots, an app's override of the page, of a partial and of the stylesheet, and `uptime:publish` |
| `tests/notifications.rs`, `tests/schedule.rs`, `tests/prune.rs`, `tests/memory.rs` | The notifications and their cooldown, the scheduled tasks, pruning, and `MemoryStore` |
| `tests/health.rs` | `HealthProbe`, with the `spatie-health` feature |

## License

MIT. See [LICENSE](LICENSE).
