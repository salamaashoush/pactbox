use std::fmt;

/// Why a base64 decode failed. `Display` renders the reference decoder's
/// message, which reaches Pact error text (for example in `hash-keccak256`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base64Error {
  InvalidSize,
  /// Unpadded input whose length needs one pad character but ends in `=`.
  InvalidPadding,
  /// Standard-alphabet input whose length is not a multiple of four.
  RequiresPadding,
  InvalidCharacter {
    offset: usize,
  },
  MisplacedPadding {
    offset: usize,
  },
  NonCanonical {
    offset: usize,
  },
}

impl fmt::Display for Base64Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidSize => f.write_str("Base64-encoded bytestring has invalid size"),
      Self::InvalidPadding => f.write_str("Base64-encoded bytestring has invalid padding"),
      Self::RequiresPadding => f.write_str("Base64-encoded bytestring is unpadded or has invalid padding"),
      Self::InvalidCharacter { offset } => write!(f, "invalid character at offset: {offset}"),
      Self::MisplacedPadding { offset } => write!(f, "invalid padding at offset: {offset}"),
      Self::NonCanonical { offset } => write!(f, "non-canonical encoding detected at offset: {offset}"),
    }
  }
}

impl std::error::Error for Base64Error {}

const URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const STD_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const INVALID: u8 = 0xff;
const PAD: u8 = 0x63;

const fn decode_table(alphabet: &[u8; 64]) -> [u8; 256] {
  let mut table = [INVALID; 256];
  let mut i: u8 = 0;
  while i < 64 {
    table[alphabet[i as usize] as usize] = i;
    i += 1;
  }
  table[b'=' as usize] = PAD;
  table
}

static URL_TABLE: [u8; 256] = decode_table(URL_ALPHABET);
static STD_TABLE: [u8; 256] = decode_table(STD_ALPHABET);

/// Encodes as unpadded base64url, the form of every Pact hash and of
/// `base64-encode`.
#[must_use]
pub fn encode_base64url(bytes: &[u8]) -> String {
  encode(URL_ALPHABET, bytes, false)
}

/// Encodes as padded base64url, the form a WebAuthn client sends its
/// client data in.
#[must_use]
pub fn encode_base64url_padded(bytes: &[u8]) -> String {
  encode(URL_ALPHABET, bytes, true)
}

/// Encodes as padded standard-alphabet base64.
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
  encode(STD_ALPHABET, bytes, true)
}

fn encode(alphabet: &[u8; 64], bytes: &[u8], pad: bool) -> String {
  let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
  for chunk in bytes.chunks(3) {
    let b0 = chunk[0];
    let b1 = chunk.get(1).copied().unwrap_or(0);
    let b2 = chunk.get(2).copied().unwrap_or(0);
    let sextets = [
      b0 >> 2,
      ((b0 & 0x03) << 4) | (b1 >> 4),
      ((b1 & 0x0f) << 2) | (b2 >> 6),
      b2 & 0x3f,
    ];
    for &s in &sextets[..=chunk.len()] {
      out.push(char::from(alphabet[usize::from(s)]));
    }
    if pad {
      for _ in chunk.len()..3 {
        out.push('=');
      }
    }
  }
  out
}

/// Decodes base64url the way Pact does: padding is optional, but when the
/// input is padded it must be padded to a multiple of four, and the bits
/// below the last full byte must be zero.
///
/// # Errors
///
/// The reference decoder's failure, with offsets into the input as padded
/// to a multiple of four.
pub fn decode_base64url(input: &[u8]) -> Result<Vec<u8>, Base64Error> {
  match input.len() % 4 {
    _ if input.is_empty() => Ok(Vec::new()),
    0 => decode_quartets(&URL_TABLE, input),
    2 => decode_quartets(&URL_TABLE, &[input, b"=="].concat()),
    3 if input.last() == Some(&b'=') => Err(Base64Error::InvalidPadding),
    3 => decode_quartets(&URL_TABLE, &[input, b"="].concat()),
    _ => Err(Base64Error::InvalidSize),
  }
}

/// Decodes standard-alphabet base64, which must be padded. WebAuthn
/// signatures carry their signature and authenticator data in this form.
///
/// # Errors
///
/// The reference decoder's failure.
pub fn decode_base64(input: &[u8]) -> Result<Vec<u8>, Base64Error> {
  match input.len() % 4 {
    _ if input.is_empty() => Ok(Vec::new()),
    0 => decode_quartets(&STD_TABLE, input),
    1 => Err(Base64Error::InvalidSize),
    _ => Err(Base64Error::RequiresPadding),
  }
}

fn decode_quartets(table: &[u8; 256], input: &[u8]) -> Result<Vec<u8>, Base64Error> {
  let mut out = Vec::with_capacity(input.len() / 4 * 3);
  let last = input.len() - 4;
  for (index, quartet) in input.as_chunks::<4>().0.iter().enumerate() {
    let offset = index * 4;
    let sextets = quartet.map(|b| table[usize::from(b)]);
    let [first, second, third, fourth] = sextets;
    // Pad checks precede character checks across the whole quartet, so a
    // pad at position 2 is reported before an invalid byte at position 0.
    if offset == last {
      if first == PAD {
        return Err(Base64Error::MisplacedPadding { offset });
      }
      if second == PAD {
        return Err(Base64Error::MisplacedPadding { offset: offset + 1 });
      }
      if third == PAD && fourth != PAD {
        return Err(Base64Error::InvalidCharacter { offset: offset + 3 });
      }
    } else if let Some(i) = sextets.iter().position(|&x| x == PAD) {
      return Err(Base64Error::MisplacedPadding { offset: offset + i });
    }
    if let Some(i) = sextets.iter().position(|&x| x == INVALID) {
      return Err(Base64Error::InvalidCharacter { offset: offset + i });
    }
    let bits = |x: u8| if x == PAD { 0 } else { u32::from(x) };
    let word = (bits(first) << 18) | (bits(second) << 12) | (bits(third) << 6) | bits(fourth);
    let [_, b0, b1, b2] = word.to_be_bytes();
    if third == PAD {
      if second & 0x0f != 0 {
        return Err(Base64Error::NonCanonical { offset: offset + 1 });
      }
      out.push(b0);
    } else if fourth == PAD {
      if third & 0x03 != 0 {
        return Err(Base64Error::NonCanonical { offset: offset + 2 });
      }
      out.extend_from_slice(&[b0, b1]);
    } else {
      out.extend_from_slice(&[b0, b1, b2]);
    }
  }
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips_unpadded() {
    for len in 0u8..40 {
      let bytes: Vec<u8> = (0..len).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect();
      let text = encode_base64url(&bytes);
      assert!(!text.contains('='));
      assert_eq!(decode_base64url(text.as_bytes()), Ok(bytes));
    }
  }

  #[test]
  fn round_trips_padded() {
    assert_eq!(encode_base64(b"ab"), "YWI=");
    assert_eq!(encode_base64url_padded(&[0xfb, 0xff]), "-_8=");
    for len in 0u8..40 {
      let bytes: Vec<u8> = (0..len).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect();
      let text = encode_base64(&bytes);
      assert_eq!(text.len() % 4, 0);
      assert_eq!(decode_base64(text.as_bytes()), Ok(bytes.clone()));
      assert_eq!(decode_base64url(encode_base64url_padded(&bytes).as_bytes()), Ok(bytes));
    }
  }

  #[test]
  fn rfc4648_vectors() {
    for (raw, enc) in [
      ("", ""),
      ("f", "Zg"),
      ("fo", "Zm8"),
      ("foo", "Zm9v"),
      ("foob", "Zm9vYg"),
      ("fooba", "Zm9vYmE"),
    ] {
      assert_eq!(encode_base64url(raw.as_bytes()), enc);
    }
    assert_eq!(encode_base64url(&[0xfb, 0xff]), "-_8");
  }

  fn url(s: &str) -> Result<Vec<u8>, String> {
    decode_base64url(s.as_bytes()).map_err(|e| e.to_string())
  }

  #[test]
  fn url_acceptance_matches_reference() {
    assert_eq!(url("YQ"), Ok(b"a".to_vec()));
    assert_eq!(url("YQ=="), Ok(b"a".to_vec()));
    assert_eq!(url("YWI="), Ok(b"ab".to_vec()));
    assert_eq!(url("YR"), Err("non-canonical encoding detected at offset: 1".into()));
    assert_eq!(url("YWJ"), Err("non-canonical encoding detected at offset: 2".into()));
    assert_eq!(url("Y"), Err("Base64-encoded bytestring has invalid size".into()));
    assert_eq!(url("YQ="), Err("Base64-encoded bytestring has invalid padding".into()));
    assert_eq!(url("YQ=A"), Err("invalid character at offset: 3".into()));
    assert_eq!(url("Y==="), Err("invalid padding at offset: 1".into()));
    assert_eq!(url("YQ==YQ"), Err("invalid padding at offset: 2".into()));
    assert_eq!(url("Y+Q"), Err("invalid character at offset: 1".into()));
    assert_eq!(url("*=Q="), Err("invalid padding at offset: 1".into()));
  }

  #[test]
  fn standard_requires_padding() {
    assert_eq!(decode_base64(b"YQ=="), Ok(b"a".to_vec()));
    assert_eq!(decode_base64(b"+/8="), Ok(vec![0xfb, 0xff]));
    assert_eq!(decode_base64(b"YQ"), Err(Base64Error::RequiresPadding));
    assert_eq!(decode_base64(b"YQ-_"), Err(Base64Error::InvalidCharacter { offset: 2 }));
  }
}
