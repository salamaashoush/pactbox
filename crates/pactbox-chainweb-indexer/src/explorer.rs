//! Embedded Kadena Chainweb Block Explorer UI served at `/explorer`.
//!
//! Serves the prebuilt single-page application (`explorer/`) with SPA HTML
//! fallback for all client-side routes including eckoWALLET-compatible
//! `/explorer/txdetail/:requestKey` and `/explorer/tx/:requestKey` deep links.
//! Each embedded asset carries a deterministic FNV-1a `ETag` with
//! `Cache-Control: no-cache` and conditional `304 Not Modified` handling.

use std::sync::LazyLock;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;

const INDEX_HTML: &str = include_str!("../explorer/index.html");
const EXPLORER_JS: &str = include_str!("../explorer/assets/explorer.js");
const EXPLORER_CSS: &str = include_str!("../explorer/assets/explorer.css");

fn fnv1a_etag(bytes: &[u8]) -> String {
  let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
  for &byte in bytes {
    hash ^= u64::from(byte);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
  }
  format!("\"{hash:016x}\"")
}

static INDEX_ETAG: LazyLock<String> = LazyLock::new(|| fnv1a_etag(INDEX_HTML.as_bytes()));
static JS_ETAG: LazyLock<String> = LazyLock::new(|| fnv1a_etag(EXPLORER_JS.as_bytes()));
static CSS_ETAG: LazyLock<String> = LazyLock::new(|| fnv1a_etag(EXPLORER_CSS.as_bytes()));

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
  headers.get_all(header::IF_NONE_MATCH).iter().any(|val| {
    val.to_str().is_ok_and(|raw| {
      raw.split(',').any(|part| {
        let candidate = part.trim();
        candidate == "*" || candidate == etag || candidate.strip_prefix("W/") == Some(etag)
      })
    })
  })
}

fn asset(headers: &HeaderMap, content_type: &'static str, body: &'static str, etag: &str) -> Response {
  if if_none_match_matches(headers, etag) {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::NOT_MODIFIED;
    if let Ok(value) = HeaderValue::from_str(etag) {
      res.headers_mut().insert(header::ETAG, value);
    }
    res
      .headers_mut()
      .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    return res;
  }
  let mut res = Response::new(Body::from(body));
  res
    .headers_mut()
    .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
  res
    .headers_mut()
    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
  if let Ok(value) = HeaderValue::from_str(etag) {
    res.headers_mut().insert(header::ETAG, value);
  }
  res
}

async fn index(headers: HeaderMap) -> Response {
  asset(&headers, "text/html; charset=utf-8", INDEX_HTML, INDEX_ETAG.as_str())
}

async fn js(headers: HeaderMap) -> Response {
  asset(
    &headers,
    "text/javascript; charset=utf-8",
    EXPLORER_JS,
    JS_ETAG.as_str(),
  )
}

async fn css(headers: HeaderMap) -> Response {
  asset(&headers, "text/css; charset=utf-8", EXPLORER_CSS, CSS_ETAG.as_str())
}

async fn missing_asset() -> StatusCode {
  StatusCode::NOT_FOUND
}

/// Mounts the embedded Chainweb Explorer SPA under `/explorer`.
pub fn router() -> Router {
  Router::new()
    .route("/explorer", get(index))
    .route("/explorer/", get(index))
    .route("/explorer/assets/explorer.js", get(js))
    .route("/explorer/assets/explorer.css", get(css))
    .route("/explorer/assets/{*rest}", get(missing_asset))
    .route("/explorer/{*rest}", get(index))
}

#[cfg(test)]
mod tests {
  use std::net::SocketAddr;

  use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

  use super::*;

  async fn request(addr: SocketAddr, path: &str, extra_headers: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
      .write_all(
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{extra_headers}Connection: close\r\n\r\n").as_bytes(),
      )
      .await
      .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    raw
  }

  fn header_value<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    let (head, _) = response.split_once("\r\n\r\n")?;
    for line in head.lines().skip(1) {
      if let Some((k, v)) = line.split_once(':')
        && k.trim().eq_ignore_ascii_case(name)
      {
        return Some(v.trim());
      }
    }
    None
  }

  fn body_of(response: &str) -> &str {
    response.split_once("\r\n\r\n").map_or("", |(_, body)| body)
  }

  #[tokio::test]
  async fn serves_explorer_spa_assets_etags_304_and_404() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
      let _ = axum::serve(listener, router()).await;
    });

    for path in [
      "/explorer",
      "/explorer/",
      "/explorer/tx/abc123",
      "/explorer/txdetail/abc123",
      "/explorer/block/xyz",
      "/explorer/account/k:deadbeef",
    ] {
      let res = request(addr, path, "").await;
      assert!(res.starts_with("HTTP/1.1 200"), "{path}: {res}");
      assert_eq!(header_value(&res, "content-type"), Some("text/html; charset=utf-8"));
      assert_eq!(header_value(&res, "cache-control"), Some("no-cache"));
      assert_eq!(header_value(&res, "etag"), Some(INDEX_ETAG.as_str()));
      assert!(body_of(&res).contains("/explorer/assets/explorer.js"), "{path}");
    }

    let js_res = request(addr, "/explorer/assets/explorer.js", "").await;
    assert!(js_res.starts_with("HTTP/1.1 200"));
    assert_eq!(
      header_value(&js_res, "content-type"),
      Some("text/javascript; charset=utf-8")
    );
    assert_eq!(header_value(&js_res, "cache-control"), Some("no-cache"));
    let js_etag = header_value(&js_res, "etag").expect("js etag");
    assert_eq!(js_etag, JS_ETAG.as_str());
    assert!(js_etag.starts_with('"') && js_etag.ends_with('"') && js_etag.len() == 18);

    let css_res = request(addr, "/explorer/assets/explorer.css", "").await;
    assert!(css_res.starts_with("HTTP/1.1 200"));
    assert_eq!(header_value(&css_res, "content-type"), Some("text/css; charset=utf-8"));
    assert_eq!(header_value(&css_res, "cache-control"), Some("no-cache"));
    assert_eq!(header_value(&css_res, "etag"), Some(CSS_ETAG.as_str()));

    // Exact ETag match returns 304 Not Modified with empty body.
    for (path, etag) in [
      ("/explorer/txdetail/abc123", INDEX_ETAG.as_str()),
      ("/explorer/assets/explorer.js", JS_ETAG.as_str()),
      ("/explorer/assets/explorer.css", CSS_ETAG.as_str()),
    ] {
      let not_mod = request(addr, path, &format!("If-None-Match: {etag}\r\n")).await;
      assert!(not_mod.starts_with("HTTP/1.1 304"), "{path}: {not_mod}");
      assert_eq!(header_value(&not_mod, "etag"), Some(etag));
      assert_eq!(header_value(&not_mod, "cache-control"), Some("no-cache"));
      assert!(body_of(&not_mod).is_empty(), "{path}: expected empty 304 body");
    }

    // Weak ETag and comma-separated ETag lists also match.
    let weak = request(
      addr,
      "/explorer",
      &format!("If-None-Match: \"deadbeef\", W/{}\r\n", INDEX_ETAG.as_str()),
    )
    .await;
    assert!(weak.starts_with("HTTP/1.1 304"), "{weak}");

    // Mismatched ETag serves 200 OK with full body.
    let stale = request(addr, "/explorer", "If-None-Match: \"0000000000000000\"\r\n").await;
    assert!(stale.starts_with("HTTP/1.1 200"), "{stale}");
    assert_ne!(body_of(&stale), "");

    // Missing assets return 404 Not Found.
    for missing_path in [
      "/explorer/assets/does-not-exist.js",
      "/explorer/assets/nested/missing.css",
    ] {
      let missing = request(addr, missing_path, "").await;
      assert!(missing.starts_with("HTTP/1.1 404"), "{missing_path}: {missing}");
    }

    server.abort();
  }
}
