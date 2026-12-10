use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::stores::store::day_of;
use crate::{
    CheckResult, ComponentState, Day, Incident, IncidentStatus, IncidentUpdate, Maintenance,
    NewIncident, NewMaintenance, NewUpdate, Store, Totals,
};

/// A [`Store`] in the process's memory, for tests and for apps without a database.
///
/// It forgets everything when the process stops, and each process has its own. `schedule:run`
/// is a process of its own, so an app that keeps its results here runs its checks in the
/// server's process instead, as the README's "Storage" shows.
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<Memory>);

#[derive(Debug, Default)]
struct Memory {
    states: BTreeMap<String, ComponentState>,
    results: Vec<CheckResult>,
    days: BTreeMap<(String, Date), Day>,
    incidents: Vec<Incident>,
    maintenances: Vec<Maintenance>,
    ids: i64,
}

impl Memory {
    fn id(&mut self) -> i64 {
        self.ids += 1;
        self.ids
    }
}

impl MemoryStore {
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl Store for MemoryStore {
    async fn states(&self) -> laravel::Result<Vec<ComponentState>> {
        Ok(self.lock().states.values().cloned().collect())
    }

    async fn state(&self, component: &str) -> laravel::Result<Option<ComponentState>> {
        Ok(self.lock().states.get(component).cloned())
    }

    async fn save_state(&self, state: &ComponentState) -> laravel::Result<()> {
        self.lock()
            .states
            .insert(state.component.clone(), state.clone());
        Ok(())
    }

    async fn record(&self, result: &CheckResult) -> laravel::Result<()> {
        let mut memory = self.lock();
        let key = (result.component.clone(), day_of(result.checked_at));
        memory
            .days
            .entry(key.clone())
            .or_insert_with(|| Day::new(key.0, key.1))
            .add(result);
        memory.results.push(result.clone());
        Ok(())
    }

    async fn totals_since(&self, since: Timestamp) -> laravel::Result<Vec<Totals>> {
        let mut totals: BTreeMap<&str, Totals> = BTreeMap::new();
        let memory = self.lock();
        for result in memory
            .results
            .iter()
            .filter(|result| result.checked_at >= since && !result.maintenance)
        {
            let entry = totals.entry(&result.component).or_insert_with(|| Totals {
                component: result.component.clone(),
                ..Totals::default()
            });
            entry.probes += result.probes;
            entry.probes_up += result.probes_up;
        }
        Ok(totals.into_values().collect())
    }

    async fn days_since(&self, first: Date) -> laravel::Result<Vec<Day>> {
        Ok(self
            .lock()
            .days
            .values()
            .filter(|day| day.day >= first)
            .cloned()
            .collect())
    }

    async fn prune(&self, before: Timestamp) -> laravel::Result<u64> {
        let mut memory = self.lock();
        let kept = memory.results.len();
        memory.results.retain(|result| result.checked_at >= before);
        Ok((kept - memory.results.len()) as u64)
    }

    async fn open_incident(
        &self,
        incident: &NewIncident,
        now: Timestamp,
    ) -> laravel::Result<Incident> {
        let mut memory = self.lock();
        let update = IncidentUpdate {
            id: memory.id(),
            status: incident.status,
            message: incident.message.clone(),
            created_at: now,
        };
        let opened = Incident {
            id: memory.id(),
            title: incident.title.clone(),
            status: incident.status,
            impact: incident.impact,
            components: incident.components.clone(),
            automatic: incident.automatic,
            created_at: now,
            updated_at: now,
            resolved_at: (incident.status == IncidentStatus::Resolved).then_some(now),
            updates: vec![update],
        };
        memory.incidents.push(opened.clone());
        Ok(opened)
    }

    async fn update_incident(
        &self,
        id: i64,
        update: &NewUpdate,
        now: Timestamp,
    ) -> laravel::Result<Option<Incident>> {
        let mut memory = self.lock();
        let update_id = memory.id();
        let Some(incident) = memory
            .incidents
            .iter_mut()
            .find(|incident| incident.id == id)
        else {
            return Ok(None);
        };
        incident.updates.insert(
            0,
            IncidentUpdate {
                id: update_id,
                status: update.status,
                message: update.message.clone(),
                created_at: now,
            },
        );
        incident.status = update.status;
        incident.impact = update.impact.unwrap_or(incident.impact);
        incident.updated_at = now;
        incident.resolved_at = match update.status {
            IncidentStatus::Resolved => incident.resolved_at.or(Some(now)),
            _ => None,
        };
        Ok(Some(incident.clone()))
    }

    async fn incident(&self, id: i64) -> laravel::Result<Option<Incident>> {
        Ok(self
            .lock()
            .incidents
            .iter()
            .find(|incident| incident.id == id)
            .cloned())
    }

    async fn incidents(&self, since: Timestamp) -> laravel::Result<Vec<Incident>> {
        let mut incidents: Vec<Incident> = self
            .lock()
            .incidents
            .iter()
            .filter(|incident| {
                incident
                    .resolved_at
                    .is_none_or(|resolved| resolved >= since)
            })
            .cloned()
            .collect();
        incidents.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        Ok(incidents)
    }

    async fn schedule_maintenance(
        &self,
        maintenance: &NewMaintenance,
    ) -> laravel::Result<Maintenance> {
        let mut memory = self.lock();
        let scheduled = Maintenance {
            id: memory.id(),
            title: maintenance.title.clone(),
            message: maintenance.message.clone(),
            components: maintenance.components.clone(),
            starts_at: maintenance.starts_at,
            ends_at: maintenance.ends_at,
        };
        memory.maintenances.push(scheduled.clone());
        Ok(scheduled)
    }

    async fn maintenances(&self, now: Timestamp) -> laravel::Result<Vec<Maintenance>> {
        let mut maintenances: Vec<Maintenance> = self
            .lock()
            .maintenances
            .iter()
            .filter(|maintenance| maintenance.ends_at > now)
            .cloned()
            .collect();
        maintenances.sort_by_key(|maintenance| (maintenance.starts_at, maintenance.id));
        Ok(maintenances)
    }

    async fn cancel_maintenance(&self, id: i64) -> laravel::Result<bool> {
        let mut memory = self.lock();
        let before = memory.maintenances.len();
        memory
            .maintenances
            .retain(|maintenance| maintenance.id != id);
        Ok(memory.maintenances.len() < before)
    }
}
