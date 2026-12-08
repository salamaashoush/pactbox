//! A node's own TLS identity, as Chainweb makes one when none is configured
//! (`P2P.Peer.getPeerCertificate`, `Network.X509.SelfSigned`): an Ed25519
//! key and a self-signed X.509 v3 certificate for the node's hostname,
//! serial 1, valid for 365 days from its creation, with Chainweb's key
//! usages, extended key usages (server and client authentication) and
//! basic constraints (a CA with path length 0). The node's peer id is the
//! certificate's SHA-256 fingerprint.
//!
//! Chainweb makes a new one on every start unless the operator gives one;
//! here it is written next to the node's data on first start and read back
//! after, so the node keeps its peer id and the peers that know it keep
//! trusting it.

use std::fs;
use std::io;
use std::path::Path;

use pactbox_crypto::{decode_base64, ed25519_public_key, ed25519_sign, encode_base64, generate_ed25519_keypair};
use pactbox_value::time::Time;

use crate::peer::PeerId;
use crate::tls::fingerprint;

const CERTIFICATE_FILE: &str = "peer-certificate.pem";
const KEY_FILE: &str = "peer-key.pem";
const VALID_DAYS: i64 = 365;
const MICROS_PER_DAY: i64 = 86_400 * 1_000_000;

/// The object identifiers the certificate names, DER-encoded.
mod oid {
  /// 1.3.101.112, Ed25519.
  pub(super) const ED25519: &[u8] = &[0x2b, 0x65, 0x70];
  /// 2.5.4.3, the common name.
  pub(super) const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
  /// 2.5.29.15.
  pub(super) const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
  /// 2.5.29.37.
  pub(super) const EXTENDED_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
  /// 2.5.29.19.
  pub(super) const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
  /// 1.3.6.1.5.5.7.3.1.
  pub(super) const SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
  /// 1.3.6.1.5.5.7.3.2.
  pub(super) const CLIENT_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];
}

/// A DER element: its tag, then its length in the shortest form.
fn der(tag: u8, content: &[u8]) -> Vec<u8> {
  let mut out = vec![tag];
  let len = content.len();
  if len < 0x80 {
    out.push(u8::try_from(len).unwrap_or(0));
  } else {
    let bytes: Vec<u8> = len.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
    out.push(0x80 | u8::try_from(bytes.len()).unwrap_or(0));
    out.extend(bytes);
  }
  out.extend_from_slice(content);
  out
}

fn sequence(items: &[Vec<u8>]) -> Vec<u8> {
  der(0x30, &items.concat())
}

fn algorithm() -> Vec<u8> {
  sequence(&[der(0x06, oid::ED25519)])
}

/// `CN=<hostname>`, a UTF-8 string as hs-x509 writes one.
fn name(hostname: &str) -> Vec<u8> {
  let attribute = sequence(&[der(0x06, oid::COMMON_NAME), der(0x0c, hostname.as_bytes())]);
  sequence(&[der(0x31, &attribute)])
}

/// `UTCTime` through 2049, `GeneralizedTime` after, as RFC 5280 asks.
fn time(micros: i64) -> Vec<u8> {
  let t = Time::from_posix_micros(micros);
  if t.format("%Y").as_str() < "2050" {
    der(0x17, t.format("%y%m%d%H%M%SZ").as_bytes())
  } else {
    der(0x18, t.format("%Y%m%d%H%M%SZ").as_bytes())
  }
}

fn extension(id: &[u8], value: &[u8]) -> Vec<u8> {
  sequence(&[der(0x06, id), der(0x04, value)])
}

fn extensions() -> Vec<u8> {
  // digitalSignature, nonRepudiation, keyEncipherment, dataEncipherment,
  // keyAgreement and keyCertSign: bits 0 to 5, two unused.
  let key_usage = der(0x03, &[0x02, 0xfc]);
  let purposes = sequence(&[der(0x06, oid::SERVER_AUTH), der(0x06, oid::CLIENT_AUTH)]);
  let constraints = sequence(&[der(0x01, &[0xff]), der(0x02, &[0x00])]);
  der(
    0xa3,
    &sequence(&[
      extension(oid::KEY_USAGE, &key_usage),
      extension(oid::EXTENDED_KEY_USAGE, &purposes),
      extension(oid::BASIC_CONSTRAINTS, &constraints),
    ]),
  )
}

fn pem(label: &str, der: &[u8]) -> String {
  let text = encode_base64(der);
  let mut out = format!("-----BEGIN {label}-----\n");
  for line in text.as_bytes().chunks(64) {
    out.push_str(&String::from_utf8_lossy(line));
    out.push('\n');
  }
  out.push_str("-----END ");
  out.push_str(label);
  out.push_str("-----\n");
  out
}

fn from_pem(label: &str, text: &str) -> Option<Vec<u8>> {
  let begin = format!("-----BEGIN {label}-----");
  let end = format!("-----END {label}-----");
  let body = text.split_once(&begin)?.1.split_once(&end)?.0;
  let joined: String = body.split_whitespace().collect();
  decode_base64(joined.as_bytes()).ok()
}

/// The PKCS #8 prefix of an Ed25519 private key (RFC 8410), before its
/// 32-byte seed.
const PKCS8_ED25519: [u8; 16] = [
  0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// A node's key and its self-signed certificate.
#[derive(Clone)]
pub struct Identity {
  certificate: Vec<u8>,
  secret: [u8; 32],
}

impl std::fmt::Debug for Identity {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "Identity({})", self.peer_id())
  }
}

impl Identity {
  /// A fresh key and certificate for `hostname`, valid from `now`
  /// (microseconds since the POSIX epoch) for 365 days.
  ///
  /// # Errors
  ///
  /// The operating system's random source failing.
  pub fn generate(hostname: &str, now: i64) -> Result<Self, String> {
    let keys = generate_ed25519_keypair().map_err(|e| e.to_string())?;
    Ok(Self::with_key(keys.secret, hostname, now))
  }

  fn with_key(secret: [u8; 32], hostname: &str, now: i64) -> Self {
    let public = ed25519_public_key(&secret);
    let mut key_bits = vec![0];
    key_bits.extend_from_slice(&public);
    let tbs = sequence(&[
      der(0xa0, &der(0x02, &[0x02])),
      der(0x02, &[0x01]),
      algorithm(),
      name(hostname),
      sequence(&[time(now), time(now.saturating_add(VALID_DAYS * MICROS_PER_DAY))]),
      name(hostname),
      sequence(&[algorithm(), der(0x03, &key_bits)]),
      extensions(),
    ]);
    let mut signature = vec![0];
    signature.extend_from_slice(&ed25519_sign(&secret, &tbs));
    let certificate = sequence(&[tbs, algorithm(), der(0x03, &signature)]);
    Self { certificate, secret }
  }

  /// The identity kept in `dir`, made for `hostname` and written there if
  /// there is none.
  ///
  /// # Errors
  ///
  /// The files failing to read or write, files that are not an identity,
  /// or the random source failing.
  pub fn load_or_create(dir: &Path, hostname: &str, now: i64) -> io::Result<Self> {
    let (cert_path, key_path) = (dir.join(CERTIFICATE_FILE), dir.join(KEY_FILE));
    if cert_path.exists() {
      let (cert, key) = (fs::read_to_string(&cert_path)?, fs::read_to_string(&key_path)?);
      return Self::from_pem(&cert, &key).ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::InvalidData,
          format!("{} is not a certificate and key", dir.display()),
        )
      });
    }
    let identity = Self::generate(hostname, now).map_err(io::Error::other)?;
    fs::create_dir_all(dir)?;
    fs::write(&key_path, identity.key_pem())?;
    fs::write(&cert_path, identity.certificate_pem())?;
    Ok(identity)
  }

  /// An identity from its certificate and PKCS #8 key in PEM.
  #[must_use]
  pub fn from_pem(certificate: &str, key: &str) -> Option<Self> {
    let certificate = from_pem("CERTIFICATE", certificate)?;
    let key = from_pem("PRIVATE KEY", key)?;
    let seed = key.strip_prefix(&PKCS8_ED25519[..])?;
    Some(Self {
      certificate,
      secret: seed.try_into().ok()?,
    })
  }

  /// The certificate, DER.
  #[must_use]
  pub fn certificate(&self) -> &[u8] {
    &self.certificate
  }

  /// The private key, PKCS #8 DER.
  #[must_use]
  pub fn key(&self) -> Vec<u8> {
    [&PKCS8_ED25519[..], &self.secret].concat()
  }

  #[must_use]
  pub fn peer_id(&self) -> PeerId {
    fingerprint(&self.certificate)
  }

  #[must_use]
  pub fn certificate_pem(&self) -> String {
    pem("CERTIFICATE", &self.certificate)
  }

  #[must_use]
  pub fn key_pem(&self) -> String {
    pem("PRIVATE KEY", &self.key())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// 2026-11-26T00:00:00Z.
  const NOW: i64 = 1_795_651_200_000_000;

  #[test]
  fn the_certificate_is_chainwebs_self_signed_one() {
    let identity = Identity::with_key([9; 32], "node.example.com", NOW);
    let cert = identity.certificate();
    // The signature covers the to-be-signed part with the key it names.
    // The certificate's header, then the to-be-signed part's: tag and a
    // length of one or two bytes.
    let header = |at: usize| match cert[at + 1] {
      0x81 => (3, usize::from(cert[at + 2])),
      0x82 => (4, usize::from(cert[at + 2]) << 8 | usize::from(cert[at + 3])),
      n => (2, usize::from(n)),
    };
    let (outer, _) = header(0);
    let (inner, len) = header(outer);
    let start = outer;
    let len = inner + len;
    let tbs = &cert[start..start + len];
    let signature: [u8; 64] = cert[cert.len() - 64..].try_into().expect("64 bytes");
    let public = ed25519_public_key(&[9; 32]);
    assert!(pactbox_crypto::verify_ed25519(&public, tbs, &signature));
    let contains = |needle: &[u8]| cert.windows(needle.len()).any(|w| w == needle);
    assert!(contains(b"node.example.com"));
    assert!(contains(b"261126000000Z") && contains(b"271126000000Z"));
    assert!(contains(&public));
    // The PEM files read back to the same identity, and so the same id.
    let again = Identity::from_pem(&identity.certificate_pem(), &identity.key_pem()).expect("an identity");
    assert_eq!(again.certificate(), cert);
    assert_eq!(again.peer_id(), identity.peer_id());
    assert_eq!(again.key(), identity.key());
  }

  #[test]
  fn an_identity_is_kept() {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-sync-identity-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let first = Identity::load_or_create(&dir, "node.example.com", NOW).expect("made");
    let second = Identity::load_or_create(&dir, "other.example.com", NOW + 1).expect("read");
    assert_eq!(first.peer_id(), second.peer_id());
    let _ = fs::remove_dir_all(&dir);
  }
}
