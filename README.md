# laravel-uptime

Uptime tracking and a status page for [Laravel Rust](https://laravel.com/rust): probes that the scheduler runs at each component's interval, status rules that don't flap, every check stored and rolled up into daily uptime, incidents that open on an outage and resolve on recovery, maintenance windows, notifications by mail and Slack, a JSON summary, an Atom feed, SVG badges, and a default status page that your app overrides with views of its own.

Requires Rust 1.99 or newer and `laravel-rust` 0.3.0:

```toml
laravel-uptime = "0.2"
```

For `laravel-rust` 0.2, use `laravel-uptime = "0.1"`.

Register the provider in `src/app.rs`, with your components:

```rust
use laravel::time::ToSpan;
use laravel_uptime::{Component, HttpProbe, TlsProbe, UptimeServiceProvider};

.with_providers(|providers| {
    providers.add(
        UptimeServiceProvider::new()
            .component(Component::new("website", "Website").http("https://example.com"))
            .component(
                Component::new("api", "API")
                    .description("The public REST API.")
                    .group("Platform")
                    .every(30.seconds())
                    .probe(HttpProbe::get("https://api.example.com/health").degraded_after(800.milliseconds())),
            )
            .component(Component::new("tls", "Certificate").group("Platform").probe(TlsProbe::new("example.com"))),
    );
})
```

Then run `migrate` for the `uptime_*` tables, keep `schedule:run` in cron as Laravel's [scheduler](https://laravel.com/rust/docs/scheduling) asks, and open `/status`.

## How it fits with the other monitoring crates

| Crate | What it does | With laravel-uptime |
| --- | --- | --- |
| [spatie-laravel-health](https://crates.io/crates/spatie-laravel-health) | Checks the app's own health: disk, database, queue, schedule | Its results are public (`Health::latest`, `Snapshot`, `CheckResult`), so the `spatie-health` feature's `HealthProbe` turns a check, or the worst of them, into a component's status |
| [laravel-health](https://crates.io/crates/laravel-health) | A port of spatie/laravel-health | Wrap its result in a [`Probe` of your own](#probes) |
| [laravel-pulse](https://crates.io/crates/laravel-pulse), [laravel-rust-monitor](https://crates.io/crates/laravel-rust-monitor), [monitor-for-laravel-rust](https://crates.io/crates/monitor-for-laravel-rust) | Performance: slow requests, queries, errors, latency percentiles | Out of scope. laravel-uptime asks whether things answer, and how fast, from the outside |

laravel-uptime reuses what the framework has: the scheduler runs the checks, Laravel's HTTP client sends the HTTP probes, so `client::fake()` answers them in tests, the database keeps the history, the views render the page with MiniJinja, the notifications send mail and Slack, and the events let your app react.

## Components

A component is a service, an API, a queue or a third party: a slug for URLs, a name and a description for the page, an optional group and an order. Groups follow their first component; components sort by `order`, then in the order you add them.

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

A component can come from configuration instead, in `src/app.rs`. They're listed before the provider's:

```rust
use laravel_uptime::{Component, UptimeConfig};

.with_config(|config, _| {
    config
        .section_mut::<UptimeConfig>()
        .components
        .push(Component::new("docs", "Docs").http("https://docs.example.com"));
})
```

A component with several targets, such as one URL per region, is in a partial outage when some of them fail and a major outage when all of them do:

```rust
Component::new("shop", "Shop")
    .target("eu", HttpProbe::get("https://eu.shop.example.com/health"))
    .target("us", HttpProbe::get("https://us.shop.example.com/health"))
```

A component without probes, such as a support desk, is never checked: its incidents and maintenance windows set its status.

### Intervals

The provider schedules one task per component, `uptime:check {slug}`, which `schedule:list` shows. Under a minute, the scheduler repeats a task every 1, 2, 5, 10, 15, 20 or 30 seconds, so another interval rounds down to one of those; from a minute up it rounds down to whole minutes, and from an hour up to whole hours. A minute's `schedule:run` keeps running for its sub-minute repeats. Each task runs `on_one_runner`, so with several servers running the scheduler, set `CACHE_STORE=database` (with Laravel's `laravel::cache::tables!()` migration) or Redis, as the scheduler's warning says. `uptime:check` checks every component now, or one with `uptime:check api`, and prints what each check found.

## Probes

| Probe | Up | Degraded | Down |
| --- | --- | --- | --- |
| `HttpProbe::get(url)`, `::head`, `::new(method, url)` | An expected status, `2xx` unless `expect_status([200, 204])` or `expect_status(200..400)`, and the `expect_body("…")` text if set | Slower than `degraded_after(…)` | Another status, the text missing, a failed connection, or slower than `timeout(…)`, 10 seconds by default |
| `TlsProbe::new(host)`, `.port(8443)` | The certificate expires in `warn_days(…)` or more, 14 by default | It expires sooner | The handshake fails, as it does for an expired or untrusted certificate, or it takes longer than `timeout(…)` |
| `TcpProbe::new("db.internal:5432")` | The port accepts the connection | Slower than `degraded_after(…)` | Refused, or slower than `timeout(…)`, 5 seconds by default |
| `HealthProbe::check("database")`, `HealthProbe::all()`, with the `spatie-health` feature | `ok` or `skipped` | `warning` | `failed` or `crashed`, no stored results, or results older than `max_age(…)`, 10 minutes by default |

`HttpProbe` sends its requests through Laravel's HTTP client, so `header("authorization", "Bearer …")` reaches a private health endpoint, and `client::fake()` answers it in your tests. `TlsProbe` trusts the system's roots and any you add with `trust(der)`, such as an internal CA's, and reads the expiry of the certificate the host sends first.

For the database, Redis or a queue, implement `Probe`, or pass an async closure. An error is down, with its message:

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
Component::new("db", "Database").probe(|| async {
    db::query!("SELECT 1").scalar::<i64>().await?;
    Ok(Outcome::up())
});
```

A check runs a component's probes at once, gives up on any after the component's `timeout`, 30 seconds by default, and measures each probe's latency with `laravel::now()` unless its outcome carries one, so tests can move the clock instead of waiting. A probe's message is for operators: the CLI and the notifications show it, but the page, the JSON and the feed never do, since it may name internal hosts.

## Status rules

Each check gives a verdict: operational, degraded performance when a target is slow or warns, a partial outage when some targets are down, a major outage when all are. The status follows the verdicts without flapping:

- It gets worse once the last `UPTIME_FAILURES` checks, 3 by default, are all at least that bad. One failed check, or failures that alternate with passing ones, change nothing.
- It gets better once the last `UPTIME_SUCCESSES` checks, 2 by default, are all better, to the worst of them.
- An open incident that names the component, with an impact, makes its status at least that bad.
- A maintenance window that covers it wins over everything: the component is under maintenance. Its checks keep counting underneath, so an outage that outlasts the window shows when it ends.

The page's overall status is the worst component's status, or an open incident's impact.

## Uptime

Uptime counts checks, not minutes. Each check probes each of its component's targets once, and the uptime is the share of those probes that were up or degraded, leaving out the checks during maintenance. A check of a component with three regions, one of them down, adds three probes and two passing ones, so a partial outage costs a third of that check.

- The 24-hour uptime adds up the stored checks of the last 24 hours, at any time of day.
- The 7, 30 and 90-day uptimes add up the daily rollups of the last 7, 30 or 90 days in UTC, today included.
- Percentages round down to two decimals, so 100% means no probe failed, and a component without checks has none, shown as `—`.

The uptime follows the checks, not the status: a single failed check counts against the uptime, though it doesn't change the status. A component checked every 10 seconds counts six times as many checks a minute as one checked every minute, but each component's uptime only compares its own checks.

## Incidents

When a component's status becomes a partial or major outage, the crate opens an incident, `API: major outage`, investigating, with that impact. It posts an update when the outage changes, and resolves it when the component recovers. Automatic incidents say what happened in plain words, never the probe's message. Maintenance windows open none.

People open the others, from the command line:

```shell
your-app uptime:incident create "Payments are slow" --component payments --impact degraded -m "We're looking into it."
your-app uptime:incident update 7 --status identified -m "A card processor is timing out."
your-app uptime:incident update 7 --status monitoring --impact partial -m "Traffic moved to the US region."
your-app uptime:incident resolve 7 -m "Payments are fast again."
your-app uptime:incident list
```

Or through the API, which the provider registers when `UPTIME_API_TOKEN` is set, and which takes it as a bearer token:

| Route | Body |
| --- | --- |
| `POST /status/api/incidents` | `{"title": "Payments are slow", "status": "investigating", "impact": "degraded_performance", "components": ["payments"], "message": "We're looking into it."}` |
| `POST /status/api/incidents/{id}/updates` | `{"status": "resolved", "message": "Payments are fast again.", "impact": "operational"}`, `impact` optional |
| `POST /status/api/maintenances` | `{"title": "Database upgrade", "message": "Writes pause.", "components": ["api"], "starts_at": "2026-12-10T02:00:00Z", "ends_at": "2026-12-10T03:00:00Z"}`, no components for all of them |
| `DELETE /status/api/maintenances/{id}` | |

```shell
curl -X POST https://example.com/status/api/incidents \
  -H "Authorization: Bearer $UPTIME_API_TOKEN" -H "Content-Type: application/json" \
  -d '{"title": "Payments are slow", "impact": "degraded_performance", "components": ["payments"], "message": "We are looking into it."}'
```

Impacts are the statuses' names: `operational` (no impact, the default), `degraded_performance`, `partial_outage` and `major_outage`. The commands take `none`, `degraded`, `partial` and `major`. An unknown component or an empty title or message is a `422`.

## Maintenance

```shell
your-app uptime:maintenance schedule "Database upgrade" --starts "2026-12-10 02:00" --for 2h -c api -m "Writes pause for a minute."
your-app uptime:maintenance list
your-app uptime:maintenance cancel 3
```

Times without an offset are UTC. The page lists the windows that are coming, and the ones running under **Happening now**.

## The status page

`GET /status` renders the `uptime::page` view: the overall status, what's happening now, the components by group with their uptime over 24 hours, 7, 30 and 90 days and a bar a day for the last 90 days, scheduled maintenance, and the incidents of the last 14 days with their timelines. It's server-rendered, with one stylesheet and no JavaScript.

![The default page in a light theme on a desktop: a red "Major outage" banner, an incident under Happening now, three components with 90 daily bars each, a scheduled maintenance window and a resolved incident's timeline](docs/screenshots/desktop-light.webp)

The screenshots come from the demo app with 90 days of synthetic history. Above, the page in a light theme at 1440 pixels: the banner is a red field because Payments is in a major outage, and the incident it opened sits under **Happening now** on a tint of its status. Each component's line has its state in the margin, a word and a shape as well as a colour, its four uptimes against the right edge, and its 90 days as bars, pale green on days without trouble so the bad days stand out.

![The same page in a dark theme](docs/screenshots/desktop-dark.webp)

The dark theme follows the visitor's system, or `UPTIME_THEME=dark`. Every colour is a `light-dark()` pair, so the status inks keep their contrast on both grounds.

<img src="docs/screenshots/mobile-light.webp" alt="The page on a phone in a light theme: the banner, then each component with its uptimes above 30 daily bars" width="260"> <img src="docs/screenshots/mobile-dark.webp" alt="The page on a phone in a dark theme" width="260">

On a phone the margin moves above each line, and the bars keep the last 30 days, wide enough to tap.

![A day's tooltip in the dark theme: Tue, Oct 13, 2026, major outage, 75% uptime, 3 failed checks](docs/screenshots/tooltip-dark.webp)

Hovering or tapping a day shows its date, its worst status and uptime, how many checks failed, and the incidents open that day. Screen readers read the same text from the list of days.

When every component is operational, the banner is quiet: a hairline frame with a green lamp, "All systems operational", and how many components are watched.

## Overriding the page

The page follows [Laravel Rust's package views](https://laravel.com/rust/docs/packages#views): the crate embeds its views under the `uptime` namespace, and Laravel looks in your app's `resources/views/vendor/uptime/` first. A file there with a view's path replaces that view, and the crate's others still render around it. The stylesheet is served as [a package asset](https://laravel.com/rust/docs/packages#assets) at `/vendor/uptime/uptime.css`, and a file at `public/vendor/uptime/uptime.css` replaces it.

| View | File to override | What it renders |
| --- | --- | --- |
| `uptime::layout` | `resources/views/vendor/uptime/layout.html` | The document: `<head>`, the stylesheet, the header and the footer, with `title`, `head`, `header`, `content` and `footer` blocks |
| `uptime::page` | `resources/views/vendor/uptime/page.html` | The page's content, extending the layout |
| `uptime::partials.banner` | `…/partials/banner.html` | The overall status |
| `uptime::partials.component` | `…/partials/component.html` | One component's line, with `component` |
| `uptime::partials.uptime-bar` | `…/partials/uptime-bar.html` | One component's 90 days and their tooltips, with `component` |
| `uptime::partials.incidents` | `…/partials/incidents.html` | The past incidents |
| `uptime::partials.incident` | `…/partials/incident.html` | One incident and its timeline, with `incident` |
| `uptime::partials.maintenance` | `…/partials/maintenance.html` | One maintenance window, with `maintenance` |

`uptime:publish` copies them all into your app to start from, `--views` or `--assets` only one kind, and `--force` replaces files already there. In debug mode Laravel reads your views on every render; outside it, it reads them once.

For example, a banner with your own markup, in `resources/views/vendor/uptime/partials/banner.html`:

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

Every view gets the same data. Times are ISO 8601 in UTC, for the `date` filter, as in `{{ incident.created_at|date("%b %-d, %H:%M") }}`:

| Name | Holds |
| --- | --- |
| `title`, `description`, `theme` | `UPTIME_TITLE` or `{APP_NAME} status`, `UPTIME_DESCRIPTION` or `none`, and `auto`, `light` or `dark` |
| `status` | `key` (`operational`, `under_maintenance`, `degraded_performance`, `partial_outage` or `major_outage`), `label`, `heading` ("All systems operational"), `affected` and `total` |
| `groups` | Each with `name` (or `none`) and `components`, each with `slug`, `name`, `description`, `status`, `label`, `checked_at`, `uptime` (`day`, `week`, `month` and `quarter`, as text such as `99.95%` or `—`) and `days` |
| `component.days` | 90, oldest first, each with `date`, `status` (or `none` without checks), `label`, `uptime`, `failed` and `incidents` (titles) |
| `incidents` | `active` and `recent` lists, and `days`. Each incident has `id`, `title`, `status`, `status_label`, `impact`, `impact_label`, `automatic`, `components` (names), `created_at`, `updated_at`, `resolved_at` and `updates`, newest first, each with `status`, `status_label`, `message` and `created_at` |
| `maintenances` | `active` and `upcoming` lists, each with `id`, `title`, `message`, `components` (names), `starts_at` and `ends_at` |
| `links` | The `page`, `json`, `feed` and `badge` URLs |
| `updated_at` | When the page was rendered |

A variable a view doesn't get is an error in MiniJinja, so test `{% if x is defined %}` in a partial you render elsewhere.

To keep the crate's page and change its look, override the `--uptime-*` custom properties on `.uptime` from a stylesheet of your own, linked from an overridden `layout.html`'s `head` block:

```css
.uptime {
    --uptime-font: "Inter", system-ui, sans-serif;
    --uptime-ground: light-dark(#fbfaf7, #0d1117);
    --uptime-major: light-dark(#b42318, #f97066);
}
```

The page sits at `UPTIME_PATH`, `/status` by default, and the JSON, the feed, the badges and the API under it; `/` makes the app a status page. Its title is `UPTIME_TITLE`. The routes run outside the `web` and `api` groups, so they set no session cookie and a CDN can cache them. Add middleware to them with the provider, such as a check of your own for a private page:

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

Call `middleware` again to add more. They run on the page, the JSON, the feed and the badges, not on the API, which has its token. Middleware that needs the session, such as `Authenticate`, finds none here.

## JSON, feed and badges

| Route | What it is |
| --- | --- |
| `GET /status.json` | The overall status, each component's status, last check, latency and uptimes, the open and recent incidents and the maintenance windows, cached publicly for 30 seconds. At `/status.json` too when the page is at `/` |
| `GET /status/feed.atom` | An Atom feed of the incidents, each entry with its timeline. The page links it for feed readers |
| `GET /status/badge.svg` | A badge of the overall status, `status \| operational` |
| `GET /status/badge/{component}.svg` | A badge of one component, with its name |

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

## Notifications

A status change, as the page shows it, dispatches `StatusChanged`, and an incident opened or updated by hand dispatches `IncidentUpdated`. The crate sends both as [notifications](https://laravel.com/rust/docs/notifications) by mail to each address in `UPTIME_NOTIFY_MAIL` and on Slack to `UPTIME_NOTIFY_SLACK`, a channel for `SLACK_BOT_TOKEN` or an incoming webhook's URL. Mail and Slack use the framework's own settings.

`UPTIME_NOTIFY_COOLDOWN`, 10 minutes by default, is the least time between two status notifications of a component. A change inside it waits for the first check after it, and goes out from the status the last notification announced, so flapping sends one notification and the latest status is always announced. Automatic incidents don't dispatch `IncidentUpdated`: their status change says it.

To notify anyone else, on any channel, listen to the events. They carry the cooldown already:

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

`StatusChanged` has the component's `component` (slug) and `name`, `from`, `to`, the check's `message`, `at` and the page's `url`. `IncidentUpdated` has the `incident`, its newest update first, and the `url`.

## Storage

The `database` feature, on by default, keeps everything in the app's default database connection, with these migrations, which `migrate` runs with the app's:

| Table | Holds |
| --- | --- |
| `uptime_checks` | Every check: when, the verdict, the status, the probes and passing probes, the slowest latency, the message, and whether maintenance covered it |
| `uptime_days` | A row per component and UTC day: probes, passing probes, and the checks that ended in each status |
| `uptime_states` | Each component's status, its recent verdicts, its last check and its last notification |
| `uptime_incidents`, `uptime_incident_updates` | Incidents and their timelines |
| `uptime_maintenances` | Maintenance windows |

`uptime:prune`, which the provider schedules daily, deletes the checks older than `UPTIME_RETENTION_DAYS`, 30 by default. The daily rollups stay, so the 90-day uptime and bars outlive the checks; keep at least a day so the 24-hour uptime has its checks. laravel-rust 0.3.0's `database` feature builds only with a driver, which your app enables, such as `database-postgres`.

Without the `database` feature, the store is `MemoryStore`, which keeps everything in the process until it stops. `schedule:run` is a process of its own, so run the checks in the server's process instead, from a [tick](https://laravel.com/rust/docs/tasks#ticks):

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

That checks every component each minute, whatever its interval. Any other store implements `Store`, and `UptimeServiceProvider::store(…)` picks it.

## Configuration

| Variable | Default | What it sets |
| --- | --- | --- |
| `UPTIME_PATH` | `/status` | Where the page is, with the JSON, the feed, the badges and the API under it |
| `UPTIME_TITLE` | `{APP_NAME} status` | The page's title |
| `UPTIME_DESCRIPTION` | *none* | A line under the title |
| `UPTIME_THEME` | `auto` | `auto` follows the visitor's system, `light` or `dark` forces one |
| `UPTIME_FAILURES` | `3` | Checks in a row before a status gets worse |
| `UPTIME_SUCCESSES` | `2` | Checks in a row before a status gets better |
| `UPTIME_RETENTION_DAYS` | `30` | How many days of checks `uptime:prune` keeps |
| `UPTIME_INCIDENT_DAYS` | `14` | How many days the page, the JSON and the feed list resolved incidents for |
| `UPTIME_API_TOKEN` | *none* | The API's bearer token. Without it, the API isn't registered |
| `UPTIME_NOTIFY_MAIL` | *none* | Addresses that get notifications, comma-separated |
| `UPTIME_NOTIFY_SLACK` | *none* | A Slack channel, or an incoming webhook's URL |
| `UPTIME_NOTIFY_COOLDOWN` | `10` | Minutes between two notifications of a component's status |

Set the fields of `UptimeConfig` in `with_config` to override the environment. An unknown theme, an invalid slug or two components with one slug stop the app from starting. The `Debug` output of `UptimeConfig` never includes the API token or a webhook URL.

## Dogfooding: status.atomesh.io

status.atomesh.io would be a Laravel Rust app that is only this status page, watching [packages.atomesh.io](https://packages.atomesh.io), the list of Laravel Rust packages, which runs as one Cloudflare Container that sleeps after 10 idle minutes and answers `/up` for health checks. This is how to run it; it isn't deployed.

1. Make a new app with `laravel new atomesh-status`, add `laravel-uptime` and `laravel-rust`'s `database-postgres` feature, and register the provider in `src/app.rs`:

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

2. Set `UPTIME_PATH=/`, `UPTIME_TITLE="Atomesh status"`, `APP_URL=https://status.atomesh.io`, `DATABASE_URL` to a Postgres database outside Cloudflare, `UPTIME_NOTIFY_MAIL`, and `UPTIME_API_TOKEN` for posting incidents from CI.
3. Host it somewhere other than packages.atomesh.io's Cloudflare account, such as a small VM, so an outage there doesn't take the status page with it. Run `migrate` on deploy, the server, and `schedule:run` every minute from cron, or `schedule:work` as a second process.
4. Point `status.atomesh.io` at it, add `![status](https://status.atomesh.io/badge.svg)` to the packages' READMEs, and link the feed from packages.atomesh.io's footer.

Checking every 5 minutes keeps the container awake; checking less often than every 10 minutes wakes a sleeping container at each check, which `degraded_after` then has to allow for.

## Trying it out

`examples/uptime-demo` is an app set up as this README says, with three components that check routes of the same app: `website` is always up, `search` answers in 1.2 seconds, over its 800ms threshold, and `payments` returns `503`. `demo:seed` fills their last 90 days with synthetic history, a resolved incident and a maintenance window tomorrow. CI builds it.

```shell
cp examples/uptime-demo/.env.example .env
cargo run --example uptime-demo -- migrate
cargo run --example uptime-demo -- demo:seed
cargo run --example uptime-demo -- serve
# In a second terminal, the checks every 10 seconds:
cargo run --example uptime-demo -- schedule:work
```

Then open http://127.0.0.1:8000/status. After three checks, Search is degraded, and Payments is in a major outage with an incident.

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

## Not supported yet

- Probes from several locations: every check runs where `schedule:run` does.
- Components set by hand without an incident, as in setting one to degraded from the API.
- Subscriptions for visitors: notifications go to the configured addresses and channel, or wherever your listeners send them.
- Incident and maintenance pages of their own, and a history beyond the incidents of the last `UPTIME_INCIDENT_DAYS`.
- Translations of the page's text, other than by overriding its views.
- Response time charts: the page shows uptime, and the JSON the last latency.
- Notifications when a maintenance window starts or ends, other than the status change they cause.

## Testing the crate

The unit tests sit next to the code they test: the status rules over sequences of verdicts, uptime percentages and their windows, the daily bars, certificate expiry read from DER, the API's times and impacts, the config's paths and redaction, the badges' widths, XML escaping, and the lists of embedded views. `tests/probes.rs` runs the HTTP probe against `client::fake()`, with statuses, bodies, headers, a failed connection, latency and a timeout made by moving the clock, and a real timeout against a local listener that never answers, then the TCP probe and probes of an app's own. `tests/tls.rs` serves certificates from a test CA on a local listener: far from expiry, close to it, expired, untrusted and misnamed. `tests/rules.rs` covers flapping, degraded, outages, recovery, per-component thresholds, partial outages and maintenance through real checks, `tests/history.rs` the uptime math over 24 hours, 7, 30 and 90 days, `tests/incidents.rs` automatic incidents and the commands and API, `tests/outputs.rs` the JSON, the feed and the badges, `tests/page.rs` the page's key HTML against snapshots, an app's override of the page, of one partial and of the stylesheet, and `uptime:publish`, `tests/notifications.rs` the notifications and their cooldown, `tests/schedule.rs` the scheduled tasks, `tests/prune.rs` pruning, `tests/memory.rs` `MemoryStore`, and `tests/health.rs`, with the `spatie-health` feature, `HealthProbe`. Nothing touches the network. `UPDATE_SNAPSHOTS=1 cargo test` accepts a changed page.

## License

MIT. See [LICENSE](LICENSE).
