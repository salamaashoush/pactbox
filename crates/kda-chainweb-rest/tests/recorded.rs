//! The service API over chainweb-node 3.2.1's development network
//! (`kda-chainweb-data/fixtures/development-service`), served from the
//! blocks that node made: every recorded request about blocks, payloads
//! and proofs answered with the node's status, content type and body, byte
//! for byte, and the header and block update streams sending the node's
//! events for the blocks after the cut they opened at.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::fmt::Write as _;
  use std::io::{BufRead, BufReader, Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::ops::{Bound, RangeBounds};
  use std::sync::{Arc, Mutex, mpsc};

  use kda_chainweb_data::genesis_payload;
  use kda_chainweb_header::{BlockHash, BlockHeader, genesis_header};
  use kda_chainweb_pact::LocalResult;
  use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
  use kda_chainweb_rest::{AccessLog, Backend, Internal, Refused, Service, SpvFailure};
  use kda_chainweb_spv::OutputProof;
  use kda_chainweb_sync::Recorded;
  use kda_chainweb_version::{ChainId, ChainwebVersion};
  use kda_pact_api::LocalOptions;
  use kda_pact_api::{Command, CommandResult};
  use kda_pact_crypto::{PactHash, decode_base64url};
  use kda_pact_value::json::Json;
  use tokio::sync::Notify;

  const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../kda-chainweb-data/fixtures/development-service"
  );

  fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
  }

  /// The cut the test moves while the server answers from it.
  type SharedCut = Arc<Mutex<BTreeMap<ChainId, BlockHeader>>>;

  /// The recorded node's blocks, genesis included, and a cut the test moves.
  struct Blocks {
    version: ChainwebVersion,
    headers: BTreeMap<BlockHash, BlockHeader>,
    payloads: BTreeMap<PayloadHash, PayloadWithOutputs>,
    cut: SharedCut,
  }

  impl Blocks {
    fn recorded() -> Self {
      let version = ChainwebVersion::development();
      let recorded = Recorded::parse(&fixture("blocks.json")).expect("a recording");
      let mut headers = BTreeMap::new();
      let mut payloads = BTreeMap::new();
      let mut cut: BTreeMap<ChainId, BlockHeader> = BTreeMap::new();
      for chain in version.graph.chains() {
        let payload = genesis_payload(&version, chain).expect("recorded").expect("valid");
        let header = genesis_header(&version, chain, payload.payload.hash).expect("a genesis header");
        payloads.insert(payload.payload.hash, payload);
        cut.insert(chain, header.clone());
        headers.insert(header.hash(), header);
      }
      for (header, payload) in recorded.all() {
        payloads.insert(payload.payload.hash, payload.clone());
        headers.insert(header.hash(), header.clone());
        if cut[&header.chain()].height() < header.height() {
          cut.insert(header.chain(), header.clone());
        }
      }
      Self {
        version,
        headers,
        payloads,
        cut: Arc::new(Mutex::new(cut)),
      }
    }

    fn head(&self, chain: ChainId) -> Option<BlockHeader> {
      self.cut.lock().expect("the cut").get(&chain).cloned()
    }
  }

  fn unrecorded() -> Internal {
    Internal("not recorded".to_owned())
  }

  impl Backend for Blocks {
    fn version(&self) -> &ChainwebVersion {
      &self.version
    }

    fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
      Ok(self.cut.lock().expect("the cut").values().cloned().collect())
    }

    fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
      let mut at = self.head(chain);
      while let Some(h) = at.take_if(|h| h.height() > height) {
        at = self.headers.get(&h.parent()).cloned();
      }
      Ok(at.filter(|h| h.height() == height))
    }

    fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
      Ok(self.headers.get(hash).filter(|h| h.chain() == chain).cloned())
    }

    fn headers_from(
      &self,
      chain: ChainId,
      from: Bound<(u64, BlockHash)>,
      max: Option<u64>,
      limit: usize,
    ) -> Result<Vec<BlockHeader>, Internal> {
      let mut all: Vec<&BlockHeader> = self.headers.values().filter(|h| h.chain() == chain).collect();
      all.sort_by_key(|h| (h.height(), h.hash()));
      Ok(
        all
          .into_iter()
          .filter(|h| (from, Bound::Unbounded).contains(&(h.height(), h.hash())))
          .take_while(|h| max.is_none_or(|m| h.height() <= m))
          .take(limit)
          .cloned()
          .collect(),
      )
    }

    fn payload(&self, _chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal> {
      Ok(self.payloads.get(hash).cloned())
    }

    fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
      let mut at = self.head(chain);
      while let Some(h) = at {
        let holds = self.payloads[&h.payload_hash()].outputs.outputs.iter().any(|o| {
          let json = Json::parse(std::str::from_utf8(o).expect("UTF-8")).expect("JSON");
          json.get("reqKey").and_then(Json::as_str) == Some(&key.to_text())
        });
        if holds {
          return Ok(Some(h));
        }
        at = self.headers.get(&h.parent()).cloned();
      }
      Ok(None)
    }

    fn send(&mut self, _: ChainId, _: &[Command]) -> Result<Vec<PactHash>, Refused> {
      Err(Refused::Internal(unrecorded()))
    }

    fn local(&mut self, _: ChainId, _: &Command, _: LocalOptions) -> Result<LocalResult, Refused> {
      Err(Refused::Internal(unrecorded()))
    }

    fn poll(&self, _: ChainId, _: &PactHash, _: u64) -> Result<Option<CommandResult>, Internal> {
      Err(unrecorded())
    }

    fn spv(&mut self, _: ChainId, _: &PactHash, _: ChainId) -> Result<OutputProof, SpvFailure> {
      Err(SpvFailure::Internal(unrecorded()))
    }

    fn header_stream(&self) -> bool {
      true
    }
  }

  /// Serves the recorded blocks on a thread of their own: its address, the
  /// cut the test moves, and what wakes the update streams.
  fn serve() -> (SocketAddr, SharedCut, Arc<Notify>) {
    let (ready, started) = mpsc::channel();
    std::thread::spawn(move || {
      let blocks = Blocks::recorded();
      let cut = Arc::clone(&blocks.cut);
      kda_chainweb_rest::install(Box::new(blocks));
      let notify = Arc::new(Notify::new());
      let log = std::env::temp_dir().join(format!("kda-chainweb-rest-recorded-{}.log", std::process::id()));
      let service = Service {
        log: Arc::new(AccessLog::File(Mutex::new(std::io::LineWriter::new(
          std::fs::File::create(log).expect("a log"),
        )))),
        blocks: Arc::clone(&notify),
      };
      let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
      runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        ready
          .send((listener.local_addr().expect("an address"), cut, notify))
          .expect("the test waits");
        axum::serve(
          listener,
          kda_chainweb_rest::router(service).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("served");
      });
    });
    started.recv().expect("the server starts")
  }

  struct Reply {
    status: u16,
    content_type: Option<String>,
    body: String,
  }

  /// A bare HTTP/1.1 exchange.
  fn exchange(address: SocketAddr, e: &Json) -> Reply {
    let field = |k: &str| e.get(k).and_then(Json::as_str);
    let method = field("method").expect("a method");
    let path = field("path").expect("a path");
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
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
    let mut stream = TcpStream::connect(address).expect("the server listens");
    stream.write_all(request.as_bytes()).expect("sent");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("a reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("a response");
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    let content_type = head
      .lines()
      .find_map(|l| {
        l.strip_prefix("content-type: ")
          .or_else(|| l.strip_prefix("Content-Type: "))
      })
      .map(str::to_owned);
    Reply {
      status,
      content_type,
      body: body.to_owned(),
    }
  }

  #[test]
  fn answers_every_recorded_request_as_the_node_did() {
    let (address, _, _) = serve();
    let recorded = Json::parse(&fixture("service.json")).expect("JSON");
    let entries = recorded.get("service").and_then(Json::as_array).expect("entries");
    assert!(entries.len() > 100);
    for e in entries {
      let name = e.get("name").and_then(Json::as_str).expect("a name");
      let reply = exchange(address, e);
      let status = e.get("status").map(Json::to_text).and_then(|s| s.parse().ok());
      let content_type = e.get("responseType").and_then(Json::as_str).map(str::to_owned);
      let mut body = e.get("response").and_then(Json::as_str).expect("a body").to_owned();
      if name == "info" {
        // The package version is ours, not chainweb-node's.
        body = body.replace(
          "\"nodePackageVersion\":\"3.2.1\"",
          &format!("\"nodePackageVersion\":\"{}\"", env!("CARGO_PKG_VERSION")),
        );
      }
      assert_eq!(Some(reply.status), status, "{name}: {}", reply.body);
      assert_eq!(reply.content_type, content_type, "{name}");
      assert_eq!(reply.body, body, "{name}");
    }
  }

  fn text(s: &str) -> Json {
    Json::String(s.to_owned())
  }

  /// `0x` and 32 bytes of `b`.
  fn hex32(b: u8) -> Json {
    text(&format!("0x{}", format!("{b:02x}").repeat(32)))
  }

  /// `j` with each of `fields` set, or removed for `None`.
  fn edit(j: &Json, fields: &[(&str, Option<Json>)]) -> Json {
    let Json::Object(m) = j else { panic!("an object") };
    let mut m = m.clone();
    for (k, v) in fields {
      match v {
        Some(v) => m.insert((*k).to_owned(), v.clone()),
        None => m.remove(*k),
      };
    }
    Json::Object(m)
  }

  /// A hex quantity of `j` plus `n`.
  fn plus(j: &Json, key: &str, n: u64) -> Json {
    let hex = j
      .get(key)
      .and_then(Json::as_str)
      .and_then(|h| h.strip_prefix("0x"))
      .expect("hex");
    text(&format!("{:#x}", u64::from_str_radix(hex, 16).expect("hex") + n))
  }

  fn eth_request(tx: &Json, blocks: &[Json], receipts: &[Json]) -> String {
    let mut m = BTreeMap::new();
    m.insert("transactionHash".to_owned(), tx.clone());
    m.insert("blocks".to_owned(), Json::Array(blocks.to_vec()));
    m.insert("receipts".to_owned(), Json::Array(receipts.to_vec()));
    Json::Object(m).encode()
  }

  /// The recorded `/spv/eth` requests by name, rebuilt from the recorded
  /// block and receipts as they were made: blocks after it chained by
  /// parent hash or not, receipts missing or reordered, fields missing.
  fn eth_requests(recorded: &Json) -> BTreeMap<&'static str, String> {
    let block = recorded.get("block").expect("a block");
    let all = recorded.get("receipts").and_then(Json::as_array).expect("receipts");
    let tx = |i: usize| block.get("transactions").and_then(Json::as_array).expect("hashes")[i].clone();
    let hash = block.get("hash").cloned();
    let next = edit(
      block,
      &[
        ("parentHash", hash.clone()),
        ("number", Some(plus(block, "number", 1))),
        ("hash", Some(hex32(0x22))),
        ("transactions", Some(Json::Array(Vec::new()))),
        ("gasUsed", Some(text("0x0"))),
        ("timestamp", Some(plus(block, "timestamp", 13))),
      ],
    );
    let third = edit(
      &next,
      &[
        ("parentHash", Some(hex32(0x22))),
        ("number", Some(plus(block, "number", 2))),
        ("hash", Some(hex32(0x33))),
      ],
    );
    let junk = edit(
      &next,
      &[
        ("parentHash", Some(hex32(0x44))),
        ("number", Some(plus(block, "number", 3))),
        ("hash", Some(hex32(0x55))),
      ],
    );
    let broken = edit(&next, &[("parentHash", Some(hex32(0x66))), ("hash", hash)]);
    let later = edit(&next, &[("transactions", Some(Json::Array(vec![tx(17)])))]);
    let one = std::slice::from_ref(block);
    let reversed: Vec<Json> = all.iter().rev().cloned().collect();
    let no_status: Vec<Json> = all.iter().map(|r| edit(r, &[("status", None)])).collect();
    [
      ("eth spv", eth_request(&tx(17), one, all)),
      ("eth spv first tx", eth_request(&tx(0), one, all)),
      ("eth spv on chain 3", eth_request(&tx(17), one, all)),
      ("eth spv tx missing", eth_request(&hex32(0x11), one, all)),
      ("eth spv receipt missing", eth_request(&tx(17), one, &all[..40])),
      ("eth spv receipts reordered", eth_request(&tx(17), one, &reversed)),
      ("eth spv no blocks", eth_request(&tx(17), &[], all)),
      ("eth spv bad tx hash", eth_request(&text("0x11"), one, all)),
      (
        "eth spv tx hash no prefix",
        eth_request(&text(&"11".repeat(32)), one, all),
      ),
      ("eth spv empty object", "{}".to_owned()),
      ("eth spv not json", "nope".to_owned()),
      (
        "eth spv block missing field",
        eth_request(&tx(17), &[edit(block, &[("mixHash", None)])], all),
      ),
      ("eth spv receipt missing field", eth_request(&tx(17), one, &no_status)),
      (
        "eth spv broken root",
        eth_request(&tx(17), &[edit(block, &[("receiptsRoot", Some(hex32(0)))])], all),
      ),
      (
        "eth spv extra headers",
        eth_request(&tx(17), &[junk, third, next, block.clone()], all),
      ),
      (
        "eth spv broken extra chain",
        eth_request(&tx(17), &[block.clone(), broken], all),
      ),
      (
        "eth spv tx in later block",
        eth_request(&tx(17), &[later, block.clone()], all),
      ),
    ]
    .into_iter()
    .collect()
  }

  #[test]
  fn answers_the_recorded_ethereum_proof_requests() {
    let (address, _, _) = serve();
    let recorded = Json::parse(&fixture("eth.json")).expect("JSON");
    let bodies = eth_requests(&recorded);
    let exchanges = recorded.get("exchanges").and_then(Json::as_array).expect("exchanges");
    for e in exchanges {
      let name = e.get("name").and_then(Json::as_str).expect("a name");
      let mut m = BTreeMap::new();
      m.insert("path".to_owned(), e.get("path").cloned().expect("a path"));
      match bodies.get(name) {
        Some(body) => {
          m.insert("method".to_owned(), text("POST"));
          m.insert("body".to_owned(), text(body));
        },
        None => {
          m.insert("method".to_owned(), text("GET"));
        },
      }
      let reply = exchange(address, &Json::Object(m));
      let status = e.get("status").map(Json::to_text).and_then(|s| s.parse().ok());
      assert_eq!(Some(reply.status), status, "{name}: {}", reply.body);
      assert_eq!(
        reply.content_type.as_deref(),
        e.get("responseType").and_then(Json::as_str),
        "{name}"
      );
      assert_eq!(
        Some(reply.body.as_str()),
        e.get("response").and_then(Json::as_str),
        "{name}"
      );
    }
  }

  /// Reads server-sent events off a chunked response.
  struct Events {
    reader: BufReader<TcpStream>,
    buffer: String,
  }

  impl Events {
    fn open(address: SocketAddr, path: &str) -> Self {
      let mut stream = TcpStream::connect(address).expect("the server listens");
      write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("sent");
      let mut reader = BufReader::new(stream);
      let mut line = String::new();
      loop {
        line.clear();
        reader.read_line(&mut line).expect("a header");
        if line == "\r\n" {
          break;
        }
        if let Some(t) = line.strip_prefix("content-type: ") {
          assert_eq!(t.trim_end(), "text/event-stream");
        }
      }
      Self {
        reader,
        buffer: String::new(),
      }
    }

    fn next(&mut self) -> String {
      loop {
        if let Some(end) = self.buffer.find("\n\n") {
          let event = self.buffer[..end + 2].to_owned();
          self.buffer.drain(..end + 2);
          return event;
        }
        let mut size = String::new();
        self.reader.read_line(&mut size).expect("a chunk");
        let size = usize::from_str_radix(size.trim_end(), 16).expect("a chunk size");
        let mut chunk = vec![0; size + 2];
        self.reader.read_exact(&mut chunk).expect("a chunk");
        self
          .buffer
          .push_str(std::str::from_utf8(&chunk[..size]).expect("UTF-8"));
      }
    }
  }

  fn stream_matches(path: &str, recording: &str) {
    let (address, cut, notify) = serve();
    let blocks = Blocks::recorded();
    let start = Json::parse(&fixture("stream-cut.json")).expect("JSON");
    let hashes = start.get("hashes").expect("hashes");
    {
      let mut cut = cut.lock().expect("the cut");
      for chain in blocks.version.graph.chains() {
        let hash = hashes
          .get(&chain.to_string())
          .and_then(|h| h.get("hash"))
          .and_then(Json::as_str)
          .and_then(BlockHash::parse)
          .expect("a hash");
        cut.insert(chain, blocks.headers[&hash].clone());
      }
    }
    let mut events = Events::open(address, path);
    let recorded = fixture(recording);
    let expected: Vec<&str> = recorded.split_inclusive("\n\n").collect();
    assert!(expected.len() >= 10);
    for event in expected {
      let data = Json::parse(event.split_once("data:").expect("data").1.trim_end()).expect("JSON");
      let hash = data
        .get("header")
        .and_then(|h| h.get("hash"))
        .and_then(Json::as_str)
        .and_then(BlockHash::parse)
        .expect("a hash");
      let header = blocks.headers[&hash].clone();
      cut.lock().expect("the cut").insert(header.chain(), header);
      notify.notify_waiters();
      assert_eq!(events.next(), event);
    }
  }

  #[test]
  fn streams_each_new_header_as_the_node_did() {
    stream_matches("/chainweb/0.0/development/header/updates", "header-updates.txt");
  }

  #[test]
  fn streams_each_new_block_as_the_node_did() {
    stream_matches("/chainweb/0.0/development/block/updates", "block-updates.txt");
  }

  #[test]
  fn every_recorded_payload_is_the_one_its_header_names() {
    let blocks = Blocks::recorded();
    for header in blocks.headers.values() {
      let payload = &blocks.payloads[&header.payload_hash()];
      assert_eq!(payload.payload.hash, header.payload_hash());
      for output in &payload.outputs.outputs {
        let json = Json::parse(std::str::from_utf8(output).expect("UTF-8")).expect("JSON");
        let key = json.get("reqKey").and_then(Json::as_str).expect("a request key");
        assert_eq!(decode_base64url(key.as_bytes()).map(|k| k.len()), Ok(32));
      }
    }
  }

  /// Chainweb's binary payloads, which the recording has none of: lengths
  /// and bytes, big-endian, then the three hashes.
  #[test]
  fn serves_payloads_in_the_binary_encoding() {
    let (address, _, _) = serve();
    let blocks = Blocks::recorded();
    let payload = blocks
      .payloads
      .values()
      .find(|p| p.transactions.transactions.len() == 3)
      .expect("a block of three commands");
    let path = format!(
      "/chainweb/0.0/development/chain/0/payload/{}/outputs",
      payload.payload.hash
    );
    let mut stream = TcpStream::connect(address).expect("the server listens");
    write!(
      stream,
      "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAccept: application/octet-stream\r\n\r\n"
    )
    .expect("sent");
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).expect("a reply");
    let at = reply.windows(4).position(|w| w == b"\r\n\r\n").expect("a response") + 4;
    let body = &reply[at..];
    let word = |at: usize| u64::from_be_bytes(body[at..at + 8].try_into().expect("eight bytes"));
    assert_eq!(word(0), 3);
    let mut offset = 8;
    for (tx, output) in payload.transactions.transactions.iter().zip(&payload.outputs.outputs) {
      for item in [tx, output] {
        let len = usize::try_from(word(offset)).expect("a length");
        assert_eq!(&body[offset + 8..offset + 8 + len], item.as_slice());
        offset += 8 + len;
      }
    }
    assert_eq!(&body[body.len() - 96..body.len() - 64], &payload.payload.hash.0);
  }
}
