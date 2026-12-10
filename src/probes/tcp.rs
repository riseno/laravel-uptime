use std::time::Duration;

use async_trait::async_trait;
use laravel::time::ExactDuration;
use tokio::net::TcpStream;

use crate::probes::probe::elapsed;
use crate::{Outcome, Probe};

/// Checks that a TCP port accepts connections, such as a database's or a mail server's.
///
/// It's up when the connection opens, degraded when that takes longer than
/// [`degraded_after`](Self::degraded_after), and down when it's refused or takes longer than
/// [`timeout`](Self::timeout), 5 seconds by default. It closes the connection straight away.
///
/// ```
/// use laravel_uptime::TcpProbe;
///
/// let probe = TcpProbe::new("db.internal:5432");
/// # let _ = probe;
/// ```
#[derive(Debug, Clone)]
pub struct TcpProbe {
    address: String,
    timeout: Duration,
    degraded_after: Option<Duration>,
}

impl TcpProbe {
    /// A probe that connects to `address`, as in `db.internal:5432`.
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            timeout: Duration::from_secs(5),
            degraded_after: None,
        }
    }

    /// How long to wait for the connection, 5 seconds by default.
    #[must_use]
    pub fn timeout(mut self, timeout: impl Into<ExactDuration>) -> Self {
        self.timeout = *timeout.into();
        self
    }

    /// How long the connection may take before the target counts as degraded.
    #[must_use]
    pub fn degraded_after(mut self, threshold: impl Into<ExactDuration>) -> Self {
        self.degraded_after = Some(*threshold.into());
        self
    }
}

#[async_trait]
impl Probe for TcpProbe {
    async fn check(&self) -> laravel::Result<Outcome> {
        let started = laravel::now().timestamp();
        let outcome =
            match tokio::time::timeout(self.timeout, TcpStream::connect(&self.address)).await {
                Ok(Ok(_)) => Outcome::up(),
                Ok(Err(error)) => {
                    Outcome::down(format!("Couldn't connect to {}: {error}", self.address))
                }
                Err(_) => Outcome::down(format!(
                    "Timed out after {} connecting to {}",
                    ExactDuration::from(self.timeout),
                    self.address
                )),
            };
        Ok(outcome
            .with_latency(elapsed(started))
            .slower_than(self.degraded_after))
    }
}
