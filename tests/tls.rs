//! The TLS probe against a local listener, with certificates made for each test by a test CA.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;

use laravel::testing::prelude::*;
use laravel_uptime::{Probe, TlsProbe, Verdict};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::ServerConfig;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

struct Ca {
    params: CertificateParams,
    key: KeyPair,
    der: Vec<u8>,
}

fn ca() -> Ca {
    let mut params = CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let key = KeyPair::generate().unwrap();
    let der = params.self_signed(&key).unwrap().der().to_vec();
    Ca { params, key, der }
}

/// A certificate for `localhost` that the CA signs, expiring `days` from the app's today.
fn leaf(ca: &Ca, days: i64) -> (Vec<u8>, Vec<u8>) {
    let expiry = laravel::now().date().saturating_add(days.days());
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    params.not_after = rcgen::date_time_ymd(
        i32::from(expiry.year()),
        u8::try_from(expiry.month()).unwrap(),
        u8::try_from(expiry.day()).unwrap(),
    );
    let key = KeyPair::generate().unwrap();
    let issuer = Issuer::from_params(&ca.params, &ca.key);
    let certificate = params.signed_by(&key, &issuer).unwrap();
    (certificate.der().to_vec(), key.serialize_der())
}

/// Serve TLS with this certificate on a local port, until the test ends.
async fn serve((certificate, key): (Vec<u8>, Vec<u8>)) -> SocketAddr {
    let provider = CryptoProvider::get_default().unwrap().clone();
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate)],
            PrivateKeyDer::try_from(key).unwrap(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let _ = acceptor.accept(socket).await;
            });
        }
    });
    address
}

fn probe(ca: &Ca, address: SocketAddr) -> TlsProbe {
    TlsProbe::new("127.0.0.1")
        .port(address.port())
        .trust(ca.der.clone())
}

#[laravel::test(app = common::create)]
async fn a_certificate_far_from_expiry_is_up(_app: Application) {
    let ca = ca();
    let address = serve(leaf(&ca, 60)).await;

    let outcome = TlsProbe::new("localhost")
        .port(address.port())
        .trust(ca.der.clone())
        .check()
        .await
        .unwrap();

    assert_eq!(outcome.verdict, Verdict::Up, "{outcome:?}");
    assert!(
        outcome
            .message
            .unwrap()
            .starts_with("The certificate expires in 59 days")
    );
}

#[laravel::test(app = common::create)]
async fn a_certificate_close_to_expiry_is_degraded(_app: Application) {
    let ca = ca();
    let address = serve(leaf(&ca, 5)).await;

    let soon = TlsProbe::new("localhost")
        .port(address.port())
        .trust(ca.der.clone());
    let outcome = soon.check().await.unwrap();
    assert_eq!(outcome.verdict, Verdict::Degraded, "{outcome:?}");
    assert!(
        outcome
            .message
            .unwrap()
            .starts_with("The certificate expires in 4 days")
    );

    let relaxed = soon.warn_days(3).check().await.unwrap();
    assert_eq!(relaxed.verdict, Verdict::Up);
}

#[laravel::test(app = common::create)]
async fn an_expired_certificate_is_down(_app: Application) {
    let ca = ca();
    let address = serve(leaf(&ca, -2)).await;

    let outcome = TlsProbe::new("localhost")
        .port(address.port())
        .trust(ca.der.clone())
        .check()
        .await
        .unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
    let message = outcome.message.unwrap();
    assert!(
        message.starts_with("The TLS handshake with localhost failed"),
        "{message}"
    );
    assert!(message.contains("expired"), "{message}");
}

#[laravel::test(app = common::create)]
async fn an_untrusted_or_misnamed_certificate_is_down(_app: Application) {
    let ca = ca();
    let address = serve(leaf(&ca, 60)).await;

    let untrusted = TlsProbe::new("localhost")
        .port(address.port())
        .check()
        .await
        .unwrap();
    assert_eq!(untrusted.verdict, Verdict::Down);
    assert!(untrusted.message.unwrap().contains("UnknownIssuer"));

    // The certificate names `localhost`, not the IP address...
    let misnamed = probe(&ca, address).check().await.unwrap();
    assert_eq!(misnamed.verdict, Verdict::Down);
}

#[laravel::test(app = common::create)]
async fn a_closed_port_is_down(_app: Application) {
    let closed = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();

    let outcome = TlsProbe::new("localhost")
        .port(closed.port())
        .check()
        .await
        .unwrap();

    assert_eq!(outcome.verdict, Verdict::Down);
}
