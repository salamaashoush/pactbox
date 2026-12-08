//! `/graphql` over a socket: a POST, a GET, a browser's CORS preflight,
//! and a graphql-ws subscription on the same path.

use std::net::SocketAddr;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use pactbox_chainweb_indexer::Reader;
use pactbox_chainweb_indexer::graphql::{Api, router};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_version::ChainwebVersion;
use pactbox_value::json::Json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::support::indexed_development;

async fn serve() -> SocketAddr {
  let path = indexed_development("http");
  let reader = Arc::new(Reader::open(&path).expect("a reader"));
  let (commits, _) = broadcast::channel(16);
  let schema = Api::new(
    reader,
    None,
    ChainwebVersion::development(),
    commits,
    "local".to_owned(),
  )
  .schema();
  let log = Arc::new(AccessLog::file(path.parent().expect("a directory")).expect("a log"));
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
  let addr = listener.local_addr().expect("an address");
  tokio::spawn(async move {
    axum::serve(
      listener,
      router(schema, log).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
  });
  addr
}

/// One HTTP/1.1 exchange: the status and the body.
pub(crate) async fn http(addr: SocketAddr, request: String) -> (u16, String) {
  let (status, _, body) = exchange(addr, request).await;
  (status, body)
}

/// One HTTP/1.1 exchange: the status, the headers' text and the body.
pub(crate) async fn exchange(addr: SocketAddr, request: String) -> (u16, String, String) {
  let mut s = TcpStream::connect(addr).await.expect("a connection");
  s.write_all(request.as_bytes()).await.expect("sent");
  let mut out = Vec::new();
  s.read_to_end(&mut out).await.expect("an answer");
  let text = String::from_utf8_lossy(&out).into_owned();
  let status = text.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
  let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
  (status, head.to_owned(), body.to_owned())
}

pub(crate) fn chunked(body: &str) -> String {
  // A body sent with `Connection: close` comes back whole or in chunks.
  let mut out = String::new();
  let mut rest = body;
  while let Some((size, after)) = rest.split_once("\r\n") {
    let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
      return body.to_owned();
    };
    if n == 0 {
      return out;
    }
    let Some(chunk) = after.get(..n) else {
      return body.to_owned();
    };
    out.push_str(chunk);
    rest = after.get(n + 2..).unwrap_or("");
  }
  if out.is_empty() { body.to_owned() } else { out }
}

#[test]
fn graphql_over_http_and_websocket() {
  let rt = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("a runtime");
  rt.block_on(async {
    let addr = serve().await;
    let query = r#"{"query":"{ lastBlockHeight networkInfo { networkId numberOfChains } }"}"#;
    let (status, body) = http(
      addr,
      format!(
        "POST /graphql HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nAccept: application/graphql-response+json, application/json, multipart/mixed\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{query}",
        query.len()
      ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let answer = Json::parse(&chunked(&body)).expect("JSON");
    assert_eq!(
      answer.get("data").and_then(|d| d.get("lastBlockHeight")),
      Some(&Json::Number("27".to_owned()))
    );
    assert_eq!(
      answer
        .get("data")
        .and_then(|d| d.get("networkInfo"))
        .and_then(|n| n.get("networkId"))
        .and_then(Json::as_str),
      Some("development")
    );
    let (status, body) = http(
      addr,
      "GET /graphql?query=%7BlastBlockHeight%7D HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".to_owned(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(chunked(&body).contains("\"lastBlockHeight\":27"), "{body}");
    let (status, _) = http(
      addr,
      "OPTIONS /graphql HTTP/1.1\r\nHost: x\r\nOrigin: http://localhost:3000\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: content-type\r\nConnection: close\r\n\r\n"
        .to_owned(),
    )
    .await;
    assert_eq!(status, 200);

    // graphql-ws: the latest blocks arrive at once.
    let stream = TcpStream::connect(addr).await.expect("a connection");
    let mut request = format!("ws://{addr}/graphql").into_client_request().expect("a request");
    request
      .headers_mut()
      .insert("Sec-WebSocket-Protocol", "graphql-transport-ws".parse().expect("a header"));
    let (mut ws, _) = tokio_tungstenite::client_async(request, stream).await.expect("upgraded");
    ws.send(Message::text(r#"{"type":"connection_init","payload":{}}"#)).await.expect("sent");
    let ack = ws.next().await.expect("an answer").expect("a message");
    assert!(ack.to_text().expect("text").contains("connection_ack"), "{ack}");
    ws.send(Message::text(
      r#"{"id":"1","type":"subscribe","payload":{"query":"subscription { newBlocks(chainIds: [\"0\"], quantity: 2) { chainId height } }"}}"#,
    ))
    .await
    .expect("sent");
    let next = ws.next().await.expect("an answer").expect("a message");
    let next = Json::parse(next.to_text().expect("text")).expect("JSON");
    assert_eq!(next.get("type").and_then(Json::as_str), Some("next"), "{}", next.to_text());
    let blocks = next
      .get("payload")
      .and_then(|p| p.get("data"))
      .and_then(|d| d.get("newBlocks"))
      .and_then(Json::as_array)
      .expect("blocks");
    assert_eq!(blocks.len(), 2);
  });
}
