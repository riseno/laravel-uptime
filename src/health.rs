use std::time::Duration;

use async_trait::async_trait;
use laravel::time::ExactDuration;
use spatie_health::Status as Health;
use spatie_health::integration::{HealthFactory, blocking};

use crate::{Outcome, Probe};

/// Turns [spatie-laravel-health](https://crates.io/crates/spatie-laravel-health)'s latest stored
/// results into an outcome, so its checks, such as disk space or the queue, show on the page.
///
/// It reads what `health:check` stored last, and runs no check itself. `ok` and `skipped` are up,
/// `warning` is degraded, and `failed` and `crashed` are down, with the check's summary. Results
/// older than [`max_age`](Self::max_age), 10 minutes by default, are down, since `health:check`
/// has stopped.
///
/// ```no_run
/// use laravel_uptime::{Component, HealthProbe};
///
/// let database = Component::new("database", "Database").probe(HealthProbe::check("database"));
/// let app = Component::new("app", "Application").probe(HealthProbe::all());
/// # let _ = (database, app);
/// ```
#[derive(Debug, Clone)]
pub struct HealthProbe {
    check: Option<String>,
    max_age: Duration,
}

impl HealthProbe {
    /// A probe of the check with this name.
    pub fn check(name: impl Into<String>) -> Self {
        Self {
            check: Some(name.into()),
            max_age: Duration::from_secs(600),
        }
    }

    /// A probe of the worst of every check.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            check: None,
            max_age: Duration::from_secs(600),
        }
    }

    /// How old the latest results may be, 10 minutes by default.
    #[must_use]
    pub fn max_age(mut self, max_age: impl Into<ExactDuration>) -> Self {
        self.max_age = *max_age.into();
        self
    }
}

#[async_trait]
impl Probe for HealthProbe {
    async fn check(&self) -> laravel::Result<Outcome> {
        let factory = laravel::container::resolve::<HealthFactory>().await?;
        let factory = (*factory).clone();
        let Some(snapshot) = blocking(move || (factory.0)()?.latest()).await? else {
            return Ok(Outcome::down("spatie-laravel-health has no results yet"));
        };

        let now = u64::try_from(laravel::now().timestamp().as_second()).unwrap_or_default();
        let age = Duration::from_secs(now.saturating_sub(snapshot.finished_at));
        if age > self.max_age {
            return Ok(Outcome::down(format!(
                "The latest health results are {} old",
                ExactDuration::from(age)
            )));
        }

        let results: Vec<_> = snapshot
            .check_results
            .iter()
            .filter(|result| self.check.as_ref().is_none_or(|name| &result.name == name))
            .collect();
        if results.is_empty() {
            let name = self.check.as_deref().unwrap_or_default();
            return Ok(Outcome::down(format!(
                "There's no health check named `{name}`"
            )));
        }

        let worst = |statuses: &[Health]| {
            results
                .iter()
                .filter(|result| statuses.contains(&result.status))
                .map(|result| format!("{}: {}", result.label, result.summary()))
                .collect::<Vec<_>>()
        };
        let failed = worst(&[Health::Failed, Health::Crashed]);
        let warned = worst(&[Health::Warning]);
        Ok(if !failed.is_empty() {
            Outcome::down(failed.join("; "))
        } else if !warned.is_empty() {
            Outcome::degraded(warned.join("; "))
        } else {
            Outcome::up()
        })
    }
}
