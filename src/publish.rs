use std::path::Path;

use laravel::console::{Console, clap};
use laravel::embed::Embedded;

/// The page's views, under the `uptime` namespace.
pub(crate) const VIEWS: Embedded = laravel::embed!("resources/views");

/// The page's stylesheet, served under `/vendor/uptime/`.
pub(crate) const ASSETS: Embedded = laravel::embed!("public");

/// Every view, as `uptime:publish` copies them. A test checks it matches `resources/views`.
pub(crate) const VIEW_FILES: &[&str] = &[
    "layout.html",
    "page.html",
    "partials/banner.html",
    "partials/component.html",
    "partials/incident.html",
    "partials/incidents.html",
    "partials/maintenance.html",
    "partials/uptime-bar.html",
];

/// Every asset. A test checks it matches `public`.
pub(crate) const ASSET_FILES: &[&str] = &["uptime.css"];

/// Copy the page's views to `resources/views/vendor/uptime` and its stylesheet to
/// `public/vendor/uptime`, where they override the crate's, so you can edit them.
#[derive(clap::Parser)]
#[command(name = "uptime:publish")]
pub struct PublishCommand {
    /// Publish only the views.
    #[arg(long)]
    views: bool,
    /// Publish only the stylesheet.
    #[arg(long)]
    assets: bool,
    /// Replace files that are already there.
    #[arg(long)]
    force: bool,
}

#[laravel::console::command]
impl PublishCommand {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let app = &laravel::config().app;
        let both = !self.views && !self.assets;
        if both || self.views {
            copy(
                console,
                VIEWS,
                VIEW_FILES,
                &app.resource_path("views/vendor/uptime"),
                self.force,
            )?;
        }
        if both || self.assets {
            copy(
                console,
                ASSETS,
                ASSET_FILES,
                &app.public_path("vendor/uptime"),
                self.force,
            )?;
        }
        Ok(())
    }
}

fn copy(
    console: &mut Console,
    from: Embedded,
    files: &[&str],
    to: &Path,
    force: bool,
) -> laravel::Result<()> {
    for file in files {
        let target = to.join(file);
        if target.exists() && !force {
            console.warn(format!(
                "Skipped {}, which exists. Pass --force to replace it.",
                target.display()
            ));
            continue;
        }
        let contents = from
            .get(file)
            .ok_or_else(|| laravel::abort_with(500, format!("`{file}` isn't embedded")))?;
        if let Some(directory) = target.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(&target, contents)?;
        console.info(format!("Published {}", target.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file under `directory`, relative to it, sorted.
    fn files(directory: &Path, prefix: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type().unwrap().is_dir() {
                files(&entry.path(), &format!("{name}/"), found);
            } else if !name.rsplit('/').next().unwrap().starts_with('.') {
                found.push(name);
            }
        }
    }

    #[test]
    fn the_lists_name_every_embedded_file() {
        for (directory, listed) in [("resources/views", VIEW_FILES), ("public", ASSET_FILES)] {
            let mut found = Vec::new();
            files(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join(directory),
                "",
                &mut found,
            );
            found.sort();
            let mut listed = listed.to_vec();
            listed.sort_unstable();
            assert_eq!(found, listed, "{directory}");
        }
    }
}
