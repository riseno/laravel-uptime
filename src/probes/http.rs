use std::time::Duration;

use async_trait::async_trait;
use laravel::http::Method;
use laravel::http::client;
use laravel::time::ExactDuration;

use crate::probes::probe::elapsed;
use crate::{Outcome, Probe};

/// Checks a URL with Laravel's HTTP client, so `client::fake()` answers it in tests.
///
/// It's up when the status is expected, `2xx` by default, and the body contains the expected
/// text, if any; degraded when it takes longer than [`degraded_after`](Self::degraded_after);
/// and down otherwise, or after [`timeout`](Self::timeout), 10 seconds by default.
///
/// ```
/// use laravel::time::ToSpan;
/// use laravel_uptime::HttpProbe;
///
/// let probe = HttpProbe::get("https://api.example.com/health")
///     .expect_status([200, 204])
///     .expect_body("\"ok\"")
///     .timeout(5.seconds())
///     .degraded_after(800.milliseconds());
/// # let _ = probe;
/// ```
#[derive(Debug, Clone)]
pub struct HttpProbe {
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    statuses: Vec<u16>,
    body: Option<String>,
    timeout: Duration,
    degraded_after: Option<Duration>,
}

impl HttpProbe {
    /// A probe that sends `method` to `url`.
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            statuses: Vec::new(),
            body: None,
            timeout: Duration::from_secs(10),
            degraded_after: None,
        }
    }

    /// A probe that sends a `GET` to `url`.
    pub fn get(url: impl Into<String>) -> Self {
        Self::new(Method::GET, url)
    }

    /// A probe that sends a `HEAD` to `url`.
    pub fn head(url: impl Into<String>) -> Self {
        Self::new(Method::HEAD, url)
    }

    /// Send this header, such as a token for a private health endpoint.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// The statuses that count as up, instead of any `2xx`, as in `[200, 204]` or `200..400`.
    #[must_use]
    pub fn expect_status(mut self, statuses: impl IntoIterator<Item = u16>) -> Self {
        self.statuses = statuses.into_iter().collect();
        self
    }

    /// Text the body must contain to count as up.
    #[must_use]
    pub fn expect_body(mut self, text: impl Into<String>) -> Self {
        self.body = Some(text.into());
        self
    }

    /// How long to wait for the whole response, 10 seconds by default.
    #[must_use]
    pub fn timeout(mut self, timeout: impl Into<ExactDuration>) -> Self {
        self.timeout = *timeout.into();
        self
    }

    /// How long an answer may take before the target counts as degraded.
    #[must_use]
    pub fn degraded_after(mut self, threshold: impl Into<ExactDuration>) -> Self {
        self.degraded_after = Some(*threshold.into());
        self
    }

    fn expects(&self, status: u16) -> bool {
        if self.statuses.is_empty() {
            (200..300).contains(&status)
        } else {
            self.statuses.contains(&status)
        }
    }
}

#[async_trait]
impl Probe for HttpProbe {
    async fn check(&self) -> laravel::Result<Outcome> {
        let started = laravel::now().timestamp();
        let response = client::request(self.method.clone(), &self.url)
            .headers(
                self.headers
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            )
            .timeout(self.timeout)
            .await;
        let latency = elapsed(started);
        let timed_out = || {
            Outcome::down(format!(
                "Timed out after {}",
                ExactDuration::from(self.timeout)
            ))
        };

        let outcome = match response {
            Err(error) if error.is_timeout() => timed_out(),
            Err(error) => Outcome::down(error.to_string()),
            // A fake answers at once, but a test can move the clock while it answers...
            Ok(_) if latency >= self.timeout => timed_out(),
            Ok(response) if !self.expects(response.status().as_u16()) => {
                Outcome::down(format!("Returned {}", response.status()))
            }
            Ok(response) => match &self.body {
                Some(text) if !response.text().contains(text.as_str()) => {
                    Outcome::down(format!("The body doesn't contain `{text}`"))
                }
                _ => Outcome::up(),
            },
        };
        Ok(outcome
            .with_latency(latency)
            .slower_than(self.degraded_after))
    }
}
