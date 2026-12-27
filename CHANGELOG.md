# Changelog

## Unreleased

## 0.5.0

- Supports `laravel-rust` 0.7.0. laravel-uptime 0.4.x stays on `laravel-rust` 0.5. No API changes; nothing else was forced.
- A write outside a transaction can still apply twice after a dropped connection, as described under 0.4.0.

## 0.4.0

- Supports `laravel-rust` 0.5.0. laravel-uptime 0.3.x stays on `laravel-rust` 0.4. No API changes; nothing else was forced.
- laravel-rust 0.5.0 runs a write outside a transaction a second time after a dropped connection, so one that was already committed applies twice. The store's `record` (a check row and the day's counters), `open_incident`, `update_incident` and `schedule_maintenance` write outside a transaction and have no unique index to refuse the repeat. After a connection drops at that moment, a check can be counted twice, an incident update or maintenance window listed twice. `save_state` is an upsert and is safe to repeat.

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
