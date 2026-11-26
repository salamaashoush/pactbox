//! CORS as wai-cors applies the reference's policy: any origin, `GET` and
//! `POST`, the `authorization` and `content-type` request headers, and a
//! one-day preflight cache. A preflight never reaches the routes, so it
//! succeeds for any path.

use axum::http::{HeaderMap, Method};

/// wai-cors adds the simple methods to the policy's.
const METHODS: &str = "GET, POST, HEAD";
const ALLOWED_METHODS: [&[u8]; 3] = [b"GET", b"POST", b"HEAD"];
/// The policy's headers, then the simple ones other than `Content-Type`.
const HEADERS: &str = "authorization, content-type, Accept, Accept-Language, Content-Language";
const ALLOWED_HEADERS: [&[u8]; 5] = [
  b"authorization",
  b"content-type",
  b"Accept",
  b"Accept-Language",
  b"Content-Language",
];
const MAX_AGE: &str = "86400";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Cors {
  /// No `Origin`, or a WebSocket upgrade: the request is served untouched.
  Pass,
  /// Served, with `Access-Control-Allow-Origin: *` added to the response.
  Annotate,
  /// A preflight answered here: 200 with these headers and no body.
  Preflight(Vec<(&'static str, &'static str)>),
  /// A refused preflight: 400 with this text.
  Refused(String),
}

pub(crate) const ALLOW_ORIGIN: (&str, &str) = ("access-control-allow-origin", "*");

/// wai-cors' `Content-Type` for a refusal, typo included.
pub(crate) const REFUSAL_CONTENT_TYPE: &str = "text/html; charset-utf-8";

pub(crate) fn decide(method: &Method, headers: &HeaderMap) -> Cors {
  let upgrade = headers.get("upgrade").map(|v| v.as_bytes().to_ascii_lowercase());
  if upgrade.as_deref() == Some(b"websocket") || !headers.contains_key("origin") {
    return Cors::Pass;
  }
  if method != Method::OPTIONS {
    return Cors::Annotate;
  }
  let Some(requested) = headers.get("access-control-request-method") else {
    return Cors::Refused("Access-Control-Request-Method header is missing in CORS preflight request".to_owned());
  };
  if !ALLOWED_METHODS.contains(&requested.as_bytes()) {
    return Cors::Refused(format!(
      "Method requested in Access-Control-Request-Method of CORS request is not supported; requested: {}; supported are {METHODS}.",
      String::from_utf8_lossy(requested.as_bytes())
    ));
  }
  let mut out = vec![ALLOW_ORIGIN, ("access-control-allow-methods", METHODS)];
  if let Some(list) = headers.get("access-control-request-headers") {
    let names = header_names(list.as_bytes());
    if !names
      .iter()
      .all(|n| ALLOWED_HEADERS.iter().any(|a| a.eq_ignore_ascii_case(n)))
    {
      let requested: Vec<String> = names.iter().map(|n| String::from_utf8_lossy(n).into_owned()).collect();
      return Cors::Refused(format!(
        "HTTP header requested in Access-Control-Request-Headers of CORS request is not supported; requested: {}; supported are {HEADERS}.",
        requested.join(", ")
      ));
    }
    out.push(("access-control-allow-headers", HEADERS));
  }
  out.push(("access-control-max-age", MAX_AGE));
  Cors::Preflight(out)
}

/// wai-cors' header-name list parser: names separated by commas, spaces
/// allowed only after a name, everything from the first character that
/// fits neither ignored.
fn header_names(s: &[u8]) -> Vec<&[u8]> {
  let is_space = |c: u8| c == b' ' || (b'\t'..=b'\r').contains(&c);
  let is_name = |c: u8| (33..=126).contains(&c) && !b"()<>@,;:\\\"/[]?={}".contains(&c);
  let name_at = |i: usize| {
    let end = s[i..].iter().position(|c| !is_name(*c)).map_or(s.len(), |n| i + n);
    (end > i).then_some(end)
  };
  let skip_spaces = |i: usize| s[i..].iter().position(|c| !is_space(*c)).map_or(s.len(), |n| i + n);
  let mut names = Vec::new();
  let mut i = skip_spaces(0);
  let Some(mut end) = name_at(i) else {
    return names;
  };
  loop {
    names.push(&s[i..end]);
    let after = skip_spaces(end);
    if s.get(after) != Some(&b',') {
      return names;
    }
    match name_at(after + 1) {
      Some(e) => {
        i = after + 1;
        end = e;
      },
      None => return names,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use axum::http::HeaderValue;

  fn preflight(pairs: &[(&'static str, &'static str)]) -> Cors {
    let mut h = HeaderMap::new();
    h.insert("origin", HeaderValue::from_static("http://x"));
    for (k, v) in pairs {
      h.insert(*k, HeaderValue::from_static(v));
    }
    decide(&Method::OPTIONS, &h)
  }

  #[test]
  fn parses_header_lists_as_wai_cors() {
    assert_eq!(
      header_names(b" Authorization ,ACCEPT,x-y;z"),
      [&b"Authorization"[..], b"ACCEPT", b"x-y"]
    );
    assert_eq!(header_names(b"X-Foo, accept"), [&b"X-Foo"[..]]);
    assert_eq!(header_names(b""), Vec::<&[u8]>::new());
  }

  /// Recorded from `pact -s` 5.4.1.
  #[test]
  fn preflights() {
    assert_eq!(
      preflight(&[]),
      Cors::Refused("Access-Control-Request-Method header is missing in CORS preflight request".to_owned())
    );
    assert_eq!(
      preflight(&[("access-control-request-method", "post")]),
      Cors::Refused(
        "Method requested in Access-Control-Request-Method of CORS request is not supported; requested: post; supported are GET, POST, HEAD.".to_owned()
      )
    );
    assert_eq!(
      preflight(&[
        ("access-control-request-method", "POST"),
        ("access-control-request-headers", " Authorization ,ACCEPT,x-y;z")
      ]),
      Cors::Refused(
        "HTTP header requested in Access-Control-Request-Headers of CORS request is not supported; requested: Authorization, ACCEPT, x-y; supported are authorization, content-type, Accept, Accept-Language, Content-Language.".to_owned()
      )
    );
    assert_eq!(
      preflight(&[
        ("access-control-request-method", "GET"),
        ("access-control-request-headers", "")
      ]),
      Cors::Preflight(vec![
        ALLOW_ORIGIN,
        ("access-control-allow-methods", METHODS),
        ("access-control-allow-headers", HEADERS),
        ("access-control-max-age", MAX_AGE),
      ])
    );
    assert_eq!(
      preflight(&[("access-control-request-method", "GET")]),
      Cors::Preflight(vec![
        ALLOW_ORIGIN,
        ("access-control-allow-methods", METHODS),
        ("access-control-max-age", MAX_AGE),
      ])
    );
  }
}
