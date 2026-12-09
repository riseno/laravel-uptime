use std::fmt;

use laravel::config::Section;
use laravel::time::ExactDuration;

use crate::Component;

/// What the crate reads from the environment, and components defined in configuration.
///
/// An application can define components in its configuration, in `src/app.rs`, before the ones
/// the provider registers:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_uptime::{Component, UptimeConfig};
///
/// let app = Application::configure().with_config(|config, _| {
///     config
///         .section_mut::<UptimeConfig>()
///         .components
///         .push(Component::new("website", "Website").http("https://example.com"));
/// });
/// # let _ = app;
/// ```
///
/// The `Debug` output never includes `api_token` or a Slack webhook URL.
#[derive(Clone, Section)]
pub struct UptimeConfig {
    /// Where the page is, read from `UPTIME_PATH`. The JSON, the feed, the badges and the API
    /// sit under it. `/` puts the page at the root, for an app that's only a status page.
    #[env("UPTIME_PATH", default = "/status")]
    pub path: String,
    /// The page's title, read from `UPTIME_TITLE`, `{APP_NAME} status` by default.
    #[env("UPTIME_TITLE")]
    pub title: Option<String>,
    /// A line under the title, read from `UPTIME_DESCRIPTION`.
    #[env("UPTIME_DESCRIPTION")]
    pub description: Option<String>,
    /// `auto`, which follows the visitor's system, `light` or `dark`, read from `UPTIME_THEME`.
    #[env("UPTIME_THEME", default = "auto")]
    pub theme: String,
    /// How many checks in a row must fail before a status gets worse, read from
    /// `UPTIME_FAILURES`.
    #[env("UPTIME_FAILURES", default = 3)]
    pub failures: u32,
    /// How many checks in a row must pass before a status gets better, read from
    /// `UPTIME_SUCCESSES`.
    #[env("UPTIME_SUCCESSES", default = 2)]
    pub successes: u32,
    /// How many days of check results `uptime:prune` keeps, read from `UPTIME_RETENTION_DAYS`.
    /// The daily rollups behind the 7, 30 and 90 day uptimes stay.
    #[env("UPTIME_RETENTION_DAYS", default = 30)]
    pub retention_days: u32,
    /// How many days the page lists resolved incidents for, read from `UPTIME_INCIDENT_DAYS`.
    #[env("UPTIME_INCIDENT_DAYS", default = 14)]
    pub incident_days: u32,
    /// The bearer token of the incident and maintenance API, read from `UPTIME_API_TOKEN`.
    /// Without it, the API's routes aren't registered.
    #[env("UPTIME_API_TOKEN")]
    pub api_token: Option<String>,
    /// The addresses that get notifications by mail, read from `UPTIME_NOTIFY_MAIL`, as in
    /// `ops@example.com,oncall@example.com`.
    #[env("UPTIME_NOTIFY_MAIL", separator = ",")]
    pub notify_mail: Vec<String>,
    /// Where notifications go on Slack, read from `UPTIME_NOTIFY_SLACK`: a channel ID or name for
    /// `SLACK_BOT_TOKEN`, or an incoming webhook's URL.
    #[env("UPTIME_NOTIFY_SLACK")]
    pub notify_slack: Option<String>,
    /// The least time between two notifications of a component's status, read in minutes from
    /// `UPTIME_NOTIFY_COOLDOWN`. A change inside it goes out with the first check after it.
    #[env("UPTIME_NOTIFY_COOLDOWN", minutes, default = 10)]
    pub notify_cooldown: ExactDuration,
    /// Components the application's configuration adds.
    pub components: Vec<Component>,
}

impl UptimeConfig {
    /// The page's title.
    pub(crate) fn title(&self, app_name: &str) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| format!("{app_name} status"))
    }

    /// The page's path, without a trailing slash, or `/`.
    pub(crate) fn page_path(&self) -> String {
        let path = self.path.trim_end_matches('/');
        if path.is_empty() {
            "/".to_owned()
        } else if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        }
    }

    /// Where the routes under the page start: the page's path, or nothing for `/`.
    pub(crate) fn base(&self) -> String {
        self.page_path().trim_end_matches('/').to_owned()
    }

    /// Where the JSON is: next to the page, or `/status.json` when the page is at `/`.
    pub(crate) fn json_path(&self) -> String {
        match self.base().as_str() {
            "" => "/status.json".to_owned(),
            base => format!("{base}.json"),
        }
    }
}

impl fmt::Debug for UptimeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let slack = self.notify_slack.as_deref().map(|route| {
            if route.starts_with("https://") {
                "[redacted webhook]"
            } else {
                route
            }
        });
        f.debug_struct("UptimeConfig")
            .field("path", &self.path)
            .field("title", &self.title)
            .field("description", &self.description)
            .field("theme", &self.theme)
            .field("failures", &self.failures)
            .field("successes", &self.successes)
            .field("retention_days", &self.retention_days)
            .field("incident_days", &self.incident_days)
            .field("api_token", &self.api_token.as_ref().map(|_| "[redacted]"))
            .field("notify_mail", &self.notify_mail)
            .field("notify_slack", &slack)
            .field("notify_cooldown", &self.notify_cooldown)
            .field("components", &self.components)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str) -> UptimeConfig {
        UptimeConfig {
            path: path.to_owned(),
            ..UptimeConfig::default()
        }
    }

    #[test]
    fn routes_sit_under_the_page() {
        let status = at("/status/");
        assert_eq!(status.page_path(), "/status");
        assert_eq!(status.base(), "/status");
        assert_eq!(status.json_path(), "/status.json");

        let root = at("/");
        assert_eq!(root.page_path(), "/");
        assert_eq!(root.base(), "");
        assert_eq!(root.json_path(), "/status.json");

        assert_eq!(at("health").json_path(), "/health.json");
    }

    #[test]
    fn secrets_stay_out_of_debug() {
        let config = UptimeConfig {
            api_token: Some("secret-token".into()),
            notify_slack: Some("https://hooks.slack.com/services/T1/B1/secret".into()),
            ..UptimeConfig::default()
        };
        let debug = format!("{config:?}");

        assert!(!debug.contains("secret"), "{debug}");
        assert!(
            format!(
                "{:?}",
                UptimeConfig {
                    notify_slack: Some("#ops".into()),
                    ..UptimeConfig::default()
                }
            )
            .contains("#ops")
        );
    }
}
