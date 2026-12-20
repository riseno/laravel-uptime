# Changelog

## Unreleased

## 0.3.0

- Supports `laravel-rust` 0.4.0. laravel-uptime 0.2.x stays on `laravel-rust` 0.3. No API changes; nothing else was forced.
- Added the packages.atomesh.io page as the crate's homepage on crates.io.

## 0.2.1

- Reorganized the source into folders and rewrote the README; no API changes.

## 0.2.0

- Supports `laravel-rust` 0.3.0, which replaced sqlx with its own drivers. laravel-uptime 0.1.x stays on `laravel-rust` 0.2.
- The `spatie-health` feature needs `spatie-laravel-health` 0.1.7, the release for `laravel-rust` 0.3.0.
- The `uptime_*` tables don't change, so there's nothing new to migrate. The public API doesn't change either.

## 0.1.0

- First release.
