use laravel::container::Inject;
use laravel::http::{IntoResponse, Response};
use laravel::routing::Params;

use crate::http::feed::escape;
use crate::{Status, Uptime};

/// `GET {UPTIME_PATH}/badge.svg`: a badge of the overall status, as in `status | operational`.
pub async fn overall(uptime: Inject<Uptime>) -> laravel::Result<Response> {
    let summary = uptime.summary().await?;
    Ok(svg("status", summary.status))
}

/// `GET {UPTIME_PATH}/badge/{component}.svg`: a badge of one component's status, with its name.
pub async fn component(
    uptime: Inject<Uptime>,
    Params(badge): Params<String>,
) -> laravel::Result<Response> {
    let slug = badge
        .strip_suffix(".svg")
        .ok_or_else(|| laravel::abort_with(404, "Badges end in `.svg`."))?;
    let name = uptime
        .component(slug)
        .ok_or_else(|| laravel::abort_with(404, format!("There's no component `{slug}`.")))?
        .name
        .clone();
    let summary = uptime.summary().await?;
    let status = summary
        .components
        .iter()
        .find(|component| component.slug == slug)
        .map_or_else(Status::default, |component| component.status);
    Ok(svg(&name, status))
}

/// A flat badge, `label` on grey and the status in its colour.
fn svg(label: &str, status: Status) -> Response {
    let (message, color) = match status {
        Status::Operational => ("operational", "#2f9e5b"),
        Status::UnderMaintenance => ("maintenance", "#3a72d8"),
        Status::DegradedPerformance => ("degraded", "#c98a0a"),
        Status::PartialOutage => ("partial outage", "#dd6b20"),
        Status::MajorOutage => ("major outage", "#d23b3b"),
    };
    let label_width = width(label);
    let message_width = width(message);
    let total = label_width + message_width;
    let (label, message) = (escape(label), escape(message));
    let body = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{total}" height="20" role="img" aria-label="{label}: {message}"><title>{label}: {message}</title><linearGradient id="s" x2="0" y2="100%"><stop offset="0" stop-color="#bbb" stop-opacity=".1"/><stop offset="1" stop-opacity=".1"/></linearGradient><clipPath id="r"><rect width="{total}" height="20" rx="3" fill="#fff"/></clipPath><g clip-path="url(#r)"><rect width="{label_width}" height="20" fill="#555"/><rect x="{label_width}" width="{message_width}" height="20" fill="{color}"/><rect width="{total}" height="20" fill="url(#s)"/></g><g fill="#fff" text-anchor="middle" font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11"><text x="{label_x}" y="15" fill="#010101" fill-opacity=".3">{label}</text><text x="{label_x}" y="14">{label}</text><text x="{message_x}" y="15" fill="#010101" fill-opacity=".3">{message}</text><text x="{message_x}" y="14">{message}</text></g></svg>"##,
        label_x = label_width / 2,
        message_x = label_width + message_width / 2,
    );

    body.with_headers([
        ("content-type", "image/svg+xml"),
        ("cache-control", "public, max-age=60"),
    ])
}

/// About how wide `text` is in 11px Verdana, with 5px of padding each side.
// ponytail: per-character estimate, not font metrics; long or non-Latin names may sit off-centre.
fn width(text: &str) -> u32 {
    let tenths: u32 = text
        .chars()
        .map(|character| match character {
            'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 35,
            'f' | 'r' | 't' | ' ' | '(' | ')' | '-' => 45,
            'm' | 'w' => 105,
            'M' | 'W' => 115,
            'A'..='Z' => 78,
            _ => 68,
        })
        .sum();
    tenths.div_ceil(10) + 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wider_text_makes_a_wider_badge() {
        assert!(width("major outage") > width("status"));
        assert_eq!(width(""), 10);
    }
}
