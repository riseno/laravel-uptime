use laravel::container::Inject;
use laravel::view::{View, view};
use serde_json::{Value, json};

use crate::history::Bar;
use crate::uptime::{ComponentSummary, Summary, page_url};
use crate::{Incident, Maintenance, Status, Uptime, UptimeConfig};

/// `GET {UPTIME_PATH}`: the status page, the `uptime::page` view.
///
/// Override it, or one of its partials, with a file in `resources/views/vendor/uptime/`, as the
/// README's "Overriding the page" shows. Every view gets the same data, which
/// [docs/api.md](https://github.com/riseno/laravel-uptime/blob/main/docs/api.md#view-data) lists.
pub async fn page(uptime: Inject<Uptime>) -> laravel::Result<View> {
    let summary = uptime.summary().await?;
    Ok(view("uptime::page", data(&uptime, &summary)))
}

/// The page's data: the title, the overall status, the components by group with their uptime and
/// daily bars, the incidents, the maintenance windows and the links. Times are ISO 8601 in UTC,
/// for the `date` filter.
pub(crate) fn data(uptime: &Uptime, summary: &Summary) -> Value {
    let config = laravel::config();
    let section = config.section::<UptimeConfig>();
    let now = summary.generated_at;
    let names = |slugs: &[String]| -> Vec<String> {
        slugs
            .iter()
            .map(|slug| {
                uptime
                    .component(slug)
                    .map_or_else(|| slug.clone(), |component| component.name.clone())
            })
            .collect()
    };

    let mut groups: Vec<(Option<&str>, Vec<Value>)> = Vec::new();
    for component in &summary.components {
        let group = component.group.as_deref();
        let row = component_data(component);
        match groups.iter_mut().find(|(name, _)| *name == group) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((group, vec![row])),
        }
    }

    let incident = |incident: &Incident| {
        json!({
            "id": incident.id,
            "title": incident.title,
            "status": incident.status.as_str(),
            "status_label": incident.status.label(),
            "impact": incident.impact.as_str(),
            "impact_label": incident.impact.label(),
            "automatic": incident.automatic,
            "components": names(&incident.components),
            "created_at": incident.created_at,
            "updated_at": incident.updated_at,
            "resolved_at": incident.resolved_at,
            "updates": incident.updates.iter().map(|update| json!({
                "status": update.status.as_str(),
                "status_label": update.status.label(),
                "message": update.message,
                "created_at": update.created_at,
            })).collect::<Vec<_>>(),
        })
    };
    let maintenance = |maintenance: &Maintenance| {
        json!({
            "id": maintenance.id,
            "title": maintenance.title,
            "message": maintenance.message,
            "components": if maintenance.components.is_empty() {
                vec!["All components".to_owned()]
            } else {
                names(&maintenance.components)
            },
            "starts_at": maintenance.starts_at,
            "ends_at": maintenance.ends_at,
        })
    };
    let (active, recent): (Vec<&Incident>, Vec<&Incident>) = summary
        .incidents
        .iter()
        .partition(|incident| incident.is_open());
    let (running, upcoming): (Vec<&Maintenance>, Vec<&Maintenance>) = summary
        .maintenances
        .iter()
        .partition(|window| window.is_active(now));

    let base = section.base();
    json!({
        "title": section.title(&config.app.name),
        "description": section.description,
        "theme": section.theme,
        "status": {
            "key": summary.status.as_str(),
            "label": summary.status.label(),
            "heading": heading(summary.status),
            "affected": summary.components.iter().filter(|component| component.status != Status::Operational).count(),
            "total": summary.components.len(),
        },
        "groups": groups.into_iter().map(|(name, components)| json!({
            "name": name,
            "components": components,
        })).collect::<Vec<_>>(),
        "incidents": {
            "active": active.into_iter().map(incident).collect::<Vec<_>>(),
            "recent": recent.into_iter().map(incident).collect::<Vec<_>>(),
            "days": section.incident_days,
        },
        "maintenances": {
            "active": running.into_iter().map(maintenance).collect::<Vec<_>>(),
            "upcoming": upcoming.into_iter().map(maintenance).collect::<Vec<_>>(),
        },
        "links": {
            "page": page_url(section),
            "json": laravel::url::to(&section.json_path()),
            "feed": laravel::url::to(&format!("{base}/feed.atom")),
            "badge": laravel::url::to(&format!("{base}/badge.svg")),
        },
        "updated_at": now,
    })
}

fn component_data(component: &ComponentSummary) -> Value {
    json!({
        "slug": component.slug,
        "name": component.name,
        "description": component.description,
        "status": component.status.as_str(),
        "label": component.status.label(),
        "checked_at": component.checked_at,
        "uptime": {
            "day": percent(component.uptime.day),
            "week": percent(component.uptime.week),
            "month": percent(component.uptime.month),
            "quarter": percent(component.uptime.quarter),
        },
        "days": component.days.iter().map(bar).collect::<Vec<_>>(),
    })
}

fn bar(bar: &Bar) -> Value {
    json!({
        "date": bar.date,
        "status": bar.status.map_or("none", Status::as_str),
        "label": bar.status.map_or("No data", Status::label),
        "uptime": bar.uptime.map(|uptime| percent(Some(uptime))),
        "failed": bar.failed,
        "incidents": bar.incidents,
    })
}

/// The banner's heading for the overall status.
pub(crate) const fn heading(status: Status) -> &'static str {
    match status {
        Status::Operational => "All systems operational",
        Status::UnderMaintenance => "Maintenance in progress",
        Status::DegradedPerformance => "Some systems are slow",
        Status::PartialOutage => "Partial outage",
        Status::MajorOutage => "Major outage",
    }
}

/// An uptime as the page shows it: `100%`, `99.95%`, or an em dash without checks.
pub(crate) fn percent(uptime: Option<f64>) -> String {
    match uptime {
        Some(uptime) if uptime >= 100.0 => "100%".to_owned(),
        Some(uptime) => format!("{uptime:.2}%"),
        None => "—".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptimes_show_two_decimals_below_a_hundred() {
        assert_eq!(percent(Some(100.0)), "100%");
        assert_eq!(percent(Some(99.95)), "99.95%");
        assert_eq!(percent(Some(99.9)), "99.90%");
        assert_eq!(percent(Some(0.0)), "0.00%");
        assert_eq!(percent(None), "—");
    }
}
