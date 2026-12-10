use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::join_all;
use laravel::time::{Timestamp, ToSpan};

use crate::history::{self, Uptimes};
use crate::models::component::Target;
use crate::probes::probe::elapsed;
use crate::stores::store::day_of;
use crate::{
    CheckResult, Component, ComponentState, Incident, IncidentStatus, IncidentUpdated, Maintenance,
    NewIncident, NewMaintenance, NewUpdate, Outcome, Status, StatusChanged, Store, UptimeConfig,
    Verdict, rules,
};

/// The components, their store, and what the page, the commands and the API do with them.
///
/// The provider registers one, so handlers take it as `Inject<Uptime>`, and code elsewhere
/// resolves it from the container.
#[derive(Clone)]
pub struct Uptime(Arc<Inner>);

struct Inner {
    components: Vec<Component>,
    store: Arc<dyn Store>,
}

/// The page's view of every component, its open and recent incidents, and the maintenance
/// windows that are running or coming.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Summary {
    /// The worst of the components' statuses and the open incidents' impacts.
    pub status: Status,
    /// The components, in the page's order.
    pub components: Vec<ComponentSummary>,
    /// The open incidents, and those resolved in the last `UPTIME_INCIDENT_DAYS`, newest first.
    pub incidents: Vec<Incident>,
    /// The maintenance windows that are running or coming, soonest first.
    pub maintenances: Vec<Maintenance>,
    /// When the summary was made.
    pub generated_at: Timestamp,
}

/// One component on the page.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComponentSummary {
    /// The slug.
    pub slug: String,
    /// The name.
    pub name: String,
    /// The line under the name.
    pub description: Option<String>,
    /// The heading it's listed under.
    pub group: Option<String>,
    /// Its status: maintenance first, then the worst of its checks and its open incidents.
    pub status: Status,
    /// When it was last checked.
    pub checked_at: Option<Timestamp>,
    /// How long its slowest target took then, in milliseconds.
    pub latency_ms: Option<i64>,
    /// Its uptime over the last 24 hours, 7, 30 and 90 days.
    pub uptime: Uptimes,
    /// Its last 90 days, oldest first, for the page's bars.
    #[serde(skip)]
    pub days: Vec<history::Bar>,
}

impl Uptime {
    pub(crate) fn new(mut components: Vec<Component>, store: Arc<dyn Store>) -> Self {
        components.sort_by_key(|component| component.order);
        Self(Arc::new(Inner { components, store }))
    }

    /// The components, in the page's order.
    #[must_use]
    pub fn components(&self) -> &[Component] {
        &self.0.components
    }

    /// The component with this slug.
    #[must_use]
    pub fn component(&self, slug: &str) -> Option<&Component> {
        self.0
            .components
            .iter()
            .find(|component| component.slug == slug)
    }

    /// Where results, incidents and maintenance windows are kept.
    #[must_use]
    pub fn store(&self) -> &dyn Store {
        &*self.0.store
    }

    fn find(&self, slug: &str) -> laravel::Result<&Component> {
        self.component(slug)
            .ok_or_else(|| laravel::abort_with(404, format!("There's no component `{slug}`.")))
    }

    /// Check a component now: run its probes, keep the result, follow the status rules, open or
    /// resolve its automatic incident, and announce a new status once the cooldown allows.
    ///
    /// The scheduler calls this at each component's interval, and `uptime:check` on demand.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when there's no such component, a `422` when it has no probes, and when
    /// the store fails. A failing probe is a result, not an error, and so is a failing listener of
    /// [`StatusChanged`], which is reported instead.
    pub async fn check(&self, slug: &str) -> laravel::Result<CheckResult> {
        let component = self.find(slug)?;
        if component.targets.is_empty() {
            return Err(laravel::abort_with(
                422,
                format!("`{slug}` has no probes to check."),
            ));
        }
        let config = laravel::config().section::<UptimeConfig>().clone();
        let store = self.store();

        let outcomes = probe(component).await;
        let now = laravel::now().timestamp();
        let verdict = rules::verdict(&outcomes);
        let mut state = store
            .state(slug)
            .await?
            .unwrap_or_else(|| ComponentState::new(slug));
        let failures = component.failures.unwrap_or(config.failures) as usize;
        let successes = component.successes.unwrap_or(config.successes) as usize;
        state.recent.push(verdict);
        let kept = failures.max(successes).max(1);
        state
            .recent
            .drain(..state.recent.len().saturating_sub(kept));
        let before = state.status;
        state.status = rules::next(before, &state.recent, failures, successes);
        if state.status != before {
            tracing::info!(component = slug, from = %before, to = %state.status, "Uptime status changed");
        }

        let maintenance = store
            .maintenances(now)
            .await?
            .iter()
            .any(|window| window.is_active(now) && window.covers(slug));
        if !maintenance {
            self.follow_incident(component, &mut state, now).await?;
        }
        let impacts: Vec<Status> = store
            .incidents(now)
            .await?
            .iter()
            .filter(|incident| incident.is_open() && incident.affects(slug))
            .map(|incident| incident.impact)
            .collect();
        let status = rules::effective(state.status, maintenance, impacts);

        let message = message(component, &outcomes);
        let latency_ms = outcomes
            .iter()
            .filter_map(|outcome| outcome.latency)
            .max()
            .map(|latency| i64::try_from(latency.as_millis()).unwrap_or(i64::MAX));
        let probes = outcomes.len() as i64;
        let result = CheckResult {
            component: slug.to_owned(),
            checked_at: now,
            verdict,
            status,
            probes,
            probes_up: probes
                - outcomes
                    .iter()
                    .filter(|outcome| outcome.verdict == Verdict::Down)
                    .count() as i64,
            latency_ms,
            message: message.clone(),
            maintenance,
        };
        store.record(&result).await?;

        state.checked_at = Some(now);
        state.latency_ms = latency_ms;
        state.message = message.clone();
        let cooled = state
            .notified_at
            .is_none_or(|at| since(now, at) >= *config.notify_cooldown);
        let changed = (status != state.notified && cooled).then(|| StatusChanged {
            component: slug.to_owned(),
            name: component.name.clone(),
            from: state.notified,
            to: status,
            message,
            at: now,
            url: page_url(&config),
        });
        if changed.is_some() {
            state.notified = status;
            state.notified_at = Some(now);
        }
        store.save_state(&state).await?;

        if let Some(changed) = changed
            && let Err(error) = laravel::event::dispatch(changed).await
        {
            laravel::report(error);
        }
        Ok(result)
    }

    /// Check every component that has probes, one after another, as `uptime:check` does.
    ///
    /// # Errors
    ///
    /// Fails when the store fails.
    pub async fn check_all(&self) -> laravel::Result<Vec<CheckResult>> {
        let mut results = Vec::new();
        for component in self
            .components()
            .iter()
            .filter(|component| !component.targets.is_empty())
        {
            results.push(self.check(&component.slug).await?);
        }
        Ok(results)
    }

    /// Open, update or resolve the component's automatic incident to match its status.
    async fn follow_incident(
        &self,
        component: &Component,
        state: &mut ComponentState,
        now: Timestamp,
    ) -> laravel::Result<()> {
        let store = self.store();
        let open = match state.incident_id {
            Some(id) => store.incident(id).await?.filter(Incident::is_open),
            None => None,
        };
        let label = state.status.label().to_lowercase();

        match open {
            None if state.status.is_outage() => {
                let incident = NewIncident {
                    title: format!("{}: {label}", component.name),
                    status: IncidentStatus::Investigating,
                    impact: state.status,
                    components: vec![component.slug.clone()],
                    message: format!(
                        "{} is failing its checks. We're looking into it.",
                        component.name
                    ),
                    automatic: true,
                };
                state.incident_id = Some(store.open_incident(&incident, now).await?.id);
            }
            None => state.incident_id = None,
            Some(incident) if !state.status.is_outage() => {
                let update = NewUpdate {
                    status: IncidentStatus::Resolved,
                    message: format!("{} has recovered.", component.name),
                    impact: None,
                };
                store.update_incident(incident.id, &update, now).await?;
                state.incident_id = None;
            }
            Some(incident) if incident.impact != state.status => {
                let update = NewUpdate {
                    status: incident.status,
                    message: format!("{} is now in a {label}.", component.name),
                    impact: Some(state.status),
                };
                store.update_incident(incident.id, &update, now).await?;
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// Every component's status and uptime, the open and recent incidents, and the maintenance
    /// windows that are running or coming.
    ///
    /// # Errors
    ///
    /// Fails when the store fails.
    pub async fn summary(&self) -> laravel::Result<Summary> {
        let config = laravel::config().section::<UptimeConfig>().clone();
        let store = self.store();
        let now = laravel::now().timestamp();
        let today = day_of(now);
        let first = today.saturating_sub((history::DAYS - 1).days());

        let states: BTreeMap<String, ComponentState> = store
            .states()
            .await?
            .into_iter()
            .map(|state| (state.component.clone(), state))
            .collect();
        let totals = store.totals_since(now.saturating_sub(24.hours())?).await?;
        let days = store.days_since(first).await?;
        let incidents = store
            .incidents(now.saturating_sub((i64::from(config.incident_days) * 24).hours())?)
            .await?;
        let maintenances = store.maintenances(now).await?;

        let components: Vec<ComponentSummary> = self
            .components()
            .iter()
            .map(|component| {
                let slug = component.slug.as_str();
                let state = states.get(slug);
                let maintenance = maintenances
                    .iter()
                    .any(|window| window.is_active(now) && window.covers(slug));
                let impacts = incidents
                    .iter()
                    .filter(|incident| incident.is_open() && incident.affects(slug))
                    .map(|incident| incident.impact);
                let checked = state.map_or(Status::Operational, |state| state.status);
                let own_days: Vec<_> = days.iter().filter(|day| day.component == slug).collect();

                ComponentSummary {
                    slug: slug.to_owned(),
                    name: component.name.clone(),
                    description: component.description.clone(),
                    group: component.group.clone(),
                    status: rules::effective(checked, maintenance, impacts),
                    checked_at: state.and_then(|state| state.checked_at),
                    latency_ms: state.and_then(|state| state.latency_ms),
                    uptime: history::uptimes(
                        totals.iter().find(|totals| totals.component == slug),
                        &own_days,
                        today,
                    ),
                    days: history::bars(&own_days, &incidents, slug, today),
                }
            })
            .collect();
        let status = components
            .iter()
            .map(|component| component.status)
            .chain(
                incidents
                    .iter()
                    .filter(|incident| incident.is_open())
                    .map(|incident| incident.impact),
            )
            .max()
            .unwrap_or_default();

        Ok(Summary {
            status,
            components,
            incidents,
            maintenances,
            generated_at: now,
        })
    }

    /// Open an incident by hand, and announce it.
    ///
    /// # Errors
    ///
    /// Fails with a `422` when the title or the message is empty or a component doesn't exist,
    /// and when the store fails.
    pub async fn open_incident(&self, mut incident: NewIncident) -> laravel::Result<Incident> {
        required(&incident.title, "title")?;
        required(&incident.message, "message")?;
        self.known(&incident.components)?;
        incident.automatic = false;

        let opened = self
            .store()
            .open_incident(&incident, laravel::now().timestamp())
            .await?;
        announce(&opened).await;
        Ok(opened)
    }

    /// Post an update on an incident, and announce it. Status `resolved` resolves it.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when there's no such incident, a `422` when the message is empty, and
    /// when the store fails.
    pub async fn update_incident(&self, id: i64, update: NewUpdate) -> laravel::Result<Incident> {
        required(&update.message, "message")?;
        let updated = self
            .store()
            .update_incident(id, &update, laravel::now().timestamp())
            .await?
            .ok_or_else(|| laravel::abort_with(404, format!("There's no incident {id}.")))?;
        announce(&updated).await;
        Ok(updated)
    }

    /// Schedule a maintenance window.
    ///
    /// # Errors
    ///
    /// Fails with a `422` when the title is empty, it ends before it starts, or a component
    /// doesn't exist, and when the store fails.
    pub async fn schedule_maintenance(
        &self,
        maintenance: NewMaintenance,
    ) -> laravel::Result<Maintenance> {
        required(&maintenance.title, "title")?;
        if maintenance.ends_at <= maintenance.starts_at {
            return Err(laravel::abort_with(
                422,
                "The maintenance must end after it starts.",
            ));
        }
        self.known(&maintenance.components)?;
        self.store().schedule_maintenance(&maintenance).await
    }

    /// Cancel a maintenance window.
    ///
    /// # Errors
    ///
    /// Fails with a `404` when there's no such window, and when the store fails.
    pub async fn cancel_maintenance(&self, id: i64) -> laravel::Result<()> {
        if self.store().cancel_maintenance(id).await? {
            Ok(())
        } else {
            Err(laravel::abort_with(
                404,
                format!("There's no maintenance {id}."),
            ))
        }
    }

    /// Delete the check results older than `UPTIME_RETENTION_DAYS`, and say how many there were.
    ///
    /// # Errors
    ///
    /// Fails when the store fails.
    pub async fn prune(&self) -> laravel::Result<u64> {
        let days = i64::from(
            laravel::config()
                .section::<UptimeConfig>()
                .retention_days
                .max(1),
        );
        let before = laravel::now()
            .timestamp()
            .saturating_sub((days * 24).hours())?;
        self.store().prune(before).await
    }

    fn known(&self, slugs: &[String]) -> laravel::Result<()> {
        match slugs.iter().find(|slug| self.component(slug).is_none()) {
            Some(slug) => Err(laravel::abort_with(
                422,
                format!("There's no component `{slug}`."),
            )),
            None => Ok(()),
        }
    }
}

/// Run every target's probe at once, each within the component's timeout.
async fn probe(component: &Component) -> Vec<Outcome> {
    join_all(
        component
            .targets
            .iter()
            .map(|target| run(target, component.timeout)),
    )
    .await
}

async fn run(target: &Target, timeout: Duration) -> Outcome {
    let started = laravel::now().timestamp();
    let outcome = match tokio::time::timeout(timeout, target.probe.check()).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => Outcome::down(error.to_string()),
        Err(_) => Outcome::down(format!(
            "Timed out after {}",
            laravel::time::ExactDuration::from(timeout)
        )),
    };
    match outcome.latency {
        Some(_) => outcome,
        None => outcome.with_latency(elapsed(started)),
    }
}

/// Why a check wasn't operational: its failing targets' messages, then its slow ones'.
fn message(component: &Component, outcomes: &[Outcome]) -> Option<String> {
    let named = component.targets.len() > 1;
    let messages: Vec<String> = [Verdict::Down, Verdict::Degraded]
        .into_iter()
        .flat_map(|verdict| {
            component
                .targets
                .iter()
                .zip(outcomes)
                .filter(move |(_, outcome)| outcome.verdict == verdict)
        })
        .filter_map(|(target, outcome)| {
            let message = outcome.message.as_deref()?;
            Some(if named {
                format!("{}: {message}", target.name)
            } else {
                message.to_owned()
            })
        })
        .collect();
    (!messages.is_empty()).then(|| messages.join("; "))
}

fn since(now: Timestamp, then: Timestamp) -> Duration {
    Duration::try_from(now.duration_since(then)).unwrap_or_default()
}

fn required(value: &str, field: &str) -> laravel::Result<()> {
    if value.trim().is_empty() {
        Err(laravel::abort_with(
            422,
            format!("The {field} is required."),
        ))
    } else {
        Ok(())
    }
}

/// The page's full URL.
pub(crate) fn page_url(config: &UptimeConfig) -> String {
    laravel::url::to(&config.page_path())
}

/// Dispatch [`IncidentUpdated`], and report a listener's failure rather than fail.
async fn announce(incident: &Incident) {
    let config = laravel::config().section::<UptimeConfig>().clone();
    let event = IncidentUpdated {
        incident: incident.clone(),
        url: page_url(&config),
    };
    if let Err(error) = laravel::event::dispatch(event).await {
        laravel::report(error);
    }
}
