use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::Status;

/// Where an incident stands, as each update on its timeline says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentStatus {
    /// Something's wrong, and someone's looking.
    #[default]
    Investigating,
    /// The cause is known.
    Identified,
    /// A fix is out, and someone's watching it.
    Monitoring,
    /// It's over.
    Resolved,
}

impl IncidentStatus {
    /// The name in JSON and the database, as in `investigating`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Investigating => "investigating",
            Self::Identified => "identified",
            Self::Monitoring => "monitoring",
            Self::Resolved => "resolved",
        }
    }

    /// The name people read, as in `Investigating`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Investigating => "Investigating",
            Self::Identified => "Identified",
            Self::Monitoring => "Monitoring",
            Self::Resolved => "Resolved",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        [
            Self::Investigating,
            Self::Identified,
            Self::Monitoring,
            Self::Resolved,
        ]
        .into_iter()
        .find(|status| status.as_str() == name)
    }
}

/// Something that went wrong, with its timeline of updates, newest first.
///
/// The crate opens one when a component's checks put it in an outage, and resolves it when they
/// recover: those are `automatic`. People open the others with `uptime:incident` or the API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    /// The incident's ID.
    pub id: i64,
    /// What the page shows, as in `API: major outage`.
    pub title: String,
    /// Its latest update's status.
    pub status: IncidentStatus,
    /// How bad it is for the components it names, which their status shows while it's open.
    /// `Operational` names no impact.
    pub impact: Status,
    /// The slugs of the components it affects.
    pub components: Vec<String>,
    /// Whether the crate opened it from failing checks.
    pub automatic: bool,
    /// When it was opened.
    pub created_at: Timestamp,
    /// When its latest update was posted.
    pub updated_at: Timestamp,
    /// When it was resolved.
    pub resolved_at: Option<Timestamp>,
    /// Its updates, newest first.
    pub updates: Vec<IncidentUpdate>,
}

impl Incident {
    /// Whether it isn't resolved yet.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.resolved_at.is_none()
    }

    /// Whether it names the component.
    #[must_use]
    pub fn affects(&self, component: &str) -> bool {
        self.components.iter().any(|slug| slug == component)
    }
}

/// One entry on an incident's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentUpdate {
    /// The update's ID.
    pub id: i64,
    /// Where the incident stood.
    pub status: IncidentStatus,
    /// What happened.
    pub message: String,
    /// When it was posted.
    pub created_at: Timestamp,
}

/// An incident to open, as `uptime:incident create` and `POST {UPTIME_PATH}/api/incidents` take
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewIncident {
    /// What the page shows.
    pub title: String,
    /// Where it stands, `investigating` by default.
    pub status: IncidentStatus,
    /// How bad it is for its components, `operational` (no impact) by default.
    pub impact: Status,
    /// The slugs of the components it affects.
    pub components: Vec<String>,
    /// The first update's message.
    pub message: String,
    /// Whether the crate opens it from failing checks. [`Uptime::open_incident`](crate::Uptime::open_incident)
    /// and the API leave it `false`.
    #[serde(skip)]
    pub automatic: bool,
}

/// An update to post on an incident's timeline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewUpdate {
    /// Where the incident stands now. `resolved` resolves it.
    pub status: IncidentStatus,
    /// What happened.
    pub message: String,
    /// A new impact, if it changed.
    pub impact: Option<Status>,
}
