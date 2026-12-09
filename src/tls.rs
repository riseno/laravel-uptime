use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use laravel::time::{ExactDuration, Timestamp};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::{Outcome, Probe};

/// Checks a host's TLS certificate: down when the handshake fails, as it does for an expired or
/// untrusted certificate, degraded when it expires within [`warn_days`](Self::warn_days), 14 by
/// default, and up otherwise.
///
/// It trusts the system's root certificates, and any you add with [`trust`](Self::trust), such
/// as an internal CA's. It reads the expiry of the certificate the host sends first.
///
/// ```
/// use laravel_uptime::TlsProbe;
///
/// let probe = TlsProbe::new("example.com").warn_days(30);
/// # let _ = probe;
/// ```
#[derive(Debug, Clone)]
pub struct TlsProbe {
    host: String,
    port: u16,
    warn_days: u32,
    timeout: Duration,
    roots: Vec<CertificateDer<'static>>,
}

impl TlsProbe {
    /// A probe of `host` on port 443.
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            port: 443,
            warn_days: 14,
            timeout: Duration::from_secs(10),
            roots: Vec::new(),
        }
    }

    /// The port, 443 by default.
    #[must_use]
    pub const fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// How many days before the certificate expires the target counts as degraded, 14 by
    /// default.
    #[must_use]
    pub const fn warn_days(mut self, days: u32) -> Self {
        self.warn_days = days;
        self
    }

    /// How long to wait for the handshake, 10 seconds by default.
    #[must_use]
    pub fn timeout(mut self, timeout: impl Into<ExactDuration>) -> Self {
        self.timeout = *timeout.into();
        self
    }

    /// Trust this root certificate too, in DER, as an internal CA's.
    #[must_use]
    pub fn trust(mut self, certificate: impl Into<Vec<u8>>) -> Self {
        self.roots.push(CertificateDer::from(certificate.into()));
        self
    }

    fn connector(&self) -> laravel::Result<TlsConnector> {
        static SYSTEM: OnceLock<Vec<CertificateDer<'static>>> = OnceLock::new();
        let system = SYSTEM.get_or_init(|| rustls_native_certs::load_native_certs().certs);

        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(system.iter().chain(&self.roots).cloned());
        // Laravel installs `ring`'s provider for the process when the application starts...
        let provider = CryptoProvider::get_default()
            .cloned()
            .ok_or_else(|| laravel::abort_with(500, "No TLS crypto provider is installed."))?;
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(TlsConnector::from(Arc::new(config)))
    }

    /// The outcome for a certificate that expires at `not_after`.
    fn grade(&self, not_after: Timestamp) -> Outcome {
        let left = not_after.duration_since(laravel::now().timestamp());
        let days = left.as_hours() / 24;
        let date = not_after.strftime("%B %-d, %Y");

        if left.is_negative() || left.is_zero() {
            Outcome::down(format!("The certificate expired on {date}"))
        } else if days < i64::from(self.warn_days) {
            Outcome::degraded(format!("The certificate expires in {days} days, on {date}"))
        } else {
            Outcome::up().with_message(format!("The certificate expires in {days} days, on {date}"))
        }
    }
}

#[async_trait]
impl Probe for TlsProbe {
    async fn check(&self) -> laravel::Result<Outcome> {
        let connector = self.connector()?;
        let Ok(name) = ServerName::try_from(self.host.clone()) else {
            return Ok(Outcome::down(format!("`{}` isn't a host name", self.host)));
        };
        let handshake = async {
            let tcp = TcpStream::connect((self.host.as_str(), self.port)).await?;
            connector.connect(name, tcp).await
        };

        Ok(match tokio::time::timeout(self.timeout, handshake).await {
            Err(_) => Outcome::down(format!(
                "Timed out after {} in the TLS handshake with {}",
                ExactDuration::from(self.timeout),
                self.host
            )),
            Ok(Err(error)) => Outcome::down(format!(
                "The TLS handshake with {} failed: {error}",
                self.host
            )),
            Ok(Ok(stream)) => match stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|chain| chain.first())
            {
                Some(certificate) => match not_after(certificate) {
                    Some(not_after) => self.grade(not_after),
                    None => Outcome::down("The certificate's expiry couldn't be read"),
                },
                None => Outcome::down(format!("{} sent no certificate", self.host)),
            },
        })
    }
}

/// When an X.509 certificate in DER expires: `tbsCertificate.validity.notAfter`.
fn not_after(der: &[u8]) -> Option<Timestamp> {
    let (_, certificate, _) = element(der)?;
    let (_, fields, _) = element(certificate)?;
    let (tag, _, mut rest) = element(fields)?;
    // The version is optional, explicitly tagged `[0]`, then comes the serial number...
    if tag == 0xa0 {
        rest = element(rest)?.2;
    }
    let rest = element(rest)?.2; // signature algorithm
    let rest = element(rest)?.2; // issuer
    let (_, validity, _) = element(rest)?;
    let (_, _, after) = element(validity)?; // notBefore
    let (tag, time, _) = element(after)?;

    let time = std::str::from_utf8(time).ok()?.strip_suffix('Z')?;
    let time = match tag {
        // UTCTime, YYMMDDHHMMSS, whose years run from 1950 to 2049...
        0x17 if time.len() == 12 => {
            let century = if time[..2].parse::<u8>().ok()? >= 50 {
                "19"
            } else {
                "20"
            };
            format!("{century}{time}")
        }
        0x18 if time.len() == 14 => time.to_owned(),
        _ => return None,
    };
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &time[..4],
        &time[4..6],
        &time[6..8],
        &time[8..10],
        &time[10..12],
        &time[12..14]
    )
    .parse()
    .ok()
}

/// The first DER element in `der`: its tag, its contents and what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let bytes = usize::from(first & 0x7f);
        if bytes == 0 || bytes > 4 || rest.len() < bytes {
            return None;
        }
        let length = rest[..bytes]
            .iter()
            .fold(0, |length, &byte| (length << 8) | usize::from(byte));
        (length, &rest[bytes..])
    };
    (rest.len() >= length).then(|| (tag, &rest[..length], &rest[length..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn certificate(not_after: (i32, u8, u8)) -> Vec<u8> {
        let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        params.not_after = rcgen::date_time_ymd(not_after.0, not_after.1, not_after.2);
        let key = rcgen::KeyPair::generate().unwrap();
        params.self_signed(&key).unwrap().der().to_vec()
    }

    #[test]
    fn the_expiry_is_read_from_the_certificate() {
        // UTCTime before 2050, GeneralizedTime from 2050 on...
        assert_eq!(
            not_after(&certificate((2031, 3, 4))),
            Some("2031-03-04T00:00:00Z".parse().unwrap())
        );
        assert_eq!(
            not_after(&certificate((2051, 1, 2))),
            Some("2051-01-02T00:00:00Z".parse().unwrap())
        );
    }

    #[test]
    fn malformed_certificates_have_no_expiry() {
        assert_eq!(not_after(&[]), None);
        assert_eq!(not_after(&[0x30, 0x82, 0xff]), None);
        let certificate = certificate((2031, 3, 4));
        assert_eq!(not_after(&certificate[..40]), None);
    }
}
