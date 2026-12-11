//! The node's service API against chainweb-node 3.2.1's
//! (`pactbox-chainweb-fixtures/fixtures/development-service`): every chain of
//! the development network started from genesis, following an
//! in-process peer that serves the recorded node's blocks to its cut, every
//! block run with that node's outputs hash, and then every recorded
//! request about blocks, payloads and proofs (`/spv2` among them) answered
//! with the node's status, content type and body, byte for byte.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::fmt::Write as _;
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};

  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::genesis_header;
  use pactbox_chainweb_node::{Follower, Node, PactChainConfig, PayloadProviders, Running, Start};
  use pactbox_chainweb_rest::AccessLog;
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{PeerDb, Recorded};
  use pactbox_chainweb_version::ChainwebVersion;
  use pactbox_value::json::Json;

  use crate::common::{Chainweb, FakeNet};

  /// A little after the recorded node's last block, in microseconds.
  const CLOCK: i64 = 1_795_729_700_000_000;

  fn fixture(name: &str) -> String {
    std::fs::read_to_string(pactbox_chainweb_fixtures::path(&format!("development-service/{name}")))
      .unwrap_or_else(|e| panic!("{name}: {e}"))
  }

  /// A peer with the recorded network: its genesis blocks, every recorded
  /// block, and the recorded node's cut.
  fn recorded_peer(version: &ChainwebVersion, source: &Recorded) -> Chainweb {
    let mut web = Chainweb {
      instance: version.name.clone(),
      ..Chainweb::default()
    };
    for chain in version.graph.chains() {
      let payload = genesis_payload(version, chain).expect("recorded").expect("valid");
      let header = genesis_header(version, chain, payload.payload.hash).expect("a genesis header");
      web.payloads.insert(payload.payload.hash, payload);
      web.tip.insert(chain, header.hash());
      web.headers.insert(header.hash(), header);
    }
    for (header, payload) in source.all() {
      web.payloads.insert(payload.payload.hash, payload.clone());
      web.headers.insert(header.hash(), header.clone());
      let tip = web.tip.entry(header.chain()).or_insert(header.hash());
      if web.headers[tip].height() < header.height() {
        *tip = header.hash();
      }
    }
    web
  }

  /// A bare HTTP/1.1 exchange: the status, content type and body.
  fn exchange(address: SocketAddr, e: &Json) -> (u16, Option<String>, String) {
    let field = |k: &str| e.get(k).and_then(Json::as_str);
    let mut request = format!(
      "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n",
      field("method").expect("a method"),
      field("path").expect("a path")
    );
    if let Some(accept) = field("accept") {
      let _ = write!(request, "Accept: {accept}\r\n");
    }
    let body = field("body");
    if let Some(body) = body {
      let content_type = field("contentType").unwrap_or("application/json");
      let _ = write!(
        request,
        "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
        body.len()
      );
    }
    request.push_str("\r\n");
    request.push_str(body.unwrap_or(""));
    let mut stream = TcpStream::connect(address).expect("the node listens");
    stream.write_all(request.as_bytes()).expect("sent");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("a reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("a response");
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    let content_type = head
      .lines()
      .find_map(|l| l.strip_prefix("content-type: "))
      .map(str::to_owned);
    (status, content_type, body.to_owned())
  }

  #[test]
  fn runs_the_recorded_network_and_serves_its_blocks_and_proofs_as_its_node_did() {
    let version = ChainwebVersion::development();
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-service-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    let source = Recorded::parse(&fixture("blocks.json")).expect("a recording");
    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("node.example.com", recorded_peer(&version, &source));
    let blocks = source.all().len() as u64;

    let store = Store::open(&dir, version.clone()).expect("the store");
    let init = {
      let store = store.clone();
      move || -> Result<Node, String> {
        let node = Node::open(store, Box::new(|| CLOCK)).map_err(|e| e.to_string())?;
        node.start_from_genesis().map_err(|e| e.to_string())?;
        Ok(node)
      }
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let running = Running::start(init, listener, AccessLog::Stdout).expect("the node starts");
    let mut follower = Follower::start(
      &store,
      net,
      PeerDb::of(&version, [peer]),
      Start::At(0),
      PayloadProviders::default()
        .resolve(&version, &PactChainConfig::default())
        .kinds(),
    )
    .expect("the genesis cut");
    let mut executed = 0;
    while follower.round(None).expect("the peer answers").from.is_some() {
      running.advance(follower.cut().clone()).expect("the node runs");
      for (chain, r) in running.progress().expect("the node runs") {
        executed += r.unwrap_or_else(|e| panic!("chain {chain}: {e}")).executed;
      }
    }
    assert_eq!(executed, blocks);

    let recorded = Json::parse(&fixture("service.json")).expect("JSON");
    let entries = recorded.get("service").and_then(Json::as_array).expect("entries");
    for e in entries {
      let name = e.get("name").and_then(Json::as_str).expect("a name");
      let (status, content_type, body) = exchange(running.address(), e);
      let mut expected = e.get("response").and_then(Json::as_str).expect("a body").to_owned();
      if name == "info" {
        // The package version is ours, not chainweb-node's.
        expected = expected.replace(
          "\"nodePackageVersion\":\"3.2.1\"",
          &format!("\"nodePackageVersion\":\"{}\"", env!("CARGO_PKG_VERSION")),
        );
      }
      assert_eq!(
        Some(status),
        e.get("status").map(Json::to_text).and_then(|s| s.parse().ok()),
        "{name}: {body}"
      );
      assert_eq!(
        content_type.as_deref(),
        e.get("responseType").and_then(Json::as_str),
        "{name}"
      );
      assert_eq!(body, expected, "{name}");
    }
  }
}
