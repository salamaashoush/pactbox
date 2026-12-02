//! Embedded Kadena Chainweb Block Explorer UI served at `/explorer`.
//!
//! Serves the prebuilt Barq/Arc single-page application (`explorer/dist/`) with
//! SPA HTML fallback for all client-side routes including eckoWALLET-compatible
//! `/explorer/txdetail/:requestKey` and `/explorer/tx/:requestKey` deep links.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;

const INDEX_HTML: &str = include_str!("../../../explorer/dist/index.html");
const EXPLORER_JS: &str = include_str!("../../../explorer/dist/assets/explorer.js");
const EXPLORER_CSS: &str = include_str!("../../../explorer/dist/assets/explorer.css");

fn asset(content_type: &'static str, body: &'static str, cache_control: &'static str) -> Response {
  let mut res = Response::new(Body::from(body));
  res
    .headers_mut()
    .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
  res
    .headers_mut()
    .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
  res
}

async fn index() -> Response {
  asset("text/html; charset=utf-8", INDEX_HTML, "no-cache")
}

async fn js() -> Response {
  asset("text/javascript; charset=utf-8", EXPLORER_JS, "public, max-age=3600")
}

async fn css() -> Response {
  asset("text/css; charset=utf-8", EXPLORER_CSS, "public, max-age=3600")
}

async fn missing_asset() -> StatusCode {
  StatusCode::NOT_FOUND
}

pub(crate) fn router() -> Router {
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

  use super::*;
  use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

  async fn request(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
      .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes())
      .await
      .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    raw
  }

  #[tokio::test]
  async fn serves_explorer_spa_assets_and_ecko_txdetail_fallback() {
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
      let res = request(addr, path).await;
      assert!(res.starts_with("HTTP/1.1 200"), "{path}: {res}");
      assert!(res.to_ascii_lowercase().contains("content-type: text/html"), "{path}");
      assert!(res.contains("/explorer/assets/explorer.js"), "{path}");
    }

    let js_res = request(addr, "/explorer/assets/explorer.js").await;
    assert!(js_res.starts_with("HTTP/1.1 200"));
    assert!(js_res.to_ascii_lowercase().contains("text/javascript"));

    let css_res = request(addr, "/explorer/assets/explorer.css").await;
    assert!(css_res.starts_with("HTTP/1.1 200"));
    assert!(css_res.to_ascii_lowercase().contains("text/css"));

    let missing = request(addr, "/explorer/assets/does-not-exist.js").await;
    assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");

    server.abort();
  }
}
