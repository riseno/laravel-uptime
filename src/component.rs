use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use laravel::time::ExactDuration;

use crate::{HttpProbe, Probe};

/// One thing the status page reports on: a service, an API, a queue or a third party.
///
/// A component has a slug for URLs and the API, a name and a description for the page, an
/// optional group, and an order. It's checked at its own interval by its targets' probes. With
/// several targets, such as one URL per region, some failing make a partial outage. A component
/// without targets is never checked: incidents and maintenance windows set its status.
///
/// ```
/// use laravel::time::ToSpan;
/// use laravel_uptime::{Component, HttpProbe};
///
/// let api = Component::new("api", "API")
///     .description("The public REST API.")
///     .group("Platform")
///     .every(30.seconds())
///     .target("eu", HttpProbe::get("https://eu.api.example.com/health"))
///     .target("us", HttpProbe::get("https://us.api.example.com/health"));
/// # let _ = api;
/// ```
#[derive(Clone)]
pub struct Component {
    pub(crate) slug: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) group: Option<String>,
    pub(crate) order: i64,
    pub(crate) interval: Duration,
    pub(crate) timeout: Duration,
    pub(crate) targets: Vec<Target>,
    pub(crate) failures: Option<u32>,
    pub(crate) successes: Option<u32>,
}

/// A probe, and the name of what it checks, such as a region.
#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) name: String,
    pub(crate) probe: Arc<dyn Probe>,
}

impl Component {
    /// A component with this slug, such as `api`, and the name the page shows.
    ///
    /// Slugs are lowercase letters, digits, `-` and `_`. The application doesn't start with an
    /// invalid slug, or with two components that share one.
    pub fn new(slug: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            slug: slug.into(),
            name: name.into(),
            description: None,
            group: None,
            order: 0,
            interval: Duration::from_secs(60),
            timeout: Duration::from_secs(30),
            targets: Vec::new(),
            failures: None,
            successes: None,
        }
    }

    /// The line the page shows under the name.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The heading the page lists the component under.
    #[must_use]
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Where the page lists it: lower first, then in the order they were added. Groups follow
    /// their first component.
    #[must_use]
    pub const fn order(mut self, order: i64) -> Self {
        self.order = order;
        self
    }

    /// How often the scheduler checks it, every minute by default.
    ///
    /// Under a minute, the scheduler repeats a task every 1, 2, 5, 10, 15, 20 or 30 seconds, so
    /// another interval rounds down to one of those. From a minute up, it rounds down to whole
    /// minutes, and from an hour up, to whole hours.
    #[must_use]
    pub fn every(mut self, interval: impl Into<ExactDuration>) -> Self {
        self.interval = *interval.into();
        self
    }

    /// How long a check waits for all its probes before counting the slow ones as down, 30
    /// seconds by default. A probe's own timeout, such as [`HttpProbe::timeout`], is usually
    /// shorter.
    #[must_use]
    pub fn timeout(mut self, timeout: impl Into<ExactDuration>) -> Self {
        self.timeout = *timeout.into();
        self
    }

    /// Check the component with this probe.
    #[must_use]
    pub fn probe(self, probe: impl Probe) -> Self {
        let name = self.name.clone();
        self.target(name, probe)
    }

    /// Check one of the component's targets, such as a region, with this probe.
    #[must_use]
    pub fn target(mut self, name: impl Into<String>, probe: impl Probe) -> Self {
        self.targets.push(Target {
            name: name.into(),
            probe: Arc::new(probe),
        });
        self
    }

    /// Check the component with a `GET` of this URL, as [`HttpProbe::get`] does.
    #[must_use]
    pub fn http(self, url: impl Into<String>) -> Self {
        self.probe(HttpProbe::get(url))
    }

    /// How many checks in a row must fail before the status gets worse, `UPTIME_FAILURES` by
    /// default.
    #[must_use]
    pub const fn failures_before_outage(mut self, checks: u32) -> Self {
        self.failures = Some(checks);
        self
    }

    /// How many checks in a row must pass before the status gets better, `UPTIME_SUCCESSES` by
    /// default.
    #[must_use]
    pub const fn successes_before_recovery(mut self, checks: u32) -> Self {
        self.successes = Some(checks);
        self
    }

    /// The slug, as in `api`.
    #[must_use]
    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// The name the page shows.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn valid_slug(&self) -> bool {
        !self.slug.is_empty()
            && self.slug.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte)
            })
    }
}

impl fmt::Debug for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let targets: Vec<&str> = self
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect();
        f.debug_struct("Component")
            .field("slug", &self.slug)
            .field("name", &self.name)
            .field("description", &self.description)
            .field("group", &self.group)
            .field("order", &self.order)
            .field("interval", &self.interval)
            .field("timeout", &self.timeout)
            .field("targets", &targets)
            .field("failures", &self.failures)
            .field("successes", &self.successes)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_lowercase_words() {
        assert!(Component::new("api-v2_eu", "API").valid_slug());
        for slug in ["", "API", "a b", "a/b", "a.svg"] {
            assert!(!Component::new(slug, "API").valid_slug(), "{slug}");
        }
    }
}
