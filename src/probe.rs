use std::future::Future;
use std::time::Duration;

use async_trait::async_trait;

/// Checks one target of a component, such as a URL, a port or a queue, and says how it went.
///
/// The crate has [`HttpProbe`](crate::HttpProbe), [`TlsProbe`](crate::TlsProbe) and
/// [`TcpProbe`](crate::TcpProbe). Implement `Probe` for anything else, such as the database or a
/// queue's depth. An error counts as [`Outcome::down`] with the error's message:
///
/// ```no_run
/// use async_trait::async_trait;
/// use laravel::db;
/// use laravel_uptime::{Outcome, Probe};
///
/// struct Database;
///
/// #[async_trait]
/// impl Probe for Database {
///     async fn check(&self) -> laravel::Result<Outcome> {
///         db::query!("SELECT 1").scalar::<i64>().await?;
///         Ok(Outcome::up())
///     }
/// }
/// ```
///
/// An async closure that returns a `laravel::Result<Outcome>` is a probe too, as in
/// `Component::new("db", "Database").probe(|| async { Ok(Outcome::up()) })`.
///
/// The check that runs the probe measures its latency with [`laravel::now`], unless the
/// [`Outcome`] carries its own, and gives up on it after the component's timeout.
#[async_trait]
pub trait Probe: Send + Sync + 'static {
    /// Check the target once.
    async fn check(&self) -> laravel::Result<Outcome>;
}

#[async_trait]
impl<F, Fut> Probe for F
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<Outcome>> + Send + 'static,
{
    async fn check(&self) -> laravel::Result<Outcome> {
        self().await
    }
}

/// How a target answered: [`Up`](Verdict::Up), [`Degraded`](Verdict::Degraded) or
/// [`Down`](Verdict::Down).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It answered as expected.
    Up,
    /// It answered, but slowly or with a warning, such as a certificate that expires soon.
    Degraded,
    /// It didn't answer, or answered wrong.
    Down,
}

/// What one run of a [`Probe`] found, with a message for the people the crate notifies and how
/// long the target took.
///
/// Messages are for operators: the status page, the JSON and the feed never show them, since
/// they may name internal hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// How the target answered.
    pub verdict: Verdict,
    /// Why, such as `Returned 503` or `Timed out after 10s`.
    pub message: Option<String>,
    /// How long the target took to answer.
    pub latency: Option<Duration>,
}

impl Outcome {
    /// The target answered as expected.
    #[must_use]
    pub const fn up() -> Self {
        Self {
            verdict: Verdict::Up,
            message: None,
            latency: None,
        }
    }

    /// The target answered, but slowly or with a warning.
    #[must_use]
    pub fn degraded(message: impl Into<String>) -> Self {
        Self {
            verdict: Verdict::Degraded,
            message: Some(message.into()),
            latency: None,
        }
    }

    /// The target didn't answer, or answered wrong.
    #[must_use]
    pub fn down(message: impl Into<String>) -> Self {
        Self {
            verdict: Verdict::Down,
            message: Some(message.into()),
            latency: None,
        }
    }

    /// Set the message.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Set how long the target took.
    #[must_use]
    pub const fn with_latency(mut self, latency: Duration) -> Self {
        self.latency = Some(latency);
        self
    }

    /// An `Up` outcome that took longer than `threshold` becomes `Degraded`.
    pub(crate) fn slower_than(mut self, threshold: Option<Duration>) -> Self {
        if let (Verdict::Up, Some(latency), Some(threshold)) =
            (self.verdict, self.latency, threshold)
            && latency > threshold
        {
            self.verdict = Verdict::Degraded;
            self.message = Some(format!(
                "Answered in {}ms, over the {}ms threshold",
                latency.as_millis(),
                threshold.as_millis()
            ));
        }
        self
    }
}

/// The time since `started`, by the application's clock, which tests can move.
pub(crate) fn elapsed(started: laravel::time::Timestamp) -> Duration {
    Duration::try_from(laravel::now().timestamp().duration_since(started)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_answers_are_degraded() {
        let slow = Outcome::up().with_latency(Duration::from_millis(1500));

        let graded = slow.clone().slower_than(Some(Duration::from_secs(1)));
        assert_eq!(graded.verdict, Verdict::Degraded);
        assert_eq!(
            graded.message.as_deref(),
            Some("Answered in 1500ms, over the 1000ms threshold")
        );

        assert_eq!(slow.clone().slower_than(None).verdict, Verdict::Up);
        assert_eq!(
            slow.slower_than(Some(Duration::from_secs(2))).verdict,
            Verdict::Up
        );
        let down = Outcome::down("refused").with_latency(Duration::from_secs(5));
        assert_eq!(
            down.slower_than(Some(Duration::from_secs(1))).verdict,
            Verdict::Down
        );
    }
}
