use std::fmt;

use blake2::Blake2b;
use blake2::digest::Digest;
use blake2::digest::consts::U32;

use crate::base64::{decode_base64url, encode_base64url};

/// A Pact hash: a 32-byte Blake2b-256 digest, written as unpadded base64url.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PactHash([u8; 32]);

impl PactHash {
  /// Hashes `bytes` as the `hash` native does. A string argument is hashed
  /// as its UTF-8 bytes; any other value is hashed as the reference's stable
  /// JSON encoding of it, which the caller must produce.
  #[must_use]
  pub fn of(bytes: &[u8]) -> Self {
    Self(blake2b_256(bytes))
  }

  #[must_use]
  pub const fn from_bytes(bytes: [u8; 32]) -> Self {
    Self(bytes)
  }

  #[must_use]
  pub const fn as_bytes(&self) -> &[u8; 32] {
    &self.0
  }

  #[must_use]
  pub fn to_text(self) -> String {
    encode_base64url(&self.0)
  }

  /// Parses the textual form, accepting whatever the base64url decoder
  /// accepts (including padding) as long as it yields 32 bytes.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    decode_base64url(text.as_bytes()).ok()?.try_into().ok().map(Self)
  }
}

impl fmt::Display for PactHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.to_text())
  }
}

impl fmt::Debug for PactHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "PactHash({self})")
  }
}

#[must_use]
pub fn blake2b_256(bytes: &[u8]) -> [u8; 32] {
  Blake2b::<U32>::digest(bytes).into()
}

#[cfg(test)]
mod tests {
  use super::*;

  // Each expected value is what `(hash <arg>)` prints in pact 5.4.1.
  #[test]
  fn hashes_strings_like_the_native() {
    assert_eq!(
      PactHash::of(b"abc").to_text(),
      "vd2BPGNCOXIxce8_7phXm5SWTjuxyz5CcmLIwGjVIxk"
    );
    assert_eq!(
      PactHash::of(b"").to_text(),
      "DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g"
    );
  }

  #[test]
  fn hashes_the_json_encoding_of_other_values() {
    // `(hash 1)` hashes the stable encoding of the integer, `{"int":1}`.
    assert_eq!(
      PactHash::of(br#"{"int":1}"#).to_text(),
      "A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY"
    );
  }

  #[test]
  fn parses_only_32_byte_values() {
    let h = PactHash::of(b"abc");
    assert_eq!(PactHash::parse(&h.to_text()), Some(h));
    assert_eq!(PactHash::parse(&format!("{h}=")), Some(h));
    assert_eq!(PactHash::parse(&format!("{h}A")), None);
    assert_eq!(PactHash::parse("YQ"), None);
  }
}
