//! TLS to peers as Chainweb verifies it (`TlsSecure True`, `P2P.Peer`,
//! `Network.X509.SelfSigned`): a peer with a peer id must present the
//! certificate whose SHA-256 fingerprint the id is, self-signed or not; a
//! peer without one must present a certificate a public authority signed
//! for its name. The handshake's signature is checked against the presented
//! certificate's key either way.
//!
//! ureq takes its TLS from a connector, so a peer's agent gets one built on
//! a rustls configuration with this verifier.
//!
//! A node serves its own P2P API with its [`Identity`] and asks no client
//! for a certificate, as Chainweb's servers do.

use std::fmt;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
  CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, ServerConfig,
  SignatureScheme, StreamOwned,
};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
  Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, TcpConnector, Transport, TransportAdapter,
};

use crate::certificate::Identity;
use crate::peer::{PeerId, PeerInfo};

/// A peer that does not accept a connection by then is taken as down.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The SHA-256 fingerprint of a DER certificate: a peer id.
#[must_use]
pub fn fingerprint(der: &[u8]) -> PeerId {
  PeerId(kda_pact_crypto::sha256(der))
}

/// Checks a peer's certificate against its peer id, or with no id against
/// the public authorities.
#[derive(Debug)]
pub struct PeerVerifier {
  pinned: Option<PeerId>,
  public: Arc<WebPkiServerVerifier>,
  provider: Arc<CryptoProvider>,
}

impl PeerVerifier {
  /// # Errors
  ///
  /// The public authorities' verifier failing to build.
  pub fn new(pinned: Option<PeerId>) -> Result<Self, rustls::Error> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let roots = RootCertStore {
      roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let public = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
      .build()
      .map_err(|e| rustls::Error::General(e.to_string()))?;
    Ok(Self {
      pinned,
      public,
      provider,
    })
  }
}

impl ServerCertVerifier for PeerVerifier {
  fn verify_server_cert(
    &self,
    end_entity: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    server_name: &ServerName<'_>,
    ocsp_response: &[u8],
    now: UnixTime,
  ) -> Result<ServerCertVerified, rustls::Error> {
    match self.pinned {
      Some(id) if fingerprint(end_entity) == id => Ok(ServerCertVerified::assertion()),
      Some(_) => Err(rustls::Error::InvalidCertificate(
        CertificateError::ApplicationVerificationFailure,
      )),
      None => self
        .public
        .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now),
    }
  }

  fn verify_tls12_signature(
    &self,
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
  }

  fn verify_tls13_signature(
    &self,
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, rustls::Error> {
    rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
  }

  fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
    self.provider.signature_verification_algorithms.supported_schemes()
  }
}

/// An agent for one peer: plain TCP for `http`, TLS with the peer's
/// verifier for `https`.
///
/// # Errors
///
/// The TLS configuration failing to build.
pub fn peer_agent(peer: &PeerInfo, timeout: Duration) -> Result<ureq::Agent, rustls::Error> {
  let verifier = PeerVerifier::new(peer.id)?;
  let tls = ClientConfig::builder_with_provider(Arc::clone(&verifier.provider))
    .with_safe_default_protocol_versions()?
    .dangerous()
    .with_custom_certificate_verifier(Arc::new(verifier))
    .with_no_client_auth();
  let config = ureq::Agent::config_builder()
    .http_status_as_error(false)
    .timeout_connect(Some(CONNECT_TIMEOUT))
    .timeout_global(Some(timeout))
    .build();
  let connector = ().chain(TcpConnector::default()).chain(PeerTls(Arc::new(tls)));
  Ok(ureq::Agent::with_parts(config, connector, DefaultResolver::default()))
}

/// The TLS a node serves its P2P API with: its own certificate, HTTP/1.1,
/// no client certificates.
///
/// # Errors
///
/// A key rustls cannot use.
pub fn server_config(identity: &Identity) -> Result<Arc<ServerConfig>, rustls::Error> {
  let mut config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(
      vec![CertificateDer::from(identity.certificate().to_vec())],
      PrivateKeyDer::Pkcs8(identity.key().into()),
    )?;
  config.alpn_protocols = vec![b"http/1.1".to_vec()];
  Ok(Arc::new(config))
}

struct PeerTls(Arc<ClientConfig>);

impl fmt::Debug for PeerTls {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("PeerTls")
  }
}

impl<In: Transport> Connector<In> for PeerTls {
  type Out = Either<In, TlsTransport>;

  fn connect(&self, details: &ConnectionDetails<'_>, chained: Option<In>) -> Result<Option<Self::Out>, ureq::Error> {
    let Some(transport) = chained else {
      return Ok(None);
    };
    if !details.needs_tls() || transport.is_tls() {
      return Ok(Some(Either::A(transport)));
    }
    let host = details
      .uri
      .host()
      .ok_or(ureq::Error::Tls("no host to verify"))?
      .trim_start_matches('[')
      .trim_end_matches(']');
    let name = ServerName::try_from(host)
      .map_err(|_| ureq::Error::Tls("not a host name"))?
      .to_owned();
    let mut conn = ClientConnection::new(Arc::clone(&self.0), name)?;
    let mut sock = TransportAdapter::new(transport.boxed(), Arc::clone(&details.current_time));
    sock.set_timeout(details.timeout);
    conn.complete_io(&mut sock)?;
    Ok(Some(Either::B(TlsTransport {
      buffers: LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size()),
      stream: StreamOwned { conn, sock },
    })))
  }
}

struct TlsTransport {
  buffers: LazyBuffers,
  stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl fmt::Debug for TlsTransport {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("TlsTransport")
  }
}

impl Transport for TlsTransport {
  fn buffers(&mut self) -> &mut dyn Buffers {
    &mut self.buffers
  }

  fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
    self.stream.get_mut().set_timeout(timeout);
    let output = &self.buffers.output()[..amount];
    self.stream.write_all(output)?;
    Ok(())
  }

  fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
    self.stream.get_mut().set_timeout(timeout);
    let input = self.buffers.input_append_buf();
    let amount = self.stream.read(input)?;
    self.buffers.input_appended(amount);
    Ok(amount > 0)
  }

  fn is_open(&mut self) -> bool {
    self.stream.get_mut().get_mut().is_open()
  }

  fn is_tls(&self) -> bool {
    true
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_pinned_peer_must_present_its_certificate() {
    let cert = CertificateDer::from(b"a certificate, as far as the pin is concerned".to_vec());
    let other = CertificateDer::from(b"another certificate".to_vec());
    let name = ServerName::try_from("198.51.100.29").expect("an address");
    let verifier = PeerVerifier::new(Some(fingerprint(&cert))).expect("a verifier");
    assert!(
      verifier
        .verify_server_cert(&cert, &[], &name, &[], UnixTime::now())
        .is_ok()
    );
    assert_eq!(
      verifier
        .verify_server_cert(&other, &[], &name, &[], UnixTime::now())
        .err(),
      Some(rustls::Error::InvalidCertificate(
        CertificateError::ApplicationVerificationFailure
      ))
    );
    // Without a pin a certificate must chain to a public authority, which
    // these bytes do not.
    let public = PeerVerifier::new(None).expect("a verifier");
    assert!(
      public
        .verify_server_cert(&cert, &[], &name, &[], UnixTime::now())
        .is_err()
    );
  }

  #[test]
  fn a_fingerprint_is_sha256() {
    assert_eq!(
      fingerprint(b"abc").to_string(),
      "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0"
    );
  }
}
