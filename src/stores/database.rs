use std::collections::BTreeMap;

use async_trait::async_trait;
use laravel::db::{self, FromRow, col, values};
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::stores::store::day_of;
use crate::{
    CheckResult, ComponentState, Day, Incident, IncidentStatus, IncidentUpdate, Maintenance,
    NewIncident, NewMaintenance, NewUpdate, Status, Store, Totals,
};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// A [`Store`] in the `uptime_*` tables, on the default database connection.
///
/// The `database` feature's migrations create the tables, and `migrate` runs them with the
/// application's. `uptime_checks` holds every check, until `uptime:prune` deletes those older
/// than `UPTIME_RETENTION_DAYS`. `uptime_days` holds a row per component and day, which the
/// 7, 30 and 90 day uptimes and the page's bars read, and which pruning keeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct DatabaseStore;

#[derive(FromRow)]
struct StateRow {
    component: String,
    status: String,
    recent: String,
    checked_at: Option<Timestamp>,
    latency_ms: Option<i64>,
    message: Option<String>,
    notified: String,
    notified_at: Option<Timestamp>,
    incident_id: Option<i64>,
}

impl From<StateRow> for ComponentState {
    fn from(row: StateRow) -> Self {
        Self {
            component: row.component,
            status: status(&row.status),
            recent: decode(&row.recent),
            checked_at: row.checked_at,
            latency_ms: row.latency_ms,
            message: row.message,
            notified: status(&row.notified),
            notified_at: row.notified_at,
            incident_id: row.incident_id,
        }
    }
}

#[derive(FromRow)]
struct ProbesRow {
    component: String,
    probes: i64,
    probes_up: i64,
}

#[derive(FromRow)]
struct DayRow {
    component: String,
    day: Date,
    probes: i64,
    probes_up: i64,
    operational: i64,
    degraded: i64,
    partial: i64,
    major: i64,
    maintenance: i64,
}

#[derive(FromRow)]
struct IncidentRow {
    id: i64,
    title: String,
    status: String,
    impact: String,
    components: String,
    automatic: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    resolved_at: Option<Timestamp>,
}

#[derive(FromRow)]
struct UpdateRow {
    id: i64,
    incident_id: i64,
    status: String,
    message: String,
    created_at: Timestamp,
}

#[derive(FromRow)]
struct MaintenanceRow {
    id: i64,
    title: String,
    message: Option<String>,
    components: String,
    starts_at: Timestamp,
    ends_at: Timestamp,
}

impl From<MaintenanceRow> for Maintenance {
    fn from(row: MaintenanceRow) -> Self {
        Self {
            id: row.id,
            title: row.title,
            message: row.message,
            components: slugs(&row.components),
            starts_at: row.starts_at,
            ends_at: row.ends_at,
        }
    }
}

fn status(name: &str) -> Status {
    [
        Status::Operational,
        Status::UnderMaintenance,
        Status::DegradedPerformance,
        Status::PartialOutage,
        Status::MajorOutage,
    ]
    .into_iter()
    .find(|status| status.as_str() == name)
    .unwrap_or_default()
}

/// Verdicts as the letters the store keeps, oldest first.
fn encode(recent: &[Status]) -> String {
    recent
        .iter()
        .map(|status| match status {
            Status::Operational | Status::UnderMaintenance => 'o',
            Status::DegradedPerformance => 'd',
            Status::PartialOutage => 'p',
            Status::MajorOutage => 'm',
        })
        .collect()
}

fn decode(recent: &str) -> Vec<Status> {
    recent
        .chars()
        .map(|letter| match letter {
            'd' => Status::DegradedPerformance,
            'p' => Status::PartialOutage,
            'm' => Status::MajorOutage,
            _ => Status::Operational,
        })
        .collect()
}

fn slugs(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn json(slugs: &[String]) -> String {
    serde_json::Value::from(slugs).to_string()
}

/// The incidents of these rows, each with its updates, newest first.
async fn with_updates(rows: Vec<IncidentRow>) -> laravel::Result<Vec<Incident>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    let mut updates: BTreeMap<i64, Vec<IncidentUpdate>> = BTreeMap::new();
    for row in db::table("uptime_incident_updates")
        .filter(col("incident_id").is_in(&ids))
        .order_by(col("created_at").desc())
        .order_by(col("id").desc())
        .get::<UpdateRow>()
        .await?
    {
        updates
            .entry(row.incident_id)
            .or_default()
            .push(IncidentUpdate {
                id: row.id,
                status: IncidentStatus::parse(&row.status).unwrap_or_default(),
                message: row.message,
                created_at: row.created_at,
            });
    }

    Ok(rows
        .into_iter()
        .map(|row| Incident {
            updates: updates.remove(&row.id).unwrap_or_default(),
            id: row.id,
            title: row.title,
            status: IncidentStatus::parse(&row.status).unwrap_or_default(),
            impact: status(&row.impact),
            components: slugs(&row.components),
            automatic: row.automatic,
            created_at: row.created_at,
            updated_at: row.updated_at,
            resolved_at: row.resolved_at,
        })
        .collect())
}

#[async_trait]
impl Store for DatabaseStore {
    async fn states(&self) -> laravel::Result<Vec<ComponentState>> {
        let rows = db::table("uptime_states").get::<StateRow>().await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn state(&self, component: &str) -> laravel::Result<Option<ComponentState>> {
        let row = db::table("uptime_states")
            .filter(col("component").eq(component))
            .first::<StateRow>()
            .await?;
        Ok(row.map(Into::into))
    }

    async fn save_state(&self, state: &ComponentState) -> laravel::Result<()> {
        db::table("uptime_states")
            .upsert(
                values! {
                    component: &state.component,
                    status: state.status.as_str(),
                    recent: encode(&state.recent),
                    checked_at: state.checked_at,
                    latency_ms: state.latency_ms,
                    message: &state.message,
                    notified: state.notified.as_str(),
                    notified_at: state.notified_at,
                    incident_id: state.incident_id,
                },
                ["component"],
                [
                    "status",
                    "recent",
                    "checked_at",
                    "latency_ms",
                    "message",
                    "notified",
                    "notified_at",
                    "incident_id",
                ],
            )
            .await?;
        Ok(())
    }

    async fn record(&self, result: &CheckResult) -> laravel::Result<()> {
        db::table("uptime_checks")
            .insert(values! {
                component: &result.component,
                checked_at: result.checked_at,
                verdict: result.verdict.as_str(),
                status: result.status.as_str(),
                probes: result.probes,
                probes_up: result.probes_up,
                latency_ms: result.latency_ms,
                message: &result.message,
                maintenance: result.maintenance,
            })
            .await?;

        let mut day = Day::new(&result.component, day_of(result.checked_at));
        day.add(result);
        let counter = |column: &str| col(format!("uptime_days.{column}")) + db::excluded(column);
        db::table("uptime_days")
            .upsert(
                values! {
                    component: &day.component,
                    day: day.day,
                    probes: day.probes,
                    probes_up: day.probes_up,
                    operational: day.operational,
                    degraded: day.degraded,
                    partial: day.partial,
                    major: day.major,
                    maintenance: day.maintenance,
                },
                ["component", "day"],
                values! {
                    probes: counter("probes"),
                    probes_up: counter("probes_up"),
                    operational: counter("operational"),
                    degraded: counter("degraded"),
                    partial: counter("partial"),
                    major: counter("major"),
                    maintenance: counter("maintenance"),
                },
            )
            .await?;
        Ok(())
    }

    async fn totals_since(&self, since: Timestamp) -> laravel::Result<Vec<Totals>> {
        // Summed here rather than in SQL, where MySQL's SUM of integers is a DECIMAL...
        let rows = db::table("uptime_checks")
            .select(["component", "probes", "probes_up"])
            .filter(col("checked_at").ge(since) & col("maintenance").eq(false))
            .get::<ProbesRow>()
            .await?;
        let mut totals: BTreeMap<String, Totals> = BTreeMap::new();
        for row in rows {
            let entry = totals
                .entry(row.component.clone())
                .or_insert_with(|| Totals {
                    component: row.component,
                    ..Totals::default()
                });
            entry.probes += row.probes;
            entry.probes_up += row.probes_up;
        }
        Ok(totals.into_values().collect())
    }

    async fn days_since(&self, first: Date) -> laravel::Result<Vec<Day>> {
        let rows = db::table("uptime_days")
            .filter(col("day").ge(first))
            .order_by("day")
            .get::<DayRow>()
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| Day {
                component: row.component,
                day: row.day,
                probes: row.probes,
                probes_up: row.probes_up,
                operational: row.operational,
                degraded: row.degraded,
                partial: row.partial,
                major: row.major,
                maintenance: row.maintenance,
            })
            .collect())
    }

    async fn prune(&self, before: Timestamp) -> laravel::Result<u64> {
        db::table("uptime_checks")
            .filter(col("checked_at").lt(before))
            .delete()
            .await
    }

    async fn open_incident(
        &self,
        incident: &NewIncident,
        now: Timestamp,
    ) -> laravel::Result<Incident> {
        let resolved_at = (incident.status == IncidentStatus::Resolved).then_some(now);
        let id = db::table("uptime_incidents")
            .insert_get_id(
                values! {
                    title: &incident.title,
                    status: incident.status.as_str(),
                    impact: incident.impact.as_str(),
                    components: json(&incident.components),
                    automatic: incident.automatic,
                    created_at: now,
                    updated_at: now,
                    resolved_at: resolved_at,
                },
                "id",
            )
            .await?;
        db::table("uptime_incident_updates")
            .insert(values! {
                incident_id: id,
                status: incident.status.as_str(),
                message: &incident.message,
                created_at: now,
            })
            .await?;

        self.incident(id)
            .await?
            .ok_or_else(|| laravel::abort_with(500, "the incident wasn't saved"))
    }

    async fn update_incident(
        &self,
        id: i64,
        update: &NewUpdate,
        now: Timestamp,
    ) -> laravel::Result<Option<Incident>> {
        let Some(incident) = self.incident(id).await? else {
            return Ok(None);
        };
        let resolved_at = match update.status {
            IncidentStatus::Resolved => incident.resolved_at.or(Some(now)),
            _ => None,
        };
        db::table("uptime_incident_updates")
            .insert(values! {
                incident_id: id,
                status: update.status.as_str(),
                message: &update.message,
                created_at: now,
            })
            .await?;
        db::table("uptime_incidents")
            .filter(col("id").eq(id))
            .update(values! {
                status: update.status.as_str(),
                impact: update.impact.unwrap_or(incident.impact).as_str(),
                updated_at: now,
                resolved_at: resolved_at,
            })
            .await?;

        self.incident(id).await
    }

    async fn incident(&self, id: i64) -> laravel::Result<Option<Incident>> {
        let rows = db::table("uptime_incidents")
            .filter(col("id").eq(id))
            .get::<IncidentRow>()
            .await?;
        Ok(with_updates(rows).await?.pop())
    }

    async fn incidents(&self, since: Timestamp) -> laravel::Result<Vec<Incident>> {
        let rows = db::table("uptime_incidents")
            .filter(col("resolved_at").is_null() | col("resolved_at").ge(since))
            .order_by(col("created_at").desc())
            .order_by(col("id").desc())
            .get::<IncidentRow>()
            .await?;
        with_updates(rows).await
    }

    async fn schedule_maintenance(
        &self,
        maintenance: &NewMaintenance,
    ) -> laravel::Result<Maintenance> {
        let id = db::table("uptime_maintenances")
            .insert_get_id(
                values! {
                    title: &maintenance.title,
                    message: &maintenance.message,
                    components: json(&maintenance.components),
                    starts_at: maintenance.starts_at,
                    ends_at: maintenance.ends_at,
                },
                "id",
            )
            .await?;
        Ok(Maintenance {
            id,
            title: maintenance.title.clone(),
            message: maintenance.message.clone(),
            components: maintenance.components.clone(),
            starts_at: maintenance.starts_at,
            ends_at: maintenance.ends_at,
        })
    }

    async fn maintenances(&self, now: Timestamp) -> laravel::Result<Vec<Maintenance>> {
        let rows = db::table("uptime_maintenances")
            .filter(col("ends_at").gt(now))
            .order_by("starts_at")
            .order_by("id")
            .get::<MaintenanceRow>()
            .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn cancel_maintenance(&self, id: i64) -> laravel::Result<bool> {
        let deleted = db::table("uptime_maintenances")
            .filter(col("id").eq(id))
            .delete()
            .await?;
        Ok(deleted > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Status::{
        DegradedPerformance as Slow, MajorOutage as Down, Operational as Up,
        PartialOutage as Partial,
    };

    #[test]
    fn verdicts_round_trip_as_letters() {
        let recent = [Up, Slow, Partial, Down];
        assert_eq!(encode(&recent), "odpm");
        assert_eq!(decode("odpm"), recent);
    }

    #[test]
    fn statuses_round_trip_by_name() {
        for status in [Up, Status::UnderMaintenance, Slow, Partial, Down] {
            assert_eq!(super::status(status.as_str()), status);
        }
        assert_eq!(super::status("down"), Up);
    }
}
