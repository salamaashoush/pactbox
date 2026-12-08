//! Ingestion: recorded blocks index with their derived records, a
//! reorganisation at any depth leaves the index a fresh index of the new
//! branch would be, and a writer stopped part-way resumes to the same.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use pactbox_api::{Command, CommandResult};
use pactbox_chainweb_indexer::{Config, Heads, Source, SourceError, Writer};
use pactbox_chainweb_sync::{BlockSource, SourcedBlock};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use rusqlite::Connection;
use tokio::sync::broadcast;

use crate::support::{Branches, Tx, child, database, development_service, dump, genesis, transfer_json};

/// A source the test keeps a hand on while the writer reads it.
#[derive(Clone)]
struct Shared(Rc<RefCell<Branches>>);

impl BlockSource for Shared {
  type Error = SourceError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, SourceError> {
    self.0.borrow_mut().blocks(chain, after, limit)
  }
}

impl Source for Shared {
  fn heads(&mut self) -> Result<Heads, SourceError> {
    self.0.borrow_mut().heads()
  }

  fn block(&mut self, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, SourceError> {
    self.0.borrow_mut().block(chain, height)
  }

  fn local(&mut self, chain: ChainId, command: &Command) -> Result<CommandResult, SourceError> {
    self.0.borrow_mut().local(chain, command)
  }

  fn changed(&mut self, timeout: Duration) {
    self.0.borrow_mut().changed(timeout);
  }
}

fn writer<S: Source>(path: &std::path::Path, version: ChainwebVersion, source: S, page: usize) -> Writer<S> {
  let mut config = Config::new(path.to_owned(), version);
  config.page = page;
  let (events, _) = broadcast::channel(16);
  Writer::open(config, source, events).expect("the index opens")
}

fn count(conn: &Connection, sql: &str) -> i64 {
  conn.query_row(sql, [], |r| r.get(0)).expect(sql)
}

#[test]
fn development_blocks_index_with_their_records() {
  let path = database("development");
  let source = development_service();
  let heights: Vec<(ChainId, u64)> = source
    .chains
    .iter()
    .map(|(c, b)| (*c, b.last().map_or(0, |(h, _)| h.height())))
    .collect();
  let total: usize = source.chains.values().map(Vec::len).sum();
  let mut w = writer(&path, ChainwebVersion::development(), source, 7);
  w.catch_up().expect("indexed");
  let conn = Connection::open(&path).expect("the index");
  for (chain, height) in heights {
    let head: i64 = conn
      .query_row("SELECT head_height FROM chains WHERE chain = ?", [chain.0], |r| {
        r.get(0)
      })
      .expect("a chain row");
    assert_eq!(u64::try_from(head).ok(), Some(height), "chain {chain}");
  }
  assert_eq!(
    count(&conn, "SELECT count(*) FROM blocks"),
    i64::try_from(total).expect("a count")
  );
  assert_eq!(
    count(&conn, "SELECT sum(blocks) FROM chains"),
    i64::try_from(total).expect("a count")
  );
  assert_eq!(
    count(&conn, "SELECT count(*) FROM transactions"),
    count(&conn, "SELECT sum(transactions) FROM chains")
  );
  // The deployment of `free.ev-test` on chain 0 at 7, found by its code.
  let (chain, height, name): (u32, i64, String) = conn
    .query_row(
      "SELECT m.chain, m.height, m.name FROM modules m WHERE m.name = 'free.ev-test'",
      [],
      |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .expect("the module");
  assert_eq!((chain, height, name.as_str()), (0, 7, "free.ev-test"));
  // The deployment and the calls into it name the module in their code.
  assert_eq!(
    count(
      &conn,
      "SELECT count(*) FROM transaction_code WHERE transaction_code MATCH '\"ev-test\"'
       AND rowid IN (SELECT tx FROM modules WHERE name = 'free.ev-test')"
    ),
    1
  );
  assert!(
    count(
      &conn,
      "SELECT count(*) FROM transaction_code WHERE transaction_code MATCH '\"ev-test\"'"
    ) > 1
  );
  for name in ["free.ev-test.NOTE", "free.ev-test.FLAG", "free.ev-test.REF"] {
    assert!(
      count(
        &conn,
        &format!("SELECT count(*) FROM events WHERE qualified = '{name}'")
      ) >= 1,
      "{name}"
    );
  }
  // The cross-chain transfer from chain 0 at 14, redeemed on chain 1 at 19
  // after a failed attempt at 18.
  let (source, target, to): (i64, i64, u32) = conn
    .query_row(
      "SELECT s.height, t.height, c.target_chain FROM crosschain c
       JOIN transfers s ON s.id = c.source JOIN transfers t ON t.id = c.target",
      [],
      |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .expect("one paired cross-chain transfer");
  assert_eq!((source, target, to), (14, 19, 1));
  assert_eq!(count(&conn, "SELECT count(*) FROM crosschain"), 1);
  // Every block's coinbase pays its miner.
  assert!(
    count(&conn, "SELECT count(*) FROM transfers WHERE tx IS NULL AND sender = ''")
      >= i64::try_from(total).expect("a count") - 20
  );
  assert!(count(&conn, "SELECT count(*) FROM accounts WHERE stale = 1") > 0);
  assert!(count(&conn, "SELECT count(*) FROM signers") > 0);
}

#[test]
fn mainnet_blocks_index_from_the_first_the_source_holds() {
  let path = database("mainnet");
  let text = std::fs::read_to_string(pactbox_chainweb_fixtures::path("mainnet01-recent.json")).expect("the recording");
  let source = Branches::recorded(&text);
  let lowest: Vec<(ChainId, u64)> = source
    .chains
    .iter()
    .map(|(c, b)| (*c, b.first().map_or(0, |(h, _)| h.height())))
    .collect();
  let mut config = Config::new(path.clone(), ChainwebVersion::mainnet01());
  config.floor = Some(7_439_000);
  let (events, mut indexed) = broadcast::channel(64);
  let mut w = Writer::open(config, source, events).expect("the index opens");
  w.catch_up().expect("indexed");
  let conn = Connection::open(&path).expect("the index");
  for (chain, low) in lowest {
    let floor: i64 = conn
      .query_row("SELECT floor FROM chains WHERE chain = ?", [chain.0], |r| r.get(0))
      .expect("a chain row");
    assert_eq!(u64::try_from(floor).ok(), Some(low), "chain {chain}");
  }
  assert_eq!(count(&conn, "SELECT count(*) FROM blocks"), 80);
  assert_eq!(
    count(&conn, "SELECT count(*) FROM transfers WHERE tx IS NULL"),
    80,
    "one coinbase transfer per block"
  );
  assert!(count(&conn, "SELECT count(*) FROM transactions") > 0);
  let mut commits = 0;
  while indexed.try_recv().is_ok() {
    commits += 1;
  }
  assert!(commits >= 20);
}

const ALICE: &str = "k:alice";

/// Chain 0 grown `n` blocks above genesis, a transfer to `bob-<h>` in each,
/// and at `xchain_at` the source step of a cross-chain transfer to chain
/// 1; a branch whose blocks above `fork` carry `salt`.
fn chain0(n: u64, fork: u64, salt: u64, xchain_at: u64) -> (Vec<SourcedBlock>, Tx) {
  let version = ChainwebVersion::development();
  let c = ChainId(0);
  let mut blocks = vec![genesis(&version, c)];
  let xchain = Tx::crosschain(c, ALICE, "k:carol", "1.5", ChainId(1), "x");
  for h in 1..=n {
    let s = if h > fork { salt } else { 0 };
    let mut txs = vec![Tx::exec(
      c,
      ALICE,
      "alice-key",
      "(coin.transfer \"k:alice\" \"k:bob\" 1.0)",
      &format!("t-{h}-{s}"),
      vec![transfer_json(ALICE, &format!("k:bob-{h}-{s}"), "1.0")],
    )];
    if h == xchain_at.min(fork + 1) {
      txs.push(Tx::crosschain(c, ALICE, "k:carol", "1.5", ChainId(1), "x"));
    }
    let parent = &blocks.last().expect("a parent").0;
    blocks.push(child(parent, &format!("miner-{s}"), h * 10 + s, &txs));
  }
  (blocks, xchain)
}

fn chain1(n: u64, redeem: &Tx, at: u64) -> Vec<SourcedBlock> {
  let version = ChainwebVersion::development();
  let c = ChainId(1);
  let mut blocks = vec![genesis(&version, c)];
  for h in 1..=n {
    let txs = if h == at {
      vec![Tx::redeem(c, &redeem.command.hash.to_text(), "k:carol", "1.5")]
    } else {
      Vec::new()
    };
    let parent = &blocks.last().expect("a parent").0;
    blocks.push(child(parent, "miner-1", h, &txs));
  }
  blocks
}

fn branches(n: u64, fork: u64, salt: u64) -> Branches {
  let (zero, xchain) = chain0(n, fork, salt, 58);
  Branches::of(zero.into_iter().chain(chain1(60, &xchain, 59)))
}

#[test]
fn a_reorganisation_leaves_the_index_of_the_new_branch() {
  for depth in [1, 5, 50] {
    for longer in [0, 2] {
      let n = 60;
      let fork = n - depth;
      let shared = Shared(Rc::new(RefCell::new(branches(n, n, 0))));
      let path = database("reorg");
      let mut w = writer(&path, ChainwebVersion::development(), shared.clone(), 10);
      w.catch_up().expect("the first branch");
      let before = dump(&path);
      assert!(before.contains("k:bob-60-0"));
      *shared.0.borrow_mut() = branches(n + longer, fork, 7);
      w.catch_up().expect("the second branch");
      let fresh = database("fresh");
      writer(
        &fresh,
        ChainwebVersion::development(),
        branches(n + longer, fork, 7),
        10,
      )
      .catch_up()
      .expect("the second branch, fresh");
      assert_eq!(dump(&path), dump(&fresh), "depth {depth}, {longer} longer");
      assert_ne!(before, dump(&path));
      let conn = Connection::open(&path).expect("the index");
      assert_eq!(
        count(
          &conn,
          "SELECT count(*) FROM crosschain WHERE source IS NOT NULL AND target IS NOT NULL"
        ),
        1,
        "depth {depth}: the cross-chain transfer stays paired"
      );
    }
  }
}

#[test]
fn a_writer_stopped_part_way_resumes_to_the_same_index() {
  let path = database("resume");
  let mut failing = branches(60, 60, 0);
  failing.fail_from = Some(4);
  let mut w = writer(&path, ChainwebVersion::development(), failing, 10);
  assert!(w.catch_up().is_err());
  drop(w);
  let conn = Connection::open(&path).expect("the index");
  let partial = count(&conn, "SELECT count(*) FROM blocks");
  assert!(partial > 0 && partial < 122, "{partial} blocks before the failure");
  drop(conn);
  writer(&path, ChainwebVersion::development(), branches(60, 60, 0), 10)
    .catch_up()
    .expect("resumed");
  let fresh = database("resume-fresh");
  writer(&fresh, ChainwebVersion::development(), branches(60, 60, 0), 10)
    .catch_up()
    .expect("fresh");
  assert_eq!(dump(&path), dump(&fresh));
}

#[test]
fn balances_are_read_when_stale_and_cached() {
  let path = database("balances");
  let mut source = branches(3, 3, 0);
  source.locals.insert(
    "coin.details".to_owned(),
    "{\"account\":\"$ACCOUNT\",\"balance\":1.5,\"guard\":{\"keys\":[\"abc\"],\"pred\":\"keys-all\"}}".to_owned(),
  );
  let shared = Shared(Rc::new(RefCell::new(source)));
  let mut w = writer(&path, ChainwebVersion::development(), shared.clone(), 10);
  w.catch_up().expect("indexed");
  let conn = Connection::open(&path).expect("the index");
  let stale = count(&conn, "SELECT count(*) FROM accounts WHERE stale = 1");
  assert!(stale > 0);
  assert_eq!(
    w.refresh(1000).expect("refreshed"),
    usize::try_from(stale).expect("a count")
  );
  assert_eq!(count(&conn, "SELECT count(*) FROM accounts WHERE stale = 1"), 0);
  let balance: String = conn
    .query_row(
      "SELECT balance FROM accounts WHERE account = 'k:alice' AND chain = 0",
      [],
      |r| r.get(0),
    )
    .expect("alice");
  assert_eq!(balance, "1.5");
  assert_eq!(
    count(
      &conn,
      "SELECT count(*) FROM account_keys WHERE pubkey = 'abc' AND account = 'k:alice'"
    ),
    1
  );
  // A later transfer naming the account makes it stale again.
  let more = branches(4, 4, 0);
  shared.0.borrow_mut().chains = more.chains;
  w.catch_up().expect("indexed");
  assert_eq!(
    count(
      &conn,
      "SELECT stale FROM accounts WHERE account = 'k:alice' AND chain = 0"
    ),
    1
  );
}
