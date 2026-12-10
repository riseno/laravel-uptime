//! The `Store` trait, what it keeps, and its database and memory stores.

#[cfg(feature = "database")]
pub(crate) mod database;
pub(crate) mod memory;
pub(crate) mod store;
