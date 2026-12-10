//! The `Probe` trait and the crate's probes.

#[cfg(feature = "spatie-health")]
pub(crate) mod health;
pub(crate) mod http;
pub(crate) mod probe;
pub(crate) mod tcp;
pub(crate) mod tls;
