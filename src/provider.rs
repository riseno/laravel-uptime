use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use laravel::config::{Config, Env};
use laravel::container::{Container, Inject, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoMiddleware, MiddlewareGroup};
use laravel::schedule::Task;

use crate::console::commands::{CheckCommand, IncidentCommand, MaintenanceCommand, PruneCommand};
use crate::console::publish::{ASSETS, PublishCommand, VIEWS};
use crate::{Component, IncidentUpdated, StatusChanged, Store, Uptime, UptimeConfig, notify};

/// Registers the components, the [`Uptime`] service, the page and its routes, the views and the
/// stylesheet, the commands, a scheduled check per component, the daily prune and the
/// notifications:
///
/// | Route | For |
/// | --- | --- |
/// | `GET {UPTIME_PATH}`, `/status` | The [status page](crate::page) |
/// | `GET {UPTIME_PATH}.json` | The [JSON summary](crate::api::summary), at `/status.json` when the page is at `/` |
/// | `GET {UPTIME_PATH}/feed.atom` | The [incidents feed](crate::feed) |
/// | `GET {UPTIME_PATH}/badge.svg`, `GET {UPTIME_PATH}/badge/{component}.svg` | The [badges](crate::badge) |
/// | `POST {UPTIME_PATH}/api/incidents`, `POST …/api/incidents/{id}/updates`, `POST …/api/maintenances`, `DELETE …/api/maintenances/{id}` | The [API](crate::api), with `UPTIME_API_TOKEN` |
/// | `GET /vendor/uptime/uptime.css` | The page's stylesheet |
///
/// The routes run outside the `web` and `api` groups, with the middleware you give
/// [`middleware`](Self::middleware). With the `database` feature, it registers the `uptime_*`
/// migrations too.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_uptime::{Component, UptimeServiceProvider};
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(
///         UptimeServiceProvider::new()
///             .component(Component::new("website", "Website").http("https://example.com"))
///             .component(Component::new("api", "API").http("https://api.example.com/health")),
///     );
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct UptimeServiceProvider {
    components: Vec<Component>,
    store: Option<Arc<dyn Store>>,
    middleware: MiddlewareGroup,
}

impl UptimeServiceProvider {
    /// A provider without components yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a component, after those the configuration adds to [`UptimeConfig::components`].
    #[must_use]
    pub fn component(mut self, component: Component) -> Self {
        self.components.push(component);
        self
    }

    /// Keep results, incidents and maintenance windows in this store, instead of the database,
    /// or memory without the `database` feature.
    #[must_use]
    pub fn store(mut self, store: impl Store) -> Self {
        self.store = Some(Arc::new(store));
        self
    }

    /// Run this middleware on the page, the JSON, the feed and the badges, such as a login for a
    /// private page. Call it again to add more.
    #[must_use]
    pub fn middleware(mut self, middleware: impl IntoMiddleware) -> Self {
        self.middleware = self.middleware.with(middleware);
        self
    }

    fn store_or_default(&self) -> Arc<dyn Store> {
        self.store.clone().unwrap_or_else(|| {
            #[cfg(feature = "database")]
            return Arc::new(crate::DatabaseStore);
            #[cfg(not(feature = "database"))]
            return Arc::new(crate::MemoryStore::default());
        })
    }
}

impl ServiceProvider for UptimeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        let config = app.config().section::<UptimeConfig>().clone();
        let components: Vec<Component> = config
            .components
            .iter()
            .chain(&self.components)
            .cloned()
            .collect();

        for component in components
            .iter()
            .filter(|component| !component.targets.is_empty())
        {
            let slug = component.slug.clone();
            let task = app
                .schedule()
                .call(move |uptime: Inject<Uptime>| {
                    let slug = slug.clone();
                    async move { uptime.check(&slug).await.map(drop) }
                })
                .name(format!("uptime:check {}", component.slug))
                .on_one_runner();
            every(task, component.interval);
        }
        app.schedule()
            .call(async |uptime: Inject<Uptime>| uptime.prune().await.map(drop))
            .name("uptime:prune")
            .daily()
            .on_one_runner();

        app.instance(Uptime::new(components, self.store_or_default()));
        app.views().namespace("uptime", VIEWS);
        app.routing().assets("uptime", ASSETS);
        app.commands()
            .add::<CheckCommand>()
            .add::<PruneCommand>()
            .add::<IncidentCommand>()
            .add::<MaintenanceCommand>()
            .add::<PublishCommand>();
        app.events()
            .listen(notify::send::<StatusChanged>)
            .listen(notify::send::<IncidentUpdated>);

        let middleware = self.middleware.clone();
        let api = config
            .api_token
            .as_deref()
            .is_some_and(|token| !token.is_empty());
        let (base, page, json) = (config.base(), config.page_path(), config.json_path());
        app.routing().routes(move |route| {
            route.middleware(middleware).group(|route| {
                route.get(&page, crate::page);
                route.get(&json, crate::api::summary);
                route.get(&format!("{base}/feed.atom"), crate::feed);
                route.get(&format!("{base}/badge.svg"), crate::badge::overall);
                route.get(&format!("{base}/badge/{{badge}}"), crate::badge::component);
            });
            if api {
                route
                    .prefix(&format!("{base}/api"))
                    .middleware(crate::api::authorize)
                    .group(|route| {
                        route.post("/incidents", crate::api::open_incident);
                        route.post("/incidents/{incident}/updates", crate::api::update_incident);
                        route.post("/maintenances", crate::api::schedule_maintenance);
                        route.delete(
                            "/maintenances/{maintenance}",
                            crate::api::cancel_maintenance,
                        );
                    });
            }
        });

        #[cfg(feature = "database")]
        app.migrations().add(crate::stores::database::migrations());
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<UptimeConfig>();
        if !["auto", "light", "dark"].contains(&config.theme.as_str()) {
            return Err(laravel::abort_with(
                500,
                format!(
                    "`UPTIME_THEME` is `{}`: it's auto, light or dark.",
                    config.theme
                ),
            ));
        }

        let uptime = app.resolve::<Uptime>().await?;
        let mut slugs = HashSet::new();
        for component in uptime.components() {
            if !component.valid_slug() {
                return Err(laravel::abort_with(
                    500,
                    format!(
                        "The component slug `{}` isn't valid: slugs are lowercase letters, digits, `-` and `_`.",
                        component.slug
                    ),
                ));
            }
            if !slugs.insert(component.slug.as_str()) {
                return Err(laravel::abort_with(
                    500,
                    format!("Two components have the slug `{}`.", component.slug),
                ));
            }
        }
        Ok(())
    }
}

/// Run the task at the scheduler frequency closest to `interval`, rounding down.
fn every(task: &mut Task, interval: Duration) {
    match interval.as_secs() {
        0..2 => task.every_second(),
        2..5 => task.every_two_seconds(),
        5..10 => task.every_five_seconds(),
        10..15 => task.every_ten_seconds(),
        15..20 => task.every_fifteen_seconds(),
        20..30 => task.every_twenty_seconds(),
        30..60 => task.every_thirty_seconds(),
        60..120 => task.every_minute(),
        seconds @ 120..3600 => task.cron(format!("*/{} * * * *", seconds / 60)),
        seconds => task.cron(format!("0 */{} * * *", (seconds / 3600).min(24))),
    };
}
