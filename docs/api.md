# laravel-uptime reference

Every public item, with the configuration, routes, commands, views and tables. Items are at the crate root, as `laravel_uptime::Name`, except the route handlers in `laravel_uptime::api` and `laravel_uptime::badge`. [docs.rs](https://docs.rs/laravel-uptime) has the full docs, and the [README](../README.md) shows how to use them.

- [Configuration](#configuration)
- [The provider](#the-provider)
- [Components](#components)
- [Probes](#probes)
- [The `Uptime` service](#the-uptime-service)
- [Statuses](#statuses)
- [Incidents and maintenance](#incidents-and-maintenance)
- [Summaries](#summaries)
- [Stores](#stores)
- [Events and notifications](#events-and-notifications)
- [Routes](#routes)
- [Commands](#commands)
- [Views](#views)
- [View data](#view-data)
- [Database tables](#database-tables)
- [Errors](#errors)

## Configuration

`UptimeConfig` reads these. Set its fields in `with_config` to override the environment.

| Env var | Field | Default | What it sets |
| --- | --- | --- | --- |
| `UPTIME_PATH` | `path` | `/status` | Where the page is, with the JSON, the feed, the badges and the API under it. `/` puts the page at the root |
| `UPTIME_TITLE` | `title` | `{APP_NAME} status` | The page's title |
| `UPTIME_DESCRIPTION` | `description` | none | A line under the title |
| `UPTIME_THEME` | `theme` | `auto` | `auto` follows the visitor's system, `light` or `dark` forces one |
| `UPTIME_FAILURES` | `failures` | `3` | Checks in a row before a status gets worse |
| `UPTIME_SUCCESSES` | `successes` | `2` | Checks in a row before a status gets better |
| `UPTIME_RETENTION_DAYS` | `retention_days` | `30` | How many days of checks `uptime:prune` keeps |
| `UPTIME_INCIDENT_DAYS` | `incident_days` | `14` | How many days the page, the JSON and the feed list resolved incidents for |
| `UPTIME_API_TOKEN` | `api_token` | none | The API's bearer token. Without it, the API isn't registered |
| `UPTIME_NOTIFY_MAIL` | `notify_mail` | none | Addresses that get notifications, comma-separated |
| `UPTIME_NOTIFY_SLACK` | `notify_slack` | none | A Slack channel for `SLACK_BOT_TOKEN`, or an incoming webhook's URL |
| `UPTIME_NOTIFY_COOLDOWN` | `notify_cooldown` | `10` | Minutes between two notifications of a component's status |
| | `components` | empty | Components from configuration, listed before the provider's |

- An unknown theme, an invalid slug or two components with one slug stop the app from starting.
- The `Debug` output of `UptimeConfig` never includes the API token or a webhook URL.

| Feature | Adds |
| --- | --- |
| `database`, on by default | `DatabaseStore`, the default store, and the migrations of the `uptime_*` tables. laravel-rust 0.3.0's `database` builds only with a driver, which your app enables, such as `database-postgres` |
| `spatie-health` | `HealthProbe`, which reads [spatie-laravel-health](https://crates.io/crates/spatie-laravel-health) 0.1.7's results |

## The provider

`UptimeServiceProvider::new()`, then:

| Method | Does |
| --- | --- |
| `.component(Component)` | Adds a component, after those from configuration |
| `.store(impl Store)` | Keeps everything in this store instead of `DatabaseStore`, or `MemoryStore` without the `database` feature |
| `.middleware(impl IntoMiddleware)` | Runs on the page, the JSON, the feed and the badges, not the API. Call it again to add more |

It registers the `Uptime` service, the [routes](#routes) outside the `web` and `api` groups, the `uptime` view namespace and asset, the [commands](#commands), a scheduled `uptime:check {slug}` per component with probes and a daily `uptime:prune`, both `on_one_runner`, the listeners that send the [notifications](#events-and-notifications), and, with the `database` feature, the migrations.

## Components

`Component::new(slug, name)`, then:

| Method | Default | Sets |
| --- | --- | --- |
| `.description(text)` | none | The line under the name |
| `.group(name)` | none | The heading it's listed under. Groups follow their first component |
| `.order(i64)` | `0` | Where it's listed: lower first, then in the order added |
| `.every(interval)` | a minute | How often the scheduler checks it, rounded down to a frequency the scheduler has |
| `.timeout(duration)` | 30 seconds | How long a check waits for all its probes before counting the slow ones as down |
| `.probe(impl Probe)` | | Checks it with this probe, as a target named after the component |
| `.target(name, impl Probe)` | | Checks one of its targets, such as a region |
| `.http(url)` | | `.probe(HttpProbe::get(url))` |
| `.failures_before_outage(u32)` | `UPTIME_FAILURES` | Checks in a row before its status gets worse |
| `.successes_before_recovery(u32)` | `UPTIME_SUCCESSES` | Checks in a row before its status gets better |

`.slug()` and `.name()` read it back. Slugs are lowercase letters, digits, `-` and `_`.

## Probes

`Probe` is an async trait, `async fn check(&self) -> laravel::Result<Outcome>`, implemented for any `Fn() -> impl Future<Output = laravel::Result<Outcome>>`. An error counts as down, with its message.

| Probe | Constructors | Options |
| --- | --- | --- |
| `HttpProbe` | `get(url)`, `head(url)`, `new(Method, url)` | `header(name, value)`, `expect_status(statuses)` (any `2xx` by default), `expect_body(text)`, `timeout(…)` (10 seconds), `degraded_after(…)` |
| `TlsProbe` | `new(host)` | `port(u16)` (443), `warn_days(u32)` (14), `timeout(…)` (10 seconds), `trust(der)` |
| `TcpProbe` | `new("host:port")` | `timeout(…)` (5 seconds), `degraded_after(…)` |
| `HealthProbe`, with `spatie-health` | `check(name)`, `all()` | `max_age(…)` (10 minutes) |

`Outcome` has `verdict`, a `Verdict` (`Up`, `Degraded` or `Down`), a `message` for operators and a `latency`. Make one with `Outcome::up()`, `Outcome::degraded(message)` or `Outcome::down(message)`, and change it with `with_message(…)` and `with_latency(Duration)`. Without a latency, the check measures one with `laravel::now()`.

## The `Uptime` service

The provider registers one, so handlers take `Inject<Uptime>`.

| Method | Returns |
| --- | --- |
| `check(slug)` | A `CheckResult`, after running the component's probes, keeping the result, following the status rules, opening or resolving its automatic incident and announcing a new status once the cooldown allows |
| `check_all()` | A `CheckResult` per component with probes, one after another |
| `summary()` | The `Summary` the page, the JSON and the feed show |
| `open_incident(NewIncident)` | The `Incident`, opened and announced |
| `update_incident(id, NewUpdate)` | The `Incident`, updated and announced. Status `resolved` resolves it |
| `schedule_maintenance(NewMaintenance)` | The `Maintenance` window |
| `cancel_maintenance(id)` | `()` |
| `prune()` | How many check results older than `UPTIME_RETENTION_DAYS` it deleted |
| `components()`, `component(slug)`, `store()` | The components in the page's order, one of them, and the `Store` |

## Statuses

| `Status` | `as_str()`, in JSON, the database and CSS | Command name |
| --- | --- | --- |
| `Operational` (the default) | `operational` | `none` |
| `UnderMaintenance` | `under_maintenance` | |
| `DegradedPerformance` | `degraded_performance` | `degraded` |
| `PartialOutage` | `partial_outage` | `partial` |
| `MajorOutage` | `major_outage` | `major` |

They order from best to worst, so the worst of several is their `max`. `label()` is the name people read, as in `Partial outage`, and `Display` prints it. `is_outage()` is true for the two outages, which open an incident.

`IncidentStatus` is `Investigating` (the default), `Identified`, `Monitoring` or `Resolved`, as `investigating` and so on in JSON, with `as_str()` and `label()`.

## Incidents and maintenance

| Type | Fields |
| --- | --- |
| `Incident` | `id`, `title`, `status`, `impact` (a `Status`, `Operational` for none), `components` (slugs), `automatic`, `created_at`, `updated_at`, `resolved_at`, `updates` (newest first). `is_open()`, `affects(slug)` |
| `IncidentUpdate` | `id`, `status`, `message`, `created_at` |
| `NewIncident` | `title`, `status` (`investigating`), `impact` (`operational`), `components`, `message`. `automatic` is `false` from code and the API |
| `NewUpdate` | `status`, `message`, `impact` (`None` keeps it) |
| `Maintenance` | `id`, `title`, `message`, `components` (empty covers every component), `starts_at`, `ends_at`. `is_active(now)`, `covers(slug)` |
| `NewMaintenance` | `title`, `message`, `components`, `starts_at`, `ends_at` |

All of them serialize, and the `New*` types deserialize from the API's bodies.

## Summaries

| Type | Fields |
| --- | --- |
| `Summary` | `status` (the worst of the components' statuses and the open incidents' impacts), `components`, `incidents` (open, and resolved in the last `UPTIME_INCIDENT_DAYS`, newest first), `maintenances` (running or coming, soonest first), `generated_at` |
| `ComponentSummary` | `slug`, `name`, `description`, `group`, `status`, `checked_at`, `latency_ms`, `uptime`, `days` |
| `Uptimes` | `day`, `week`, `month`, `quarter`: the last 24 hours, 7, 30 and 90 days, as percentages with two decimals, or `None` without checks. `24h`, `7d`, `30d` and `90d` in JSON |
| `Bar` | One of the page's 90 days: `date`, `status` (the worst, or `None` without checks), `uptime`, `failed` (probes), `incidents` (titles) |

## Stores

`Store` is an async trait with the component states, check results, days, incidents and maintenance windows. `DatabaseStore` keeps them in the [`uptime_*` tables](#database-tables) on the default connection, and `MemoryStore` in the process. Pick another with `UptimeServiceProvider::store`.

| Type | Fields |
| --- | --- |
| `CheckResult` | `component`, `checked_at`, `verdict` (what the check alone said), `status` (after the rules), `probes`, `probes_up`, `latency_ms` (the slowest target), `message`, `maintenance` |
| `ComponentState` | `component`, `status` (before maintenance and incidents), `recent` (verdicts, oldest first), `checked_at`, `latency_ms`, `message`, `notified`, `notified_at`, `incident_id`. `ComponentState::new(slug)` |
| `Day` | `component`, `day` (UTC), `probes`, `probes_up`, and the checks that ended `operational`, `degraded`, `partial`, `major` and in `maintenance`. `Day::new(slug, date)`, `worst()` |
| `Totals` | `component`, `probes`, `probes_up`, over a window, outside maintenance |

## Events and notifications

| Event | Dispatched when | Fields |
| --- | --- | --- |
| `StatusChanged` | A component's status changes, as the page shows it, at most once per `UPTIME_NOTIFY_COOLDOWN` | `component` (slug), `name`, `from` (the status the last notification announced), `to`, `message` (for operators), `at`, `url` |
| `IncidentUpdated` | An incident is opened or updated by hand. Automatic incidents don't dispatch it | `incident`, with its newest update first, and `url` |

The provider listens to both and sends them as notifications to each `Subscriber::configured(&config)`: one per address in `UPTIME_NOTIFY_MAIL`, by mail, and one for `UPTIME_NOTIFY_SLACK`, on Slack. A `Subscriber` has `mail` and `slack`.

## Routes

`{UPTIME_PATH}` is `/status` by default.

| Route | Handler | Answers |
| --- | --- | --- |
| `GET {UPTIME_PATH}` | `page` | The status page, the `uptime::page` view |
| `GET {UPTIME_PATH}.json`, `/status.json` when the page is at `/` | `api::summary` | The [summary](#summaries) as JSON, cached publicly for 30 seconds |
| `GET {UPTIME_PATH}/feed.atom` | `feed` | An Atom feed of the open incidents and those resolved in the last `UPTIME_INCIDENT_DAYS` |
| `GET {UPTIME_PATH}/badge.svg` | `badge::overall` | A badge of the overall status |
| `GET {UPTIME_PATH}/badge/{component}.svg` | `badge::component` | A badge of one component, with its name |
| `GET /vendor/uptime/uptime.css` | | The page's stylesheet |

With `UPTIME_API_TOKEN` set, the API's routes sit under `{UPTIME_PATH}/api`, behind `api::authorize`, which wants the token as a bearer token:

| Route | Handler | Body | Answers |
| --- | --- | --- | --- |
| `POST …/api/incidents` | `api::open_incident` | A `NewIncident`: `{"title": "Payments are slow", "status": "investigating", "impact": "degraded_performance", "components": ["payments"], "message": "We're looking into it."}` | `201` and the incident |
| `POST …/api/incidents/{id}/updates` | `api::update_incident` | A `NewUpdate`: `{"status": "resolved", "message": "Payments are fast again.", "impact": "operational"}`, `impact` optional | The incident |
| `POST …/api/maintenances` | `api::schedule_maintenance` | A `NewMaintenance`: `{"title": "Database upgrade", "message": "Writes pause.", "components": ["api"], "starts_at": "2026-12-10T02:00:00Z", "ends_at": "2026-12-10T03:00:00Z"}`, no components for all of them | `201` and the window |
| `DELETE …/api/maintenances/{id}` | `api::cancel_maintenance` | | `204` |

## Commands

| Command | Does |
| --- | --- |
| `uptime:check [component]` | Checks every component with probes now, or one, and prints what each check found |
| `uptime:incident create <title> -m <message> [-c <component>…] [--impact none\|degraded\|partial\|major] [--status investigating\|identified\|monitoring]` | Opens an incident, with no impact and investigating by default |
| `uptime:incident update <id> -m <message> [--status …] [--impact …]` | Posts an update, `identified` by default |
| `uptime:incident resolve <id> [-m <message>]` | Resolves it, with "This incident has been resolved." by default |
| `uptime:incident list` | Lists the open incidents, and those resolved recently |
| `uptime:maintenance schedule <title> [--starts <time>] [--for <length>] [-c <component>…] [-m <message>]` | Schedules a window, from now and for `1h` by default, covering every component without `-c`. Times without an offset are UTC |
| `uptime:maintenance list`, `uptime:maintenance cancel <id>` | Lists the windows running or coming, and cancels one |
| `uptime:prune` | Deletes the checks older than `UPTIME_RETENTION_DAYS`. The daily rollups stay |
| `uptime:publish [--views] [--assets] [--force]` | Copies the views to `resources/views/vendor/uptime` and the stylesheet to `public/vendor/uptime`; `--force` replaces files already there |

`CheckCommand`, `IncidentCommand`, `MaintenanceCommand`, `PruneCommand` and `PublishCommand` are the types the provider registers.

## Views

A file in your app's `resources/views/vendor/uptime/` replaces the crate's view with its path, and a file at `public/vendor/uptime/uptime.css` replaces the stylesheet.

| View | File to override | What it renders |
| --- | --- | --- |
| `uptime::layout` | `layout.html` | The document: `<head>`, the stylesheet, the header and the footer, with `title`, `head`, `header`, `content` and `footer` blocks |
| `uptime::page` | `page.html` | The page's content, extending the layout |
| `uptime::partials.banner` | `partials/banner.html` | The overall status |
| `uptime::partials.component` | `partials/component.html` | One component's line, with `component` |
| `uptime::partials.uptime-bar` | `partials/uptime-bar.html` | One component's 90 days and their tooltips, with `component` |
| `uptime::partials.incidents` | `partials/incidents.html` | The past incidents |
| `uptime::partials.incident` | `partials/incident.html` | One incident and its timeline, with `incident` |
| `uptime::partials.maintenance` | `partials/maintenance.html` | One maintenance window, with `maintenance` |

The stylesheet's custom properties, on `.uptime`: `--uptime-font`, `--uptime-ground`, `--uptime-raised`, `--uptime-ink`, `--uptime-muted`, `--uptime-rule`, `--uptime-rule-strong`, `--uptime-operational`, `--uptime-maintenance`, `--uptime-degraded`, `--uptime-partial`, `--uptime-major`, `--uptime-none`, `--uptime-focus`, `--uptime-tip-ground`, `--uptime-tip-ink`, `--uptime-gap`, `--uptime-margin` and `--uptime-radius`.

## View data

Every view gets the same data. Times are ISO 8601 in UTC.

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

## Database tables

The `database` feature's migrations, which `migrate` runs with the app's:

| Table | Holds |
| --- | --- |
| `uptime_checks` | Every check: when, the verdict, the status, the probes and passing probes, the slowest latency, the message, and whether maintenance covered it. `uptime:prune` deletes the old ones |
| `uptime_days` | A row per component and UTC day: probes, passing probes, and the checks that ended in each status |
| `uptime_states` | Each component's status, its recent verdicts, its last check and its last notification |
| `uptime_incidents`, `uptime_incident_updates` | Incidents and their timelines |
| `uptime_maintenances` | Maintenance windows |

## Errors

The `Uptime` methods, and so the commands and the API, fail with these, and whenever the store fails. A failing probe is a result, not an error, and so is a failing listener of `StatusChanged`, which is reported instead.

| Status | When |
| --- | --- |
| `400` | An API request without a JSON body |
| `401` | An API request without `UPTIME_API_TOKEN` as its bearer token |
| `404` | `check` of an unknown component, or an update of an unknown incident, or a cancel of an unknown window |
| `422` | `check` of a component without probes; an incident with an empty title or message, or an unknown component; an update with an empty message; a window with an empty title, an end before its start, or an unknown component; an API body that doesn't fit |
| `500`, at startup | An unknown `UPTIME_THEME`, an invalid slug, or two components with one slug |
