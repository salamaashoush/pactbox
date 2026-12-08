//! Sources the tests index from, blocks built to order, and a dump of an
//! index's rows without their row ids, so that two indexes of the same
//! chain compare equal however they were filled.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use pactbox_api::{Command, CommandResult, ContMsg, PactRpc, Payload, PublicMeta, Signer};
use pactbox_chainweb_header::{BlockHeader, HeaderFields, genesis_header};
use pactbox_chainweb_indexer::{Heads, Source, SourceError};
use pactbox_chainweb_payload::{BlockOutputs, BlockTransactions, PayloadWithOutputs};
use pactbox_chainweb_sync::{BlockSource, Recorded, SourcedBlock};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::encode_base64url;
use pactbox_num::{Decimal, Integer};
use pactbox_value::names::DefPactId;
use pactbox_value::{Object, PactValue};
use rusqlite::Connection;

/// A source holding each chain's current branch, which a test can switch.
#[derive(Default)]
pub(crate) struct Branches {
  pub(crate) chains: BTreeMap<ChainId, Vec<SourcedBlock>>,
  /// Fail every call to `blocks` from this many on.
  pub(crate) fail_from: Option<usize>,
  pub(crate) calls: usize,
  /// What `local` answers, by code.
  pub(crate) locals: BTreeMap<String, String>,
}

impl Branches {
  pub(crate) fn of(blocks: impl IntoIterator<Item = SourcedBlock>) -> Self {
    let mut chains: BTreeMap<ChainId, Vec<SourcedBlock>> = BTreeMap::new();
    for b in blocks {
      chains.entry(b.0.chain()).or_default().push(b);
    }
    for blocks in chains.values_mut() {
      blocks.sort_by_key(|(h, _)| h.height());
    }
    Self {
      chains,
      ..Self::default()
    }
  }

  pub(crate) fn recorded(text: &str) -> Self {
    let recorded = Recorded::parse(text).expect("a recording");
    Self::of(recorded.all().iter().cloned())
  }
}

impl BlockSource for Branches {
  type Error = SourceError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, SourceError> {
    self.calls += 1;
    if self.fail_from.is_some_and(|n| self.calls >= n) {
      return Err(SourceError("the source went away".to_owned()));
    }
    Ok(
      self
        .chains
        .get(&chain)
        .into_iter()
        .flatten()
        .filter(|(h, _)| h.height() > after)
        .take(limit)
        .cloned()
        .collect(),
    )
  }
}

impl Source for Branches {
  fn heads(&mut self) -> Result<Heads, SourceError> {
    Ok(
      self
        .chains
        .iter()
        .filter_map(|(c, blocks)| blocks.last().map(|(h, _)| (*c, (h.height(), h.hash()))))
        .collect(),
    )
  }

  fn block(&mut self, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, SourceError> {
    Ok(
      self
        .chains
        .get(&chain)
        .and_then(|blocks| blocks.iter().find(|(h, _)| h.height() == height))
        .cloned(),
    )
  }

  fn local(&mut self, _chain: ChainId, command: &Command) -> Result<CommandResult, SourceError> {
    let payload = Payload::from_json(command.cmd.as_bytes()).map_err(|e| SourceError(e.to_string()))?;
    let PactRpc::Exec(exec) = payload.rpc else {
      return Err(SourceError("not an exec".to_owned()));
    };
    let answer = self
      .locals
      .iter()
      .find(|(code, _)| exec.code.contains(code.as_str()))
      .map(|(_, json)| json.clone())
      .ok_or_else(|| SourceError(format!("no local answer for {}", exec.code)))?;
    let data = match &exec.data {
      PactValue::Object(o) => o.clone(),
      _ => Arc::new(Object::default()),
    };
    let account = match data.get("account") {
      Some(PactValue::String(a)) => a.to_string(),
      _ => String::new(),
    };
    let text = format!(
      "{{\"gas\":0,\"result\":{{\"status\":\"success\",\"data\":{}}},\"reqKey\":\"{}\",\"logs\":null,\"metaData\":null,\"continuation\":null,\"txId\":null}}",
      answer.replace("$ACCOUNT", &account),
      command.hash.to_text()
    );
    CommandResult::from_json(text).map_err(|e| SourceError(e.to_string()))
  }

  fn changed(&mut self, _timeout: Duration) {}
}

/// A fresh index file of its own.
pub(crate) fn database(name: &str) -> PathBuf {
  static N: AtomicUsize = AtomicUsize::new(0);
  let dir = std::env::temp_dir().join(format!(
    "kda-indexer-{}-{}-{name}",
    std::process::id(),
    N.fetch_add(1, Ordering::Relaxed)
  ));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).expect("a temporary directory");
  dir.join("index.sqlite")
}

/// The recorded development network: every chain's genesis and the
/// blocks chainweb-node 3.2.1 made above it.
pub(crate) fn development_service() -> Branches {
  let version = ChainwebVersion::development();
  let text =
    std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-service/blocks.json")).expect("the recording");
  let mut source = Branches::recorded(&text);
  for (chain, blocks) in &mut source.chains {
    blocks.insert(0, genesis(&version, *chain));
  }
  source
}

/// An index of [`development_service`].
pub(crate) fn indexed_development(name: &str) -> PathBuf {
  let path = database(name);
  let (events, _) = tokio::sync::broadcast::channel(16);
  pactbox_chainweb_indexer::Writer::open(
    pactbox_chainweb_indexer::Config::new(path.clone(), ChainwebVersion::development()),
    development_service(),
    events,
  )
  .expect("the index opens")
  .catch_up()
  .expect("indexed");
  path
}

/// The recorded genesis block of `chain`.
pub(crate) fn genesis(version: &ChainwebVersion, chain: ChainId) -> SourcedBlock {
  let payload = pactbox_chainweb_genesis::genesis_payload(version, chain)
    .expect("a genesis payload")
    .expect("a valid genesis payload");
  let header = genesis_header(version, chain, payload.payload.hash).expect("a genesis header");
  (header, payload)
}

pub(crate) const COIN_HASH: [u8; 32] = [7; 32];

fn coin() -> String {
  "{\"namespace\":null,\"name\":\"coin\"}".to_owned()
}

pub(crate) fn decimal(text: &str) -> PactValue {
  PactValue::Decimal(Decimal::parse(text).expect("a decimal"))
}

fn string(s: &str) -> PactValue {
  PactValue::String(s.into())
}

/// An event's JSON in an output.
pub(crate) fn event_json(name: &str, params: &[PactValue]) -> String {
  let params: Vec<String> = params.iter().map(PactValue::to_stable_json).collect();
  format!(
    "{{\"params\":[{}],\"name\":\"{name}\",\"module\":{},\"moduleHash\":\"{}\"}}",
    params.join(","),
    coin(),
    encode_base64url(&COIN_HASH)
  )
}

pub(crate) fn transfer_json(from: &str, to: &str, amount: &str) -> String {
  event_json("TRANSFER", &[string(from), string(to), decimal(amount)])
}

/// A transaction of these events, its output's other fields given.
pub(crate) struct Tx {
  pub(crate) command: Command,
  pub(crate) events: Vec<String>,
  pub(crate) continuation: Option<String>,
  pub(crate) success: bool,
}

impl Tx {
  /// An exec signed by `key` from `sender` running `code`.
  pub(crate) fn exec(chain: ChainId, sender: &str, key: &str, code: &str, nonce: &str, events: Vec<String>) -> Self {
    let payload = Payload {
      rpc: PactRpc::Exec(pactbox_api::ExecMsg {
        code: code.to_owned(),
        data: PactValue::Object(Arc::new(Object::default())),
      }),
      nonce: nonce.to_owned(),
      meta: PublicMeta {
        chain_id: chain.to_string(),
        sender: sender.to_owned(),
        gas_limit: 1000,
        gas_price: Decimal::parse("0.00000001").expect("a decimal"),
        ttl: Integer::from(600),
        creation_time: Integer::from(1_700_000_000),
      },
      signers: vec![Signer {
        scheme: None,
        pub_key: key.to_owned(),
        address: None,
        clist: Vec::new(),
      }],
      verifiers: None,
      network_id: Some("development".to_owned()),
    };
    Self {
      command: Command::new(payload.to_json(), Vec::new()),
      events,
      continuation: None,
      success: true,
    }
  }

  /// The source step of a cross-chain transfer to `target`.
  pub(crate) fn crosschain(chain: ChainId, from: &str, to: &str, amount: &str, target: ChainId, nonce: &str) -> Self {
    let mut tx = Self::exec(
      chain,
      from,
      "k1",
      &format!("(coin.transfer-crosschain \"{from}\" \"{to}\" (read-keyset \"ks\") \"{target}\" {amount})"),
      nonce,
      vec![
        transfer_json(from, "", amount),
        event_json(
          "TRANSFER_XCHAIN",
          &[string(from), string(to), decimal(amount), string(&target.to_string())],
        ),
      ],
    );
    let id = tx.command.hash.to_text();
    tx.continuation = Some(format!(
      "{{\"executed\":null,\"pactId\":\"{id}\",\"stepHasRollback\":false,\"step\":0,\"yield\":{{\"data\":{{\"receiver\":\"{to}\"}},\"provenance\":{{\"targetChainId\":\"{target}\",\"moduleHash\":\"{}\"}}}},\"continuation\":{{\"args\":[],\"def\":\"coin.transfer-crosschain\"}},\"stepCount\":2}}",
      encode_base64url(&COIN_HASH)
    ));
    tx
  }

  /// The target step of the cross-chain transfer `pact_id`.
  pub(crate) fn redeem(chain: ChainId, pact_id: &str, to: &str, amount: &str) -> Self {
    let payload = Payload {
      rpc: PactRpc::Continuation(ContMsg {
        pact_id: DefPactId(pact_id.into()),
        step: 1,
        rollback: false,
        data: PactValue::Object(Arc::new(Object::default())),
        proof: Some("a-proof".to_owned()),
      }),
      nonce: format!("redeem {pact_id}"),
      meta: PublicMeta {
        chain_id: chain.to_string(),
        sender: "kadena-xchain-gas".to_owned(),
        gas_limit: 1000,
        gas_price: Decimal::parse("0.00000001").expect("a decimal"),
        ttl: Integer::from(600),
        creation_time: Integer::from(1_700_000_000),
      },
      signers: Vec::new(),
      verifiers: None,
      network_id: Some("development".to_owned()),
    };
    let continuation = format!(
      "{{\"executed\":null,\"pactId\":\"{pact_id}\",\"stepHasRollback\":false,\"step\":1,\"yield\":null,\"continuation\":{{\"args\":[],\"def\":\"coin.transfer-crosschain\"}},\"stepCount\":2}}"
    );
    Self {
      command: Command::new(payload.to_json(), Vec::new()),
      events: vec![
        transfer_json("", to, amount),
        event_json(
          "TRANSFER_XCHAIN_RECD",
          &[string(""), string(to), decimal(amount), string("0")],
        ),
      ],
      continuation: Some(continuation),
      success: true,
    }
  }

  pub(crate) fn output(&self, tx_id: u64) -> String {
    let result = if self.success {
      "{\"status\":\"success\",\"data\":\"Write succeeded\"}".to_owned()
    } else {
      "{\"status\":\"failure\",\"error\":{\"callStack\":[],\"type\":\"EvalError\",\"message\":\"no\",\"info\":\"<toplevel>:0\"}}".to_owned()
    };
    format!(
      "{{\"gas\":10,\"result\":{result},\"reqKey\":\"{}\",\"logs\":null,\"events\":[{}],\"metaData\":null,\"continuation\":{},\"txId\":{tx_id}}}",
      self.command.hash.to_text(),
      self.events.join(","),
      self.continuation.as_deref().unwrap_or("null")
    )
  }
}

/// A child of `parent` mined by `miner`, `salt` telling apart siblings.
pub(crate) fn child(parent: &BlockHeader, miner: &str, salt: u64, txs: &[Tx]) -> SourcedBlock {
  let coinbase = format!(
    "{{\"gas\":0,\"result\":{{\"status\":\"success\",\"data\":\"Write succeeded\"}},\"reqKey\":\"{}\",\"logs\":null,\"events\":[{}],\"metaData\":null,\"continuation\":null,\"txId\":null}}",
    encode_base64url(parent.hash().to_string().as_bytes()),
    transfer_json("", miner, "2.3")
  );
  let payload = PayloadWithOutputs::new(
    BlockTransactions {
      miner_data: format!("{{\"account\":\"{miner}\",\"predicate\":\"keys-all\",\"public-keys\":[]}}").into_bytes(),
      transactions: txs.iter().map(|t| t.command.to_json().into_bytes()).collect(),
    },
    BlockOutputs {
      coinbase: coinbase.into_bytes(),
      outputs: txs
        .iter()
        .enumerate()
        .map(|(i, t)| t.output(salt * 100 + i as u64).into_bytes())
        .collect(),
    },
  );
  let p = parent.fields();
  let header = BlockHeader::new(HeaderFields {
    parent: parent.hash(),
    height: p.height + 1,
    creation_time: p.creation_time + 30_000_000,
    payload_hash: payload.payload.hash,
    nonce: salt,
    ..p.clone()
  });
  (header, payload)
}

/// Every row of the index, without row ids: rows that point at others
/// name them by chain, height and position.
pub(crate) fn dump(path: &Path) -> String {
  let conn = Connection::open(path).expect("the index");
  let queries = [
    "SELECT chain, floor, head_height, hex(head_hash), blocks, transactions, gas FROM chains ORDER BY chain",
    "SELECT chain, height, hex(hash), creation_time, hex(header), miner, hex(coinbase), transactions, gas FROM blocks ORDER BY chain, height",
    "SELECT chain, height, position, hex(request_key), sender, success, gas, pact_id, step, block_time FROM transactions ORDER BY chain, height, position",
    "SELECT t.chain, t.height, t.position, s.position, s.pubkey FROM signers s JOIN transactions t ON t.id = s.tx ORDER BY 1, 2, 3, 4",
    "SELECT e.chain, e.height, coalesce(t.position, -1), e.position, e.qualified, hex(e.module_hash), e.params FROM events e LEFT JOIN transactions t ON t.id = e.tx ORDER BY 1, 2, 3, 4",
    "SELECT e.chain, e.height, coalesce(t.position, -1), e.position, x.module, x.token, x.sender, x.receiver, x.amount FROM transfers x JOIN events e ON e.id = x.event LEFT JOIN transactions t ON t.id = x.tx ORDER BY 1, 2, 3, 4",
    "SELECT c.pact_id, c.target_chain, s.chain, s.height, t.chain, t.height FROM crosschain c LEFT JOIN transfers s ON s.id = c.source LEFT JOIN transfers t ON t.id = c.target ORDER BY 1",
    "SELECT module, account, chain, token, stale FROM accounts ORDER BY 1, 2, 3, 4",
    "SELECT m.chain, m.name, t.height, t.position FROM modules m JOIN transactions t ON t.id = m.tx ORDER BY 1, 2, 3, 4",
    "SELECT t.chain, t.height, t.position FROM transaction_code c JOIN transactions t ON t.id = c.rowid WHERE transaction_code MATCH 'coin' ORDER BY 1, 2, 3",
  ];
  let mut out = String::new();
  for q in queries {
    let mut stmt = conn.prepare(q).expect(q);
    let columns = stmt.column_count();
    let mut rows = stmt.query([]).expect(q);
    while let Some(r) = rows.next().expect("a row") {
      let cells: Vec<String> = (0..columns)
        .map(|i| match r.get_ref(i).expect("a cell") {
          rusqlite::types::ValueRef::Null => "null".to_owned(),
          rusqlite::types::ValueRef::Integer(n) => n.to_string(),
          rusqlite::types::ValueRef::Real(_) => "real".to_owned(),
          rusqlite::types::ValueRef::Text(t) | rusqlite::types::ValueRef::Blob(t) => {
            String::from_utf8_lossy(t).into_owned()
          },
        })
        .collect();
      out.push_str(&cells.join("|"));
      out.push('\n');
    }
    out.push_str("--\n");
  }
  out
}
