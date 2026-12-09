use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// A scheduled maintenance window. While it runs, the components it names are under
/// maintenance, whatever their checks say, and their failing checks open no incident and don't
/// count against their uptime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Maintenance {
    /// The window's ID.
    pub id: i64,
    /// What the page shows, as in `Database upgrade`.
    pub title: String,
    /// What people should expect.
    pub message: Option<String>,
    /// The slugs of the components it covers. Empty covers every component.
    pub components: Vec<String>,
    /// When it starts.
    pub starts_at: Timestamp,
    /// When it ends.
    pub ends_at: Timestamp,
}

impl Maintenance {
    /// Whether it's running at `now`.
    #[must_use]
    pub fn is_active(&self, now: Timestamp) -> bool {
        self.starts_at <= now && now < self.ends_at
    }

    /// Whether it covers the component.
    #[must_use]
    pub fn covers(&self, component: &str) -> bool {
        self.components.is_empty() || self.components.iter().any(|slug| slug == component)
    }
}

/// A maintenance window to schedule, as `uptime:maintenance schedule` and
/// `POST {UPTIME_PATH}/api/maintenances` take it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMaintenance {
    /// What the page shows.
    pub title: String,
    /// What people should expect.
    #[serde(default)]
    pub message: Option<String>,
    /// The slugs of the components it covers. Empty covers every component.
    #[serde(default)]
    pub components: Vec<String>,
    /// When it starts.
    pub starts_at: Timestamp,
    /// When it ends.
    pub ends_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_runs_from_its_start_to_its_end() {
        let at = |time: &str| time.parse::<Timestamp>().unwrap();
        let window = Maintenance {
            id: 1,
            title: "Upgrade".into(),
            message: None,
            components: vec!["db".into()],
            starts_at: at("2026-12-10T02:00:00Z"),
            ends_at: at("2026-12-10T03:00:00Z"),
        };

        assert!(!window.is_active(at("2026-12-10T01:59:59Z")));
        assert!(window.is_active(at("2026-12-10T02:00:00Z")));
        assert!(!window.is_active(at("2026-12-10T03:00:00Z")));
        assert!(window.covers("db"));
        assert!(!window.covers("api"));
        assert!(
            Maintenance {
                components: Vec::new(),
                ..window
            }
            .covers("api")
        );
    }
}
