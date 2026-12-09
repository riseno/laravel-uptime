use std::fmt::Write as _;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::http::{IntoResponse, Response};

use crate::uptime::page_url;
use crate::{Uptime, UptimeConfig};

/// `GET {UPTIME_PATH}/feed.atom`: an Atom feed of the open incidents and those resolved in the
/// last `UPTIME_INCIDENT_DAYS`, each with its timeline.
pub async fn feed(
    uptime: Inject<Uptime>,
    config: Section<UptimeConfig>,
) -> laravel::Result<Response> {
    let summary = uptime.summary().await?;
    let page = page_url(&config);
    let feed = laravel::url::to(&format!("{}/feed.atom", config.base()));
    let app = laravel::config().app.name.clone();
    let updated = summary
        .incidents
        .iter()
        .map(|incident| incident.updated_at)
        .max()
        .unwrap_or(summary.generated_at);

    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\">\n",
    );
    let _ = write!(
        xml,
        "  <title>{}</title>\n  <id>{}</id>\n  <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n  <link rel=\"self\" type=\"application/atom+xml\" href=\"{}\"/>\n  <updated>{updated}</updated>\n  <author><name>{}</name></author>\n",
        escape(&config.title(&app)),
        escape(&page),
        escape(&page),
        escape(&feed),
        escape(&app),
    );
    for incident in &summary.incidents {
        let link = format!("{page}#incident-{}", incident.id);
        let mut content = String::new();
        for update in &incident.updates {
            let _ = write!(
                content,
                "<p><strong>{}</strong> {} <small>{}</small></p>",
                escape(update.status.label()),
                escape(&update.message),
                update.created_at.strftime("%b %-d, %H:%M UTC"),
            );
        }
        let _ = write!(
            xml,
            "  <entry>\n    <id>{}</id>\n    <title>{}</title>\n    <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n    <published>{}</published>\n    <updated>{}</updated>\n    <summary>{}: {}</summary>\n    <content type=\"html\">{}</content>\n  </entry>\n",
            escape(&link),
            escape(&incident.title),
            escape(&link),
            incident.created_at,
            incident.updated_at,
            escape(incident.status.label()),
            escape(incident.impact.label()),
            escape(&content),
        );
    }
    xml.push_str("</feed>\n");

    Ok(xml.with_headers([
        ("content-type", "application/atom+xml; charset=utf-8"),
        ("cache-control", "public, max-age=60"),
    ]))
}

/// Text escaped for XML, in elements and quoted attributes.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_escaped() {
        assert_eq!(
            escape(r#"<b class="x">Tom & Jerry's</b>"#),
            "&lt;b class=&quot;x&quot;&gt;Tom &amp; Jerry&apos;s&lt;/b&gt;"
        );
    }
}
