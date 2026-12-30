//! Is this address a running Not Another Business System, and can its certificate be trusted?
//!
//! Every request verifies the certificate: against the computer's own certificate authorities
//! and, for a server with a certificate of its own, against the one the person compared.

use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};

use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore,
    SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, aws_lc_rs},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use thiserror::Error;
use ureq::{
    Agent,
    config::ConfigBuilder,
    tls::{RootCerts, TlsConfig, TlsProvider},
    typestate::AgentScope,
    unversioned::{
        resolver::{self, DefaultResolver, ResolvedSocketAddrs},
        transport::{DefaultConnector, NextTimeout},
    },
};

use crate::{address::Address, certificate::Certificate};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ANSWER: u64 = 64 * 1024;

/// A server that proved who it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub release: Option<String>,
    pub maintenance: bool,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum NetworkError {
    #[error("the name was not found")]
    NameNotFound,
    #[error("the server does not answer")]
    NoAnswer,
    /// Not signed by an authority this computer or the person trusts.
    #[error("the certificate is not trusted")]
    Untrusted,
    #[error("the certificate has expired or is not valid yet")]
    Expired,
    #[error("the certificate belongs to another name")]
    WrongName,
    #[error("the certificate cannot be used")]
    BadCertificate,
    /// The sign-in service is not up yet or is being updated.
    #[error("the server is not ready")]
    NotReady,
    #[error("something else answers at this address")]
    NotNabs,
}

/// What the launcher asks a server; replaced in tests of the windows.
pub trait Network: Send + Sync {
    /// Check the server with the computer's authorities and this one. `here`: the server runs
    /// on this computer, whether or not the network knows its name.
    fn check(
        &self,
        address: &Address,
        certificate: Option<&Certificate>,
        here: bool,
    ) -> Result<Found, NetworkError>;

    /// The certificate authority the server presents, for the person to compare. Nothing is
    /// sent to the server and nothing is trusted.
    fn presented(&self, address: &Address) -> Result<Certificate, NetworkError>;
}

pub struct Https;

impl Network for Https {
    fn check(
        &self,
        address: &Address,
        certificate: Option<&Certificate>,
        here: bool,
    ) -> Result<Found, NetworkError> {
        let config = config(certificate)
            .timeout_global(Some(TIMEOUT))
            .max_redirects(0);
        // A proxy cannot reach a server on this computer.
        let config = match here || is_loopback_name(address.host()) {
            true => config.proxy(None),
            false => config,
        }
        .build();
        let agent = Agent::with_parts(config, DefaultConnector::default(), Resolver { here });
        // The sign-in service names its own address: another program or a server set up for
        // another name does not pass.
        let origin = address.url();
        let discovery = get(
            &agent,
            &format!("{origin}/realms/nabs/.well-known/openid-configuration"),
        )
        .map_err(|error| match error {
            NetworkError::NoAnswer if !resolves(address) => NetworkError::NameNotFound,
            error => error,
        })?;
        if discovery["issuer"].as_str() != Some(&format!("{origin}/realms/nabs")) {
            return Err(NetworkError::NotNabs);
        }
        let notice = get(&agent, &format!("{origin}/maintenance.json")).unwrap_or_default();
        let release = get(&agent, &format!("{origin}/release.json")).unwrap_or_default();
        Ok(Found {
            maintenance: notice["on"].as_bool() == Some(true),
            release: release["release"]
                .as_str()
                .filter(|name| {
                    name.len() <= 32 && name.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                })
                .map(str::to_owned),
        })
    }

    fn presented(&self, address: &Address) -> Result<Certificate, NetworkError> {
        presented(address)
    }
}

/// The certificate authorities of the computer, and `extra`.
fn authorities(extra: Option<&Certificate>) -> Vec<CertificateDer<'static>> {
    let mut found = rustls_native_certs::load_native_certs().certs;
    found.extend(extra.map(|certificate| CertificateDer::from(certificate.der().to_vec())));
    found
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

fn config(extra: Option<&Certificate>) -> ConfigBuilder<AgentScope> {
    let roots: Vec<_> = authorities(extra)
        .iter()
        .map(|der| ureq::tls::Certificate::from_der(der).to_owned())
        .collect();
    Agent::config_builder()
        .https_only(true)
        .http_status_as_error(true)
        .user_agent("nabs-launcher")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(provider())
                .root_certs(RootCerts::new_with_certs(&roots))
                .build(),
        )
}

/// For downloads from the project's releases, which GitHub redirects.
pub fn download_agent() -> Agent {
    config(None)
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into()
}

/// Names under `localhost` always mean this computer (RFC 6761), but not every system's
/// resolver knows that; browsers do.
#[derive(Debug)]
struct Resolver {
    here: bool,
}

impl resolver::Resolver for Resolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        if self.here || uri.host().is_some_and(is_loopback_name) {
            let mut found = self.empty();
            found.push(SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                uri.port_u16().unwrap_or(443),
            )));
            return Ok(found);
        }
        DefaultResolver::default().resolve(uri, config, timeout)
    }
}

fn is_loopback_name(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

fn get(agent: &Agent, url: &str) -> Result<serde_json::Value, NetworkError> {
    let mut answer = agent.get(url).call().map_err(|error| failure(&error))?;
    let text = answer
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(|_| NetworkError::NotNabs)?;
    serde_json::from_str(&text).map_err(|_| NetworkError::NotNabs)
}

fn failure(error: &ureq::Error) -> NetworkError {
    match error {
        ureq::Error::HostNotFound => NetworkError::NameNotFound,
        ureq::Error::StatusCode(500..=599) => NetworkError::NotReady,
        ureq::Error::StatusCode(_) | ureq::Error::Protocol(_) | ureq::Error::Http(_) => {
            NetworkError::NotNabs
        }
        ureq::Error::Rustls(error) => tls_failure(error),
        ureq::Error::Io(error) => io_failure(error),
        _ => NetworkError::NoAnswer,
    }
}

/// TLS errors reach us wrapped in I/O errors.
fn io_failure(error: &io::Error) -> NetworkError {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        Some(error) => tls_failure(error),
        None => NetworkError::NoAnswer,
    }
}

fn tls_failure(error: &rustls::Error) -> NetworkError {
    use CertificateError as C;
    match error {
        rustls::Error::InvalidCertificate(error) => match error {
            // A renewed authority has the old name but another key.
            C::UnknownIssuer | C::BadSignature => NetworkError::Untrusted,
            C::Expired
            | C::ExpiredContext { .. }
            | C::NotValidYet
            | C::NotValidYetContext { .. } => NetworkError::Expired,
            C::NotValidForName | C::NotValidForNameContext { .. } => NetworkError::WrongName,
            _ => NetworkError::BadCertificate,
        },
        // Our server ends the handshake when asked for a name it does not have, such as its IP.
        rustls::Error::AlertReceived(_) => NetworkError::WrongName,
        _ => NetworkError::NotNabs,
    }
}

/// Reads the certificates a server presents and then ends the handshake: this verifier never
/// accepts anything, so no data is ever exchanged over such a connection.
#[derive(Debug, Default)]
struct Refuse(Mutex<Vec<CertificateDer<'static>>>);

const REFUSED: rustls::Error =
    rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure);

impl ServerCertVerifier for Refuse {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if let Ok(mut chain) = self.0.lock() {
            *chain = std::iter::once(end_entity)
                .chain(intermediates)
                .map(|der| der.clone().into_owned())
                .collect();
        }
        Err(REFUSED)
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(REFUSED)
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(REFUSED)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn presented(address: &Address) -> Result<Certificate, NetworkError> {
    let name = ServerName::try_from(address.host().to_owned())
        .map_err(|_| NetworkError::BadCertificate)?;
    let refuse = Arc::new(Refuse::default());
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| NetworkError::BadCertificate)?
        .dangerous()
        .with_custom_certificate_verifier(refuse.clone())
        .with_no_client_auth();
    let mut connection = ClientConnection::new(Arc::new(config), name.clone())
        .map_err(|_| NetworkError::BadCertificate)?;
    let mut stream = connect(address)?;
    // Ends with the refusal above, or because the other side speaks no TLS.
    while connection.is_handshaking() && connection.complete_io(&mut stream).is_ok() {}
    let _ = stream.flush();
    let chain = refuse
        .0
        .lock()
        .map(|chain| chain.clone())
        .unwrap_or_default();
    let (leaf, rest) = chain.split_first().ok_or(NetworkError::NotNabs)?;
    let authority = rest.last().ok_or(NetworkError::BadCertificate)?;
    // Show a code only for an authority that really vouches for this server.
    let mut roots = RootCertStore::empty();
    roots
        .add(authority.clone())
        .map_err(|_| NetworkError::BadCertificate)?;
    WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
        .build()
        .map_err(|_| NetworkError::BadCertificate)?
        .verify_server_cert(leaf, rest, &name, &[], UnixTime::now())
        .map_err(|error| match tls_failure(&error) {
            NetworkError::Untrusted => NetworkError::BadCertificate,
            other => other,
        })?;
    Ok(Certificate::new(authority.to_vec()))
}

/// Whether this computer finds the name, as its browsers would.
pub fn resolves(address: &Address) -> bool {
    is_loopback_name(address.host())
        || (address.host(), address.port())
            .to_socket_addrs()
            .is_ok_and(|mut found| found.next().is_some())
}

fn connect(address: &Address) -> Result<impl Read + Write, NetworkError> {
    let host = match is_loopback_name(address.host()) {
        true => "localhost",
        false => address.host(),
    };
    let targets = (host, address.port())
        .to_socket_addrs()
        .map_err(|_| NetworkError::NameNotFound)?;
    for target in targets {
        if let Ok(stream) = TcpStream::connect_timeout(&target, TIMEOUT) {
            let limited = stream
                .set_read_timeout(Some(TIMEOUT))
                .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)));
            if limited.is_ok() {
                return Ok(stream);
            }
        }
    }
    Err(NetworkError::NoAnswer)
}

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, thread};

    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
    use rustls::{ServerConfig, ServerConnection, pki_types::PrivateKeyDer};

    use super::*;

    struct Site {
        address: Address,
        authority: Certificate,
    }

    /// A small HTTPS server on loopback with a certificate for `name` from its own authority.
    fn site(name: &str, answer: impl Fn(&Address, &str) -> String + Send + 'static) -> Site {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        let authority = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        let key = KeyPair::generate().unwrap();
        let leaf = CertificateParams::new(vec![name.to_owned()])
            .unwrap()
            .signed_by(&key, &authority)
            .unwrap();
        let config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone(), authority.der().clone()],
                PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Address::new("localhost", listener.local_addr().unwrap().port()).unwrap();
        let own = address.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut connection = ServerConnection::new(config.clone()).unwrap();
                let mut stream = stream.unwrap();
                let mut tls = rustls::Stream::new(&mut connection, &mut stream);
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    match tls.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                let request = String::from_utf8(request).unwrap();
                let Some(path) = request.split(' ').nth(1) else {
                    continue;
                };
                let _ = tls.write_all(answer(&own, path).as_bytes());
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        Site {
            address,
            authority: Certificate::new(authority.der().to_vec()),
        }
    }

    fn json(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn nabs(address: &Address, path: &str) -> String {
        match path {
            "/realms/nabs/.well-known/openid-configuration" => {
                json(&format!(r#"{{"issuer":"{}/realms/nabs"}}"#, address.url()))
            }
            "/release.json" => json(r#"{"release":"2026.12.30.2"}"#),
            _ => json(r#"{"on":false}"#),
        }
    }

    #[test]
    fn a_server_is_accepted_only_with_the_certificate_the_person_compared() {
        let site = site("localhost", nabs);
        assert_eq!(
            Https.check(&site.address, None, false),
            Err(NetworkError::Untrusted)
        );
        let presented = Https.presented(&site.address).unwrap();
        assert_eq!(presented, site.authority);
        assert_eq!(
            Https.check(&site.address, Some(&presented), false),
            Ok(Found {
                release: Some("2026.12.30.2".into()),
                maintenance: false
            })
        );
    }

    #[test]
    fn another_server_cannot_take_the_place_of_a_trusted_one() {
        let trusted = site("localhost", nabs);
        let other = site("localhost", nabs);
        assert_eq!(
            Https.check(&other.address, Some(&trusted.authority), false),
            Err(NetworkError::Untrusted)
        );
    }

    #[test]
    fn a_certificate_for_another_name_is_refused_even_when_trusted() {
        let site = site("nabs.example.com", nabs);
        assert_eq!(
            Https.check(&site.address, Some(&site.authority), false),
            Err(NetworkError::WrongName)
        );
        assert_eq!(Https.presented(&site.address), Err(NetworkError::WrongName));
    }

    #[test]
    fn something_else_is_not_taken_for_a_server() {
        let foreign = site("localhost", |_, _| json("<html>router</html>"));
        assert_eq!(
            Https.check(&foreign.address, Some(&foreign.authority), false),
            Err(NetworkError::NotNabs)
        );
        let renamed = site("localhost", |_, _| {
            json(r#"{"issuer":"https://nabs.example.com/realms/nabs"}"#)
        });
        assert_eq!(
            Https.check(&renamed.address, Some(&renamed.authority), false),
            Err(NetworkError::NotNabs)
        );
        let redirect = site("localhost", |_, _| {
            "HTTP/1.1 302 Found\r\nLocation: https://example.com/\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
                .into()
        });
        assert_eq!(
            Https.check(&redirect.address, Some(&redirect.authority), false),
            Err(NetworkError::NotNabs)
        );
    }

    #[test]
    fn a_starting_server_is_not_ready() {
        let starting = site("localhost", |_, _| {
            "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
        });
        assert_eq!(
            Https.check(&starting.address, Some(&starting.authority), false),
            Err(NetworkError::NotReady)
        );
    }

    #[test]
    fn a_server_on_this_computer_is_checked_under_its_name_in_the_network() {
        let site = site("nabs-shop.example.com", |_, path| {
            let address = Address::new("nabs-shop.example.com", 1).unwrap();
            nabs(&address, path)
        });
        let named = Address::new("nabs-shop.example.com", site.address.port()).unwrap();
        // The answer names another port, so this is only "not NABS": the name and the
        // certificate were fine.
        assert_eq!(
            Https.check(&named, Some(&site.authority), true),
            Err(NetworkError::NotNabs)
        );
        assert_eq!(
            Https.check(&named, None, true),
            Err(NetworkError::Untrusted)
        );
    }

    #[test]
    fn a_stopped_server_does_not_answer() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let address = Address::new("localhost", port).unwrap();
        assert_eq!(
            Https.check(&address, None, false),
            Err(NetworkError::NoAnswer)
        );
        assert_eq!(Https.presented(&address), Err(NetworkError::NoAnswer));
    }
}
