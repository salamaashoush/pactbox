//! chainweb-data's endpoints over the recorded development network, with
//! the requests its consumers send: block-explorer, enKrypt, `ZelCore`'s
//! kda-txs, chainweb-stream, the tools app, `SpireKey` and ecko.

use std::net::SocketAddr;
use std::sync::Arc;

use pactbox_chainweb_indexer::query::{self, TxFilter};
use pactbox_chainweb_indexer::{Reader, Window, rest};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_version::ChainwebVersion;
use pactbox_crypto::encode_base64url;
use pactbox_value::json::Json;

use crate::http::{chunked, exchange};
use crate::support::indexed_development;

async fn serve() -> (SocketAddr, String) {
  let path = indexed_development("rest");
  let reader = Arc::new(Reader::open(&path).expect("a reader"));
  let key = reader
    .read(|c| {
      let x = query::transactions(
        c,
        &TxFilter {
          code: Some("transfer-crosschain".to_owned()),
          min_height: Some(1),
          ..TxFilter::default()
        },
        &Window::first(1),
      )?;
      Ok(
        x.rows
          .first()
          .map(|(_, t)| encode_base64url(&t.request_key))
          .unwrap_or_default(),
      )
    })
    .expect("read");
  let log = Arc::new(AccessLog::file(path.parent().expect("a directory")).expect("a log"));
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
  let addr = listener.local_addr().expect("an address");
  let app = rest::router(reader, ChainwebVersion::development(), log);
  tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
  (addr, key)
}

async fn get(addr: SocketAddr, path: &str) -> (u16, String, String) {
  let (status, head, body) = exchange(
    addr,
    format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
  )
  .await;
  (status, head, chunked(&body))
}

fn next(head: &str) -> Option<String> {
  head.lines().find_map(|l| {
    l.to_ascii_lowercase()
      .strip_prefix("chainweb-next: ")
      .map(|_| l[15..].trim().to_owned())
  })
}

fn list(body: &str) -> Vec<Json> {
  let parsed = Json::parse(body);
  match &parsed {
    Some(Json::Array(items)) => items.clone(),
    _ => panic!("not a list: {body}"),
  }
}

fn keys(j: &Json) -> Vec<String> {
  match j {
    Json::Object(m) => m.keys().cloned().collect(),
    _ => Vec::new(),
  }
}

#[test]
fn chainweb_data_transfers_and_events() {
  let rt = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("a runtime");
  rt.block_on(async {
    let (addr, _) = serve().await;

    // enKrypt: an account's coin transfers.
    let (status, _, body) = get(addr, "/txs/account/sender01?minheight=0&limit=200&token=coin").await;
    assert_eq!(status, 200, "{body}");
    let transfers = list(&body);
    let paid = transfers
      .iter()
      .find(|t| t.get("fromAccount").and_then(Json::as_str) == Some("sender00"))
      .expect("the transfer from sender00");
    assert_eq!(
      keys(paid),
      [
        "amount",
        "blockHash",
        "blockTime",
        "chain",
        "crossChainAccount",
        "crossChainId",
        "fromAccount",
        "height",
        "idx",
        "requestKey",
        "toAccount",
        "token"
      ]
    );
    assert_eq!(paid.get("amount").and_then(Json::as_str), Some("1.0"));
    assert_eq!(paid.get("crossChainAccount"), Some(&Json::Null));
    assert!(body.contains("\"blockTime\":\"2026-11-26T"), "{body}");

    // block-explorer: pages of 2 through `Chainweb-Next`.
    let (_, head, first) = get(addr, "/txs/account/sender00?limit=2").await;
    let token = next(&head).expect("a next token on a full page");
    let (_, _, second) = get(addr, &format!("/txs/account/sender00?limit=2&next={token}")).await;
    assert_eq!(list(&first).len(), 2);
    assert_eq!(list(&second).len(), 2);
    assert_ne!(first, second);
    let (status, _, body) = get(addr, &format!("/txs/account/sender00?offset=2&next={token}")).await;
    assert_eq!(
      (status, body.as_str()),
      (400, "next token query parameter not allowed with offset")
    );
    // The cross-chain burn names the account and chain it went to.
    let (_, _, body) = get(addr, "/txs/account/sender00?chain=0&limit=250").await;
    let burn = list(&body)
      .into_iter()
      .find(|t| t.get("toAccount").and_then(Json::as_str) == Some(""))
      .expect("the burn");
    assert_eq!(burn.get("crossChainAccount").and_then(Json::as_str), Some("sender00"));
    assert_eq!(burn.get("crossChainId"), Some(&Json::Number("1".to_owned())));

    // SpireKey and chainweb-stream: events by name, parameter and module.
    let (_, _, body) = get(addr, "/txs/events?name=TRANSFER_XCHAIN").await;
    let events = list(&body);
    assert_ne!(events, []);
    assert!(events.iter().all(|e| {
      e.get("name")
        .and_then(Json::as_str)
        .is_some_and(|n| n.contains("TRANSFER_XCHAIN"))
    }));
    assert_eq!(
      keys(&events[0]),
      [
        "blockHash",
        "blockTime",
        "chain",
        "height",
        "idx",
        "moduleHash",
        "name",
        "params",
        "requestKey"
      ]
    );
    let (_, _, body) = get(addr, "/txs/events?param=sender01&modulename=coin&minheight=1").await;
    assert_eq!(list(&body).len(), 1, "{body}");
    let (_, _, body) = get(addr, "/txs/events?modulename=free.ev-test&limit=100").await;
    assert!(list(&body).len() >= 5, "{body}");
    let (_, _, body) = get(addr, "/txs/events?search=coin.TRANSFER&limit=1").await;
    assert!(body.contains("\"requestKey\":\"<coinbase>\""), "{body}");
  });
}

#[test]
fn chainweb_data_transactions_and_stats() {
  let rt = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("a runtime");
  rt.block_on(async {
    let (addr, x1) = serve().await;
    // kda-txs and block-explorer: a transaction by request key.
    let (status, _, body) = get(addr, &format!("/txs/txs?requestkey={x1}")).await;
    assert_eq!(status, 200, "{body}");
    let tx = &list(&body)[0];
    assert_eq!(tx.get("requestKey").and_then(Json::as_str), Some(x1.as_str()));
    assert_eq!(tx.get("gasLimit"), Some(&Json::Number("3000".to_owned())));
    assert_eq!(tx.get("gasPrice"), Some(&Json::Number("1.0e-8".to_owned())));
    assert_eq!(tx.get("success"), Some(&Json::Bool(true)));
    assert!(!matches!(tx.get("continuation"), Some(Json::Null) | None));
    let (status, _, body) = get(addr, "/txs/txs?requestkey=AAAA").await;
    assert_eq!((status, body.as_str()), (404, "Tx not found"));

    // block-explorer: a defpact's steps by pact id, the redemption with its
    // history.
    let (_, _, body) = get(addr, &format!("/txs/search?pactid={x1}")).await;
    let steps = list(&body);
    assert_eq!(steps.len(), 3, "{body}");
    let redeemed = steps
      .iter()
      .find(|s| s.get("result").and_then(Json::as_str) == Some("TxSucceeded") && s.get("code") == Some(&Json::Null))
      .expect("the redemption");
    assert!(
      redeemed
        .get("initialCode")
        .and_then(Json::as_str)
        .is_some_and(|c| c.contains("transfer-crosschain"))
    );
    let (_, _, body) = get(addr, "/txs/search?search=transfer-crosschain&minheight=1").await;
    assert_eq!(list(&body).len(), 1, "{body}");
    let (status, _, _) = get(addr, "/txs/search").await;
    assert_eq!(status, 404);

    let (_, _, body) = get(addr, "/txs/recent").await;
    assert_eq!(list(&body).len(), 10);

    let (status, _, body) = get(addr, "/stats").await;
    assert_eq!(status, 200);
    let answer = Json::parse(&body).expect("JSON");
    assert!(body.starts_with("{\"transactionCount\":"), "{body}");
    assert!(
      matches!(answer.get("coinsInCirculation"), Some(Json::Number(_))),
      "{body}"
    );
  });
}
