//! The DER `SEQUENCE { INTEGER r, INTEGER s }` of an ECDSA signature, with
//! the reference's ASN.1 rules: definite shortest-form lengths, shortest
//! two's-complement integers, and nothing before or after the sequence.

use num_bigint::BigInt;

pub(super) fn parse_signature(der: &[u8]) -> Option<(BigInt, BigInt)> {
  let mut outer = Reader { bytes: der };
  let mut body = Reader {
    bytes: outer.element(0x30)?,
  };
  if !outer.bytes.is_empty() {
    return None;
  }
  let r = integer(body.element(0x02)?)?;
  let s = integer(body.element(0x02)?)?;
  body.bytes.is_empty().then_some((r, s))
}

fn integer(content: &[u8]) -> Option<BigInt> {
  match content {
    [] => None,
    [0x00, next, ..] if next & 0x80 == 0 => None,
    [0xff, next, ..] if next & 0x80 != 0 => None,
    _ => Some(BigInt::from_signed_bytes_be(content)),
  }
}

struct Reader<'a> {
  bytes: &'a [u8],
}

impl<'a> Reader<'a> {
  fn element(&mut self, tag: u8) -> Option<&'a [u8]> {
    let (&first, rest) = self.bytes.split_first()?;
    if first != tag {
      return None;
    }
    let (&len_byte, mut rest) = rest.split_first()?;
    let len = if len_byte < 0x80 {
      usize::from(len_byte)
    } else {
      let count = usize::from(len_byte & 0x7f);
      if count == 0 || count > rest.len() || count > 8 {
        return None;
      }
      let (len_bytes, after) = rest.split_at(count);
      rest = after;
      let len = len_bytes.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
      let shortest = if count == 1 { len >= 0x80 } else { len_bytes[0] != 0 };
      if !shortest {
        return None;
      }
      usize::try_from(len).ok()?
    };
    if rest.len() < len {
      return None;
    }
    let (content, after) = rest.split_at(len);
    self.bytes = after;
    Some(content)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_minimal_encodings_only() {
    assert_eq!(
      parse_signature(&[0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x7f]),
      Some((1.into(), 127.into()))
    );
    assert_eq!(
      parse_signature(&[0x30, 0x07, 0x02, 0x02, 0x00, 0x80, 0x02, 0x01, 0xff]),
      Some((128.into(), (-1).into()))
    );
    // Leading zero before a byte without its top bit set.
    assert_eq!(
      parse_signature(&[0x30, 0x07, 0x02, 0x02, 0x00, 0x01, 0x02, 0x01, 0x01]),
      None
    );
    // Long-form length where the short form fits.
    assert_eq!(
      parse_signature(&[0x30, 0x81, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x01]),
      None
    );
    // Trailing bytes inside and after the sequence.
    assert_eq!(
      parse_signature(&[0x30, 0x07, 0x02, 0x01, 0x01, 0x02, 0x01, 0x01, 0x00]),
      None
    );
    assert_eq!(
      parse_signature(&[0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x01, 0x00]),
      None
    );
    // Empty integer.
    assert_eq!(parse_signature(&[0x30, 0x05, 0x02, 0x00, 0x02, 0x01, 0x01]), None);
  }
}
