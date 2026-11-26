//! Content negotiation as servant does it through http-media: which
//! `Accept` header lets an endpoint answer, and which `Content-Type` lets
//! it read a body. Header bytes, not text, are compared, case-insensitively
//! as `CI ByteString` folds them.

/// A media type as http-media reads one: no quoting, parameters split at
/// the first `=` and kept by folded name, a later one replacing an earlier.
#[derive(Clone, Debug)]
struct MediaType<'a> {
  main: &'a [u8],
  sub: &'a [u8],
  params: Vec<(&'a [u8], &'a [u8])>,
}

/// One of the types an endpoint offers, with the header that names it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Offer {
  main: &'static [u8],
  sub: &'static [u8],
  /// The one parameter the type names, if any.
  param: Option<(&'static [u8], &'static [u8])>,
  pub(crate) header: &'static str,
}

pub(crate) const JSON_UTF8: Offer = Offer {
  main: b"application",
  sub: b"json",
  param: Some((b"charset", b"utf-8")),
  header: "application/json;charset=utf-8",
};

pub(crate) const JSON: Offer = Offer {
  main: b"application",
  sub: b"json",
  param: None,
  header: "application/json",
};

pub(crate) const TEXT_UTF8: Offer = Offer {
  main: b"text",
  sub: b"plain",
  param: Some((b"charset", b"utf-8")),
  header: "text/plain;charset=utf-8",
};

/// Chainweb's object encoding of block headers.
pub(crate) const JSON_HEADER_OBJECT: Offer = Offer {
  main: b"application",
  sub: b"json",
  param: Some((b"blockheader-encoding", b"object")),
  header: "application/json;blockheader-encoding=object",
};

pub(crate) const OCTET_STREAM: Offer = Offer {
  main: b"application",
  sub: b"octet-stream",
  param: None,
  header: "application/octet-stream",
};

impl Offer {
  fn media(&self) -> MediaType<'static> {
    MediaType {
      main: self.main,
      sub: self.sub,
      params: self.param.into_iter().collect(),
    }
  }
}

/// `CI ByteString`'s case folding: ASCII and Latin-1 letters.
fn fold(b: u8) -> u8 {
  match b {
    b'A'..=b'Z' | 0xC0..=0xD6 | 0xD8..=0xDE => b + 32,
    b => b,
  }
}

fn ci_eq(a: &[u8], b: &[u8]) -> bool {
  a.len() == b.len() && a.iter().zip(b).all(|(x, y)| fold(*x) == fold(*y))
}

fn trim(s: &[u8]) -> &[u8] {
  let lws = |c: &u8| *c == b' ' || *c == b'\t';
  let start = s.iter().position(|c| !lws(c)).unwrap_or(s.len());
  let end = s.iter().rposition(|c| !lws(c)).map_or(start, |i| i + 1);
  &s[start..end.max(start)]
}

fn break_char(c: u8, s: &[u8]) -> Option<(&[u8], &[u8])> {
  let i = s.iter().position(|x| *x == c)?;
  Some((&s[..i], &s[i + 1..]))
}

fn parse_media(s: &[u8]) -> Option<MediaType<'_>> {
  let mut pieces = s.split(|c| *c == b';').map(trim);
  let (main, sub) = break_char(b'/', pieces.next()?)?;
  if main.is_empty() || sub.is_empty() || (main == b"*" && sub != b"*") {
    return None;
  }
  let mut params: Vec<(&[u8], &[u8])> = Vec::new();
  for p in pieces {
    let (k, v) = break_char(b'=', p)?;
    match params.iter_mut().find(|(pk, _)| ci_eq(pk, k)) {
      Some(slot) => *slot = (k, v),
      None => params.push((k, v)),
    }
  }
  Some(MediaType { main, sub, params })
}

fn same_params(a: &MediaType<'_>, b: &MediaType<'_>) -> bool {
  a.params.len() == b.params.len()
    && a
      .params
      .iter()
      .all(|(k, v)| b.params.iter().any(|(bk, bv)| ci_eq(k, bk) && ci_eq(v, bv)))
}

/// http-media's `matches`: whether `a` falls within `b`.
fn matches(a: &MediaType<'_>, b: &MediaType<'_>) -> bool {
  let params = b.params.is_empty() || same_params(a, b);
  if b.main == b"*" {
    params
  } else if b.sub == b"*" {
    ci_eq(a.main, b.main) && params
  } else {
    ci_eq(a.main, b.main) && ci_eq(a.sub, b.sub) && params
  }
}

/// http-media's `moreSpecificThan`, whose other cases its last three
/// subsume.
fn more_specific_than(a: &MediaType<'_>, b: &MediaType<'_>) -> bool {
  matches(a, b) && (b.main == b"*" || b.sub == b"*" || (!a.params.is_empty() && b.params.is_empty()))
}

/// A quality in thousandths.
fn read_quality(q: &[u8]) -> Option<u16> {
  let (&h, t) = q.split_first()?;
  match h {
    b'1' => match t.split_first() {
      None => Some(1000),
      Some((b'.', rest)) if rest.len() < 4 && rest.iter().all(|c| *c == b'0') => Some(1000),
      Some(_) => None,
    },
    b'0' => match t.split_first() {
      None => Some(0),
      Some((b'.', rest)) if rest.len() < 4 && rest.iter().all(u8::is_ascii_digit) => Some(
        rest
          .iter()
          .chain(std::iter::repeat(&b'0'))
          .take(3)
          .fold(0, |n, d| n * 10 + u16::from(d - b'0')),
      ),
      Some(_) => None,
    },
    _ => None,
  }
}

/// The last `;`-separated piece if it is a `q=` parameter, after dropping
/// any extension parameters that follow one.
fn split_quality(s: &[u8]) -> Option<(&[u8], &[u8])> {
  let i = s.iter().rposition(|c| *c == b';')?;
  let last = trim(&s[i + 1..]);
  match last.strip_prefix(b"q=") {
    Some(q) => Some((&s[..i], q)),
    None => split_quality(&s[..i]),
  }
}

fn parse_accept(header: &[u8]) -> Option<Vec<(MediaType<'_>, u16)>> {
  header
    .split(|c| *c == b',')
    .map(trim)
    .map(|s| {
      let (media, quality) = match split_quality(s) {
        Some((m, q)) => (m, read_quality(q)?),
        None => (s, 1000),
      };
      Some((parse_media(media)?, quality))
    })
    .collect()
}

/// The offer an `Accept` header selects, as servant chooses the response
/// type; `None` is a 406. Without the header any offer is acceptable.
pub(crate) fn negotiate(accept: Option<&[u8]>, offers: &[Offer]) -> Option<Offer> {
  let ranges = parse_accept(accept.unwrap_or(b"*/*"))?;
  let mut best: Option<(Offer, u16)> = None;
  for offer in offers {
    let media = offer.media();
    let mut chosen: Option<(&MediaType<'_>, u16)> = None;
    for (range, q) in &ranges {
      if !matches(&media, range) {
        continue;
      }
      chosen = Some(match chosen {
        None => (range, *q),
        Some((cur, _)) if more_specific_than(range, cur) => (range, *q),
        Some((cur, r)) if more_specific_than(cur, range) => (cur, r),
        Some((_, r)) => (
          range,
          u16::try_from(u32::from(*q) * u32::from(r) / 1000).unwrap_or(u16::MAX),
        ),
      });
    }
    if let Some((_, q)) = chosen
      && best.is_none_or(|(_, b)| q > b)
    {
      best = Some((*offer, q));
    }
  }
  best.filter(|(_, q)| *q != 0).map(|(o, _)| o)
}

/// Whether a request body of this `Content-Type` can be read as one of
/// `offers`; without the header the body is `application/octet-stream`.
pub(crate) fn readable(content_type: Option<&[u8]>, offers: &[Offer]) -> bool {
  parse_media(content_type.unwrap_or(b"application/octet-stream"))
    .is_some_and(|ct| offers.iter().any(|o| matches(&ct, &o.media())))
}

#[cfg(test)]
mod tests {
  use super::*;

  const API: [Offer; 2] = [JSON_UTF8, JSON];

  fn accepted(h: &str) -> Option<&'static str> {
    negotiate(Some(h.as_bytes()), &API).map(|o| o.header)
  }

  /// Recorded from `pact -s` 5.4.1: 200 or 406 for each `Accept` header.
  #[test]
  fn accept_headers() {
    for ok in [
      "*/*",
      "application/*",
      "*/*;q=0.5",
      "text/html, application/json",
      "application/json;charset=utf-8",
      "application/json; charset=UTF-8",
      "application/json;q=1.000;ext=1",
      "APPLICATION/JSON",
    ] {
      assert_eq!(accepted(ok), Some("application/json;charset=utf-8"), "{ok}");
    }
    for refused in [
      "",
      "application/json;q=0",
      "application/json;q=0, */*",
      "application/json;charset=latin1",
      "garbage",
      "application/json;q=0.0001",
      "*/json",
      "*/*;foo=bar",
      "application/json;",
    ] {
      assert_eq!(accepted(refused), None, "{refused}");
    }
    assert_eq!(
      negotiate(None, &API).map(|o| o.header),
      Some("application/json;charset=utf-8")
    );
    let text = |h: &str| negotiate(Some(h.as_bytes()), &[TEXT_UTF8]).is_some();
    assert!(text("text/plain") && text("text/plain;charset=utf-8") && text("text/plain; charset=UTF-8"));
    assert!(!text("text/plain;charset=latin1") && !text("text/*;q=0") && !text("application/json"));
  }

  #[test]
  fn a_more_specific_range_can_select_the_plain_offer() {
    assert_eq!(
      accepted("application/json;charset=utf-8;q=0.1, application/json"),
      Some("application/json")
    );
  }

  /// Recorded from `pact -s` 5.4.1: 415 or not for each `Content-Type`.
  #[test]
  fn content_types() {
    let ok = |h: &str| readable(Some(h.as_bytes()), &API);
    for h in [
      "application/json",
      "application/json; charset=utf-8",
      "application/json;charset=latin1",
      "APPLICATION/JSON",
      "application/json ;charset=x",
      " application/json",
      "application/json;a=b;c=d",
    ] {
      assert!(ok(h), "{h}");
    }
    for h in [
      "text/plain",
      "garbage",
      "application/json;",
      "application/json; charset",
      "*/*",
      "application/*",
      "application/jsonx",
    ] {
      assert!(!ok(h), "{h}");
    }
    assert!(!readable(None, &API));
  }
}
