//! Uptime over windows, and the page's daily bars, from the stored checks and days.
//!
//! Uptime counts probes, not time: each check probes each of its component's targets once, and
//! the uptime is the share of those probes that were up or degraded. A check of a component
//! with three regions, one down, adds three probes and two passing ones. Checks inside a
//! maintenance window don't count. The 24 hour uptime adds up the stored checks of the last 24
//! hours; the 7, 30 and 90 day uptimes add up the days of the last 7, 30 or 90 UTC days, today
//! included. A percentage is rounded down to two decimals, so 100% means no probe failed.

use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::{Day, Incident, Status, Totals};

/// How many days the page's bars and the longest uptime cover.
pub(crate) const DAYS: i64 = 90;

/// A component's uptime over the last 24 hours, 7, 30 and 90 days, as a percentage with two
/// decimals, or `None` without checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Uptimes {
    /// The last 24 hours.
    #[serde(rename = "24h")]
    pub day: Option<f64>,
    /// The last 7 days.
    #[serde(rename = "7d")]
    pub week: Option<f64>,
    /// The last 30 days.
    #[serde(rename = "30d")]
    pub month: Option<f64>,
    /// The last 90 days.
    #[serde(rename = "90d")]
    pub quarter: Option<f64>,
}

/// One of the page's daily bars.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bar {
    /// The day.
    pub date: Date,
    /// The worst status of the day's checks, or `None` without checks.
    pub status: Option<Status>,
    /// The day's uptime.
    pub uptime: Option<f64>,
    /// How many probes failed.
    pub failed: i64,
    /// The incidents that were open that day, by title.
    pub incidents: Vec<String>,
}

/// `up` out of `total` as a percentage, rounded down to two decimals.
pub(crate) fn percent(up: i64, total: i64) -> Option<f64> {
    (total > 0).then(|| (up.clamp(0, total) * 10_000 / total) as f64 / 100.0)
}

/// A component's uptimes, from its totals of the last 24 hours and its days.
pub(crate) fn uptimes(last_day: Option<&Totals>, days: &[&Day], today: Date) -> Uptimes {
    let window = |count: i64| {
        let first = today.saturating_sub((count - 1).days());
        let (up, total) = days
            .iter()
            .filter(|day| day.day >= first && day.day <= today)
            .fold((0, 0), |(up, total), day| {
                (up + day.probes_up, total + day.probes)
            });
        percent(up, total)
    };

    Uptimes {
        day: last_day.and_then(|totals| percent(totals.probes_up, totals.probes)),
        week: window(7),
        month: window(30),
        quarter: window(DAYS),
    }
}

/// A component's last 90 days, oldest first, with the incidents that touched it each day.
pub(crate) fn bars(
    days: &[&Day],
    incidents: &[Incident],
    component: &str,
    today: Date,
) -> Vec<Bar> {
    (0..DAYS)
        .rev()
        .map(|ago| {
            let date = today.saturating_sub(ago.days());
            let day = days.iter().find(|day| day.day == date);
            Bar {
                date,
                status: day.and_then(|day| day.worst()),
                uptime: day.and_then(|day| percent(day.probes_up, day.probes)),
                failed: day.map_or(0, |day| day.probes - day.probes_up),
                incidents: incidents
                    .iter()
                    .filter(|incident| incident.affects(component) && open_on(incident, date))
                    .map(|incident| incident.title.clone())
                    .collect(),
            }
        })
        .collect()
}

/// Whether the incident was open at some point of the UTC day.
fn open_on(incident: &Incident, date: Date) -> bool {
    let opened = crate::stores::store::day_of(incident.created_at);
    let resolved = incident.resolved_at.map(crate::stores::store::day_of);
    opened <= date && resolved.is_none_or(|resolved| resolved >= date)
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    fn day(on: Date, probes: i64, probes_up: i64) -> Day {
        Day {
            probes,
            probes_up,
            operational: 1,
            ..Day::new("api", on)
        }
    }

    #[test]
    fn percentages_round_down_to_two_decimals() {
        assert_eq!(percent(0, 0), None);
        assert_eq!(percent(3, 3), Some(100.0));
        assert_eq!(percent(9_999, 10_000), Some(99.99));
        assert_eq!(percent(99_999, 100_000), Some(99.99));
        assert_eq!(percent(1, 3), Some(33.33));
        assert_eq!(percent(2, 3), Some(66.66));
        assert_eq!(percent(0, 5), Some(0.0));
    }

    #[test]
    fn windows_add_up_their_days() {
        let today = date(2026, 12, 9);
        let days = [
            day(today, 100, 100),
            day(date(2026, 12, 3), 100, 50),
            day(date(2026, 12, 2), 100, 0),
            day(date(2026, 9, 11), 100, 0),
            day(date(2026, 9, 10), 100, 0),
        ];
        let days: Vec<&Day> = days.iter().collect();
        let last_day = Totals {
            component: "api".into(),
            probes: 1440,
            probes_up: 1439,
        };

        let uptimes = uptimes(Some(&last_day), &days, today);

        assert_eq!(uptimes.day, Some(99.93));
        // Dec 3 to 9: 150 of 200...
        assert_eq!(uptimes.week, Some(75.0));
        // Nov 10 to Dec 9: 150 of 300...
        assert_eq!(uptimes.month, Some(50.0));
        // Sep 11 to Dec 9, without Sep 10: 150 of 400...
        assert_eq!(uptimes.quarter, Some(37.5));
        assert_eq!(super::uptimes(None, &[], today), Uptimes::default());
    }

    #[test]
    fn a_partial_outage_counts_the_targets_that_answered() {
        // One check of three regions, one of them down...
        let today = date(2026, 12, 9);
        let partial = day(today, 3, 2);

        assert_eq!(uptimes(None, &[&partial], today).week, Some(66.66));
    }

    #[test]
    fn bars_cover_ninety_days_with_their_worst_status_and_incidents() {
        let today = date(2026, 12, 9);
        let mut bad = day(date(2026, 12, 8), 10, 7);
        bad.major = 2;
        let days = [bad, day(today, 10, 10)];
        let days: Vec<&Day> = days.iter().collect();
        let incident = Incident {
            id: 1,
            title: "API: major outage".into(),
            status: crate::IncidentStatus::Resolved,
            impact: Status::MajorOutage,
            components: vec!["api".into()],
            automatic: true,
            created_at: "2026-12-07T23:50:00Z".parse().unwrap(),
            updated_at: "2026-12-08T00:20:00Z".parse().unwrap(),
            resolved_at: Some("2026-12-08T00:20:00Z".parse().unwrap()),
            updates: Vec::new(),
        };

        let bars = bars(&days, &[incident], "api", today);

        assert_eq!(bars.len(), 90);
        assert_eq!(bars[0].date, date(2026, 9, 11));
        assert_eq!(bars[0].status, None);
        assert_eq!(bars[0].uptime, None);
        let [.., seventh, eighth, ninth] = bars.as_slice() else {
            unreachable!()
        };
        assert_eq!(seventh.incidents, ["API: major outage"]);
        assert_eq!(eighth.status, Some(Status::MajorOutage));
        assert_eq!(eighth.uptime, Some(70.0));
        assert_eq!(eighth.failed, 3);
        assert_eq!(eighth.incidents, ["API: major outage"]);
        assert_eq!(ninth.status, Some(Status::Operational));
        assert!(ninth.incidents.is_empty());
    }
}
