//! COSE public keys as Pact's WebAuthn signers carry them: a CBOR map read
//! in a fixed key order with canonical (shortest-form) heads, as cborg's
//! canonical decoders read it. Bytes after the map are ignored.

/// A WebAuthn public key Pact accepts: Ed25519 (COSE algorithm -8) or
/// ECDSA with SHA-256 (-7). An ES256 key may sit on P-256, P-384 or P-521,
/// because the reference checks the algorithm and the curve apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebAuthnPublicKey {
  Ed25519([u8; 32]),
  EcdsaSha256(EcdsaKey),
}

/// A validated uncompressed point on one of the NIST curves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EcdsaKey {
  pub(super) curve: EcCurve,
  pub(super) sec1: Vec<u8>,
}

impl EcdsaKey {
  #[must_use]
  pub const fn curve(&self) -> EcCurve {
    self.curve
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EcCurve {
  P256,
  P384,
  P521,
}

impl EcCurve {
  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::P256 => "P-256",
      Self::P384 => "P-384",
      Self::P521 => "P-521",
    }
  }
}

const ALG_EDDSA: i128 = -8;
const ALG_ES256: i128 = -7;
const KTY_OKP: i128 = 1;
const KTY_EC2: i128 = 2;

/// The COSE key of an Ed25519 public key, in the canonical order the
/// parser reads.
#[must_use]
pub fn encode_webauthn_ed25519_key(public: &[u8; 32]) -> Vec<u8> {
  // map(4) {1: 1 (OKP), 3: -8 (EdDSA), -1: 6 (Ed25519), -2: bytes(32)}
  let mut out = vec![0xa4, 0x01, 0x01, 0x03, 0x27, 0x20, 0x06, 0x21, 0x58, 0x20];
  out.extend_from_slice(public);
  out
}

/// Parses the CBOR encoding of a COSE key, accepting the keys Pact accepts.
#[must_use]
pub fn parse_webauthn_public_key(bytes: &[u8]) -> Option<WebAuthnPublicKey> {
  let mut cbor = Reader { bytes };
  let entries = cbor.map_len()?;
  cbor.expect_int(1)?;
  let kty = cbor.int()?;
  cbor.expect_int(3)?;
  match cbor.int()? {
    ALG_EDDSA if kty == KTY_OKP && entries == 4 => {
      cbor.expect_int(-1)?;
      cbor.expect_int(6)?;
      cbor.expect_int(-2)?;
      Some(WebAuthnPublicKey::Ed25519(cbor.bytes()?.try_into().ok()?))
    },
    ALG_ES256 if kty == KTY_EC2 && entries == 5 => {
      cbor.expect_int(-1)?;
      let curve = cbor.int()?;
      cbor.expect_int(-2)?;
      let x = cbor.bytes()?;
      cbor.expect_int(-3)?;
      let y = cbor.bytes()?;
      let (curve, size) = match curve {
        1 => (EcCurve::P256, 32),
        2 => (EcCurve::P384, 48),
        3 => (EcCurve::P521, 66),
        _ => return None,
      };
      if x.len() != size || y.len() != size {
        return None;
      }
      let key = EcdsaKey {
        curve,
        sec1: [&[0x04], x, y].concat(),
      };
      let on_curve = match curve {
        EcCurve::P256 => p256::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1).is_ok(),
        #[cfg(feature = "webauthn-p384-p521")]
        EcCurve::P384 => p384::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1).is_ok(),
        #[cfg(feature = "webauthn-p384-p521")]
        EcCurve::P521 => p521::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1).is_ok(),
        // Kept, so that verifying reports the curve rather than a key it
        // cannot read.
        #[cfg(not(feature = "webauthn-p384-p521"))]
        EcCurve::P384 | EcCurve::P521 => true,
      };
      if !on_curve {
        return None;
      }
      Some(WebAuthnPublicKey::EcdsaSha256(key))
    },
    _ => None,
  }
}

struct Reader<'a> {
  bytes: &'a [u8],
}

impl<'a> Reader<'a> {
  fn take(&mut self, n: usize) -> Option<&'a [u8]> {
    if self.bytes.len() < n {
      return None;
    }
    let (head, rest) = self.bytes.split_at(n);
    self.bytes = rest;
    Some(head)
  }

  /// A definite-length head of the given major type in its shortest form.
  fn head(&mut self, major: u8) -> Option<u64> {
    let &[initial] = self.take(1)? else { return None };
    if initial >> 5 != major {
      return None;
    }
    let (value, minimum) = match initial & 0x1f {
      info @ 0..=23 => return Some(u64::from(info)),
      24 => (u64::from(self.take(1)?[0]), 24),
      25 => (u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?)), 0x100),
      26 => (u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?)), 0x1_0000),
      27 => (u64::from_be_bytes(self.take(8)?.try_into().ok()?), 0x1_0000_0000),
      _ => return None,
    };
    (value >= minimum).then_some(value)
  }

  fn int(&mut self) -> Option<i128> {
    let major = self.bytes.first()? >> 5;
    let value = i128::from(self.head(major)?);
    // cborg decodes into a 64-bit Int and fails outside its range.
    match major {
      0 if value <= i128::from(i64::MAX) => Some(value),
      1 if value <= i128::from(i64::MAX) => Some(-1 - value),
      _ => None,
    }
  }

  fn expect_int(&mut self, expected: i128) -> Option<()> {
    (self.int()? == expected).then_some(())
  }

  fn bytes(&mut self) -> Option<&'a [u8]> {
    let len = self.head(2)?;
    self.take(usize::try_from(len).ok()?)
  }

  fn map_len(&mut self) -> Option<u64> {
    self.head(5)
  }
}
