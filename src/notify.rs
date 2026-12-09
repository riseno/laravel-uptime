use laravel::event::Event;
use laravel::mail::{Address, Message};
use laravel::notification::{self, Notification, ReceivesMail, ReceivesSlack};
use laravel::slack::{self, Button, Route, Section};
use laravel::time::Timestamp;

use crate::{Incident, Status, UptimeConfig};

/// A component's status changed, as the page shows it: an event, and the notification the
/// crate sends to `UPTIME_NOTIFY_MAIL` and `UPTIME_NOTIFY_SLACK`.
///
/// It's dispatched at most once per `UPTIME_NOTIFY_COOLDOWN` for each component. A change inside
/// the cooldown goes out with the first check after it, from the status the last one announced,
/// so flapping sends one notification and the last status is always announced. Listen to it to
/// notify anyone else, on any channel:
///
/// ```no_run
/// use laravel::event::Event;
/// use laravel_uptime::StatusChanged;
///
/// laravel::Application::configure().with_events(|events, _| {
///     events.listen(async |changed: Event<StatusChanged>| {
///         tracing::warn!(component = changed.component, status = %changed.to, "Status changed");
///     });
/// });
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusChanged {
    /// The component's slug.
    pub component: String,
    /// The component's name.
    pub name: String,
    /// The status the last notification announced.
    pub from: Status,
    /// The status now.
    pub to: Status,
    /// What the check found, for operators, such as `Returned 503`.
    pub message: Option<String>,
    /// When the check ran.
    pub at: Timestamp,
    /// The page's URL.
    pub url: String,
}

/// An incident was opened or updated by hand: an event, and the notification the crate sends to
/// `UPTIME_NOTIFY_MAIL` and `UPTIME_NOTIFY_SLACK`. Its newest update is the first.
///
/// Automatic incidents follow a component's status, which [`StatusChanged`] announces, so they
/// don't dispatch it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentUpdated {
    /// The incident, with its timeline, newest first.
    pub incident: Incident,
    /// The page's URL.
    pub url: String,
}

impl IncidentUpdated {
    fn latest(&self) -> &str {
        self.incident
            .updates
            .first()
            .map_or("", |update| update.message.as_str())
    }
}

/// Someone the crate notifies: an address from `UPTIME_NOTIFY_MAIL`, or the Slack route in
/// `UPTIME_NOTIFY_SLACK`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscriber {
    /// The email address.
    pub mail: Option<String>,
    /// A Slack channel, or an incoming webhook's URL.
    pub slack: Option<String>,
}

impl Subscriber {
    /// The subscribers the configuration names.
    #[must_use]
    pub fn configured(config: &UptimeConfig) -> Vec<Self> {
        let mail = config
            .notify_mail
            .iter()
            .map(|address| address.trim())
            .filter(|address| !address.is_empty())
            .map(|address| Self {
                mail: Some(address.to_owned()),
                slack: None,
            });
        let slack = config
            .notify_slack
            .iter()
            .filter(|route| !route.trim().is_empty())
            .map(|route| Self {
                mail: None,
                slack: Some(route.trim().to_owned()),
            });
        mail.chain(slack).collect()
    }
}

impl ReceivesMail for Subscriber {
    fn mail_address(&self) -> Option<Address> {
        self.mail.as_deref().map(Address::new)
    }
}

impl ReceivesSlack for Subscriber {
    fn slack_route(&self) -> Option<Route> {
        self.slack.as_deref().map(|route| {
            if route.starts_with("https://") {
                Route::webhook(route)
            } else {
                Route::channel(route)
            }
        })
    }
}

#[laravel::notification]
impl StatusChanged {
    fn mail(&self, _subscriber: &Subscriber) -> Message {
        let mut text = format!(
            "{} is {}, after being {}.\n",
            self.name,
            lower(self.to),
            lower(self.from)
        );
        if let Some(message) = &self.message {
            text.push_str(&format!("\nThe last check said: {message}\n"));
        }
        text.push_str(&format!("\n{}\n", self.url));

        Message::new()
            .subject(format!("{}: {}", self.name, self.to.label()))
            .text(text)
    }

    fn slack(&self, _subscriber: &Subscriber) -> slack::Message {
        let mut section = Section::new(slack::markdown!("*{}* is {}", self.name, lower(self.to)))
            .field("Was", self.from.label());
        if let Some(message) = &self.message {
            section = section.field("Last check", message.as_str());
        }

        slack::Message::new(format!("{}: {}", self.name, self.to.label()))
            .section(section)
            .actions([Button::link("Status page", &self.url)])
    }
}

#[laravel::notification]
impl IncidentUpdated {
    fn mail(&self, _subscriber: &Subscriber) -> Message {
        Message::new()
            .subject(format!(
                "[{}] {}",
                self.incident.status.label(),
                self.incident.title
            ))
            .text(format!("{}\n\n{}\n", self.latest(), self.url))
    }

    fn slack(&self, _subscriber: &Subscriber) -> slack::Message {
        slack::Message::new(format!(
            "{}: {}",
            self.incident.title,
            self.incident.status.label()
        ))
        .section(
            Section::new(slack::markdown!(
                "*{}*\n{}",
                self.incident.title,
                self.latest()
            ))
            .field("Status", self.incident.status.label())
            .field("Impact", self.incident.impact.label()),
        )
        .actions([Button::link("Status page", &self.url)])
    }
}

fn lower(status: Status) -> String {
    status.label().to_lowercase()
}

/// Send the event as a notification to the configured subscribers: the provider's listener of
/// [`StatusChanged`] and [`IncidentUpdated`].
pub(crate) async fn send<T>(event: Event<T>) -> laravel::Result<()>
where
    T: Notification<Subscriber> + Clone,
{
    let subscribers = Subscriber::configured(laravel::config().section::<UptimeConfig>());
    if subscribers.is_empty() {
        return Ok(());
    }
    notification::to(subscribers.as_slice())
        .send((*event).clone())
        .await
}
