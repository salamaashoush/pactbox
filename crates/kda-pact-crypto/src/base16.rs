use std::fmt;

/// Why a hex decode failed; `Display` renders the reference decoder's message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base16Error {
  InvalidSize,
  InvalidCharacter { offset: usize },
}

impl fmt::Display for Base16Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidSize => f.write_str("invalid bytestring size"),
      Self::InvalidCharacter { offset } => write!(f, "invalid character at offset: {offset}"),
    }
  }
}

impl std::error::Error for Base16Error {}

/// Lower-case hex, the form Pact prints keys and signatures in.
#[must_use]
pub fn encode_base16(bytes: &[u8]) -> String {
  const DIGITS: &[u8; 16] = b"0123456789abcdef";
  let mut out = String::with_capacity(bytes.len() * 2);
  for &b in bytes {
    out.push(char::from(DIGITS[usize::from(b >> 4)]));
    out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
  }
  out
}

/// Decodes hex of either case.
///
/// # Errors
///
/// An odd length, or the offset of the first byte that is not a hex digit.
pub fn decode_base16(input: &[u8]) -> Result<Vec<u8>, Base16Error> {
  if !input.len().is_multiple_of(2) {
    return Err(Base16Error::InvalidSize);
  }
  input
    .as_chunks::<2>()
    .0
    .iter()
    .enumerate()
    .map(|(i, pair)| {
      let hi = nibble(pair[0]).ok_or(Base16Error::InvalidCharacter { offset: 2 * i })?;
      let lo = nibble(pair[1]).ok_or(Base16Error::InvalidCharacter { offset: 2 * i + 1 })?;
      Ok((hi << 4) | lo)
    })
    .collect()
}

fn nibble(c: u8) -> Option<u8> {
  match c {
    b'0'..=b'9' => Some(c - b'0'),
    b'a'..=b'f' => Some(c - b'a' + 10),
    b'A'..=b'F' => Some(c - b'A' + 10),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trips_and_accepts_upper_case() {
    assert_eq!(encode_base16(&[0x00, 0xab, 0xff]), "00abff");
    assert_eq!(decode_base16(b"00ABff"), Ok(vec![0x00, 0xab, 0xff]));
    assert_eq!(decode_base16(b""), Ok(vec![]));
  }

  #[test]
  fn reports_reference_errors() {
    assert_eq!(
      decode_base16(b"abc").map_err(|e| e.to_string()),
      Err("invalid bytestring size".into())
    );
    assert_eq!(
      decode_base16(b"0g").map_err(|e| e.to_string()),
      Err("invalid character at offset: 1".into())
    );
    assert_eq!(decode_base16(b"00x0"), Err(Base16Error::InvalidCharacter { offset: 2 }));
  }
}
