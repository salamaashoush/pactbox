//! What the APIs ask of the index, as rows. Every list is newest first
//! and paged by key ([`crate::read`]); filters are SQL conditions on the
//! columns an index covers, and `parametersFilter` runs as the SQLite
//! function [`crate::filter`] registers.

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_version::ChainId;
use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, Row};

use crate::index::{IndexError, int, uint};
use crate::read::{Key, Page, Query, Window};

fn hash(bytes: &[u8]) -> Result<BlockHash, IndexError> {
  <[u8; 32]>::try_from(bytes)
    .map(BlockHash)
    .map_err(|_| IndexError::Corrupt("a block hash that is not 32 bytes".to_owned()))
}

fn header(bytes: &[u8]) -> Result<BlockHeader, IndexError> {
  BlockHeader::decode_without_hash(bytes).ok_or_else(|| IndexError::Corrupt("a stored header".to_owned()))
}

fn param<T: ToSql + 'static>(v: T) -> Box<dyn ToSql> {
  Box::new(v)
}

/// A chain's indexed extent and counters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainSummary {
  pub chain: ChainId,
  pub floor: u64,
  pub head: Option<u64>,
  pub blocks: u64,
  pub transactions: u64,
  /// Gas used in the coin's units, Pact decimal text.
  pub gas: String,
}

/// Every indexed chain, in chain order.
///
/// # Errors
///
/// SQLite failing.
pub fn chains(conn: &Connection) -> Result<Vec<ChainSummary>, IndexError> {
  let mut q =
    conn.prepare_cached("SELECT chain, floor, head_height, blocks, transactions, gas FROM chains ORDER BY chain")?;
  let rows = q.query_map([], |r| {
    Ok(ChainSummary {
      chain: ChainId(r.get(0)?),
      floor: uint(r.get(1)?),
      head: r.get::<_, Option<i64>>(2)?.map(uint),
      blocks: uint(r.get(3)?),
      transactions: uint(r.get(4)?),
      gas: r.get(5)?,
    })
  })?;
  Ok(rows.collect::<Result<_, _>>()?)
}

/// A block as the index holds it.
#[derive(Clone, Debug)]
pub struct BlockRow {
  pub id: i64,
  pub hash: BlockHash,
  pub header: BlockHeader,
  pub miner: String,
  pub miner_data: Vec<u8>,
  pub coinbase: Vec<u8>,
  pub transactions: u64,
  /// Gas used in the coin's units, Pact decimal text.
  pub gas: String,
}

const BLOCK: &str = "b.id, b.hash, b.header, b.miner, b.miner_data, b.coinbase, b.transactions, b.gas";

fn block_row(r: &Row<'_>, at: usize) -> Result<BlockRow, IndexError> {
  Ok(BlockRow {
    id: r.get(at)?,
    hash: hash(&r.get::<_, Vec<u8>>(at + 1)?)?,
    header: header(&r.get::<_, Vec<u8>>(at + 2)?)?,
    miner: r.get(at + 3)?,
    miner_data: r.get(at + 4)?,
    coinbase: r.get(at + 5)?,
    transactions: uint(r.get(at + 6)?),
    gas: r.get(at + 7)?,
  })
}

/// The block with this hash.
///
/// # Errors
///
/// SQLite failing.
pub fn block(conn: &Connection, h: &BlockHash) -> Result<Option<BlockRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!("SELECT {BLOCK} FROM blocks b WHERE b.hash = ?"))?;
  let mut rows = q.query([&h.0[..]])?;
  rows.next()?.map(|r| block_row(r, 0)).transpose()
}

/// The block of `chain` at `height`.
///
/// # Errors
///
/// SQLite failing.
pub fn block_at(conn: &Connection, chain: ChainId, height: u64) -> Result<Option<BlockRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!(
    "SELECT {BLOCK} FROM blocks b WHERE b.chain = ? AND b.height = ?"
  ))?;
  let mut rows = q.query(rusqlite::params![chain.0, int(height)])?;
  rows.next()?.map(|r| block_row(r, 0)).transpose()
}

/// The block with this row id.
///
/// # Errors
///
/// SQLite failing.
pub fn block_by_id(conn: &Connection, id: i64) -> Result<Option<BlockRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!("SELECT {BLOCK} FROM blocks b WHERE b.id = ?"))?;
  let mut rows = q.query([id])?;
  rows.next()?.map(|r| block_row(r, 0)).transpose()
}

fn chain_list(q: &mut Query, column: &str, chains: Option<&[ChainId]>) {
  if let Some(chains) = chains {
    let marks = vec!["?"; chains.len()].join(", ");
    q.and(
      &format!("{column} IN ({marks})"),
      chains.iter().map(|c| param(c.0)).collect(),
    );
  }
}

/// Blocks from `start` to `end` (inclusive) on `chains`, keyed by height
/// and chain: the reference lists them lowest first, so the page's rows
/// are returned in ascending order by the caller reversing the window.
///
/// # Errors
///
/// SQLite failing.
pub fn blocks_between(
  conn: &Connection,
  chains: Option<&[ChainId]>,
  start: u64,
  end: Option<u64>,
  window: &Window,
) -> Result<Page<BlockRow>, IndexError> {
  let mut q = Query::new(BLOCK, "blocks b", ("b.height", "b.chain"));
  q.and("b.height >= ?", vec![param(int(start))]);
  q.when("b.height <= ?", end.map(int));
  chain_list(&mut q, "b.chain", chains);
  q.page(conn, window, |r| block_row(r, 2))
}

/// [`blocks_between`]'s row count.
///
/// # Errors
///
/// SQLite failing.
pub fn count_blocks_between(
  conn: &Connection,
  chains: Option<&[ChainId]>,
  start: u64,
  end: Option<u64>,
) -> Result<u64, IndexError> {
  let mut q = Query::new(BLOCK, "blocks b", ("b.height", "b.chain"));
  q.and("b.height >= ?", vec![param(int(start))]);
  q.when("b.height <= ?", end.map(int));
  chain_list(&mut q, "b.chain", chains);
  q.count(conn)
}

/// Blocks at least `depth` below their chain's indexed head.
///
/// # Errors
///
/// SQLite failing.
pub fn blocks_from_depth(
  conn: &Connection,
  chains: Option<&[ChainId]>,
  depth: u64,
  window: &Window,
) -> Result<(Page<BlockRow>, u64), IndexError> {
  let mut q = Query::new(
    BLOCK,
    "blocks b JOIN chains c ON c.chain = b.chain",
    ("b.height", "b.chain"),
  );
  q.and("b.height + ? <= c.head_height", vec![param(int(depth))]);
  chain_list(&mut q, "b.chain", chains);
  Ok((q.page(conn, window, |r| block_row(r, 2))?, q.count(conn)?))
}

/// The `count` highest heights every one of `chains` has a block at
/// (with `completed`), or the `count` highest heights any has, and the
/// blocks of `chains` at them, highest first.
///
/// # Errors
///
/// SQLite failing.
pub fn completed_heights(
  conn: &Connection,
  chains: &[ChainId],
  completed: bool,
  count: u64,
  window: &Window,
) -> Result<Page<BlockRow>, IndexError> {
  let marks = vec!["?"; chains.len()].join(", ");
  let mut params: Vec<Box<dyn ToSql>> = chains.iter().map(|c| param(c.0)).collect();
  let having = if completed { chains.len() } else { 1 };
  params.push(param(int(having as u64)));
  params.push(param(int(count)));
  let heights: Vec<i64> = {
    let mut q = conn.prepare_cached(&format!(
      "SELECT height FROM blocks WHERE chain IN ({marks}) GROUP BY height HAVING count(*) >= ? ORDER BY height DESC LIMIT ?"
    ))?;
    let refs: Vec<&dyn ToSql> = params.iter().map(AsRef::as_ref).collect();
    q.query_map(refs.as_slice(), |r| r.get(0))?.collect::<Result<_, _>>()?
  };
  let mut q = Query::new(BLOCK, "blocks b", ("b.height", "b.chain"));
  chain_list(&mut q, "b.chain", Some(chains));
  if heights.is_empty() {
    q.and("0", Vec::new());
  } else {
    let marks = vec!["?"; heights.len()].join(", ");
    q.and(
      &format!("b.height IN ({marks})"),
      heights.into_iter().map(param).collect(),
    );
  }
  q.page(conn, window, |r| block_row(r, 2))
}

/// The highest indexed height on any chain.
///
/// # Errors
///
/// SQLite failing.
pub fn last_height(conn: &Connection) -> Result<Option<u64>, IndexError> {
  let h: Option<i64> = conn.query_row("SELECT max(head_height) FROM chains", [], |r| r.get(0))?;
  Ok(h.map(uint))
}

/// The lowest indexed height on any chain.
///
/// # Errors
///
/// SQLite failing.
pub fn lowest_height(conn: &Connection) -> Result<Option<u64>, IndexError> {
  let h: Option<i64> = conn.query_row("SELECT min(floor) FROM chains WHERE head_height IS NOT NULL", [], |r| {
    r.get(0)
  })?;
  Ok(h.map(uint))
}

/// The headers of the blocks at the `n` highest heights at or below
/// `top`, for the network's difficulty and hash rate.
///
/// # Errors
///
/// SQLite failing.
pub fn recent_headers(conn: &Connection, top: u64, n: u64) -> Result<Vec<BlockHeader>, IndexError> {
  let mut q =
    conn.prepare_cached("SELECT header FROM blocks WHERE height > ? AND height <= ? ORDER BY height, chain")?;
  let rows = q.query_map(rusqlite::params![int(top.saturating_sub(n)), int(top)], |r| {
    r.get::<_, Vec<u8>>(0)
  })?;
  rows.map(|r| header(&r?)).collect::<Result<_, _>>()
}

/// A transaction as the index holds it, with its block's hash.
#[derive(Clone, Debug)]
pub struct TxRow {
  pub id: i64,
  pub block: i64,
  pub block_hash: BlockHash,
  pub chain: ChainId,
  pub height: u64,
  pub block_time: i64,
  pub position: u64,
  pub request_key: Vec<u8>,
  pub sender: String,
  pub success: bool,
  pub gas: u64,
  pub pact_id: Option<String>,
  pub step: Option<u32>,
  pub command: Vec<u8>,
  pub output: Vec<u8>,
}

const TX: &str = "t.id, t.block, b.hash, t.chain, t.height, t.block_time, t.position, t.request_key, t.sender, \
                  t.success, t.gas, t.pact_id, t.step, t.command, t.output";

fn tx_row(r: &Row<'_>, at: usize) -> Result<TxRow, IndexError> {
  Ok(TxRow {
    id: r.get(at)?,
    block: r.get(at + 1)?,
    block_hash: hash(&r.get::<_, Vec<u8>>(at + 2)?)?,
    chain: ChainId(r.get(at + 3)?),
    height: uint(r.get(at + 4)?),
    block_time: r.get(at + 5)?,
    position: uint(r.get(at + 6)?),
    request_key: r.get(at + 7)?,
    sender: r.get(at + 8)?,
    success: r.get(at + 9)?,
    gas: uint(r.get(at + 10)?),
    pact_id: r.get(at + 11)?,
    step: r.get(at + 12)?,
    command: r.get(at + 13)?,
    output: r.get(at + 14)?,
  })
}

/// What a list of transactions is filtered by; every one given must hold.
#[derive(Clone, Debug, Default)]
pub struct TxFilter {
  pub sender: Option<String>,
  /// Transactions emitting an event of this module.
  pub module: Option<String>,
  pub block: Option<BlockHash>,
  pub chain: Option<ChainId>,
  pub request_key: Option<Vec<u8>>,
  pub min_height: Option<u64>,
  pub max_height: Option<u64>,
  /// At least this many blocks below the chain's indexed head.
  pub min_depth: Option<u64>,
  /// Signed by this key.
  pub signer: Option<String>,
  /// Whose code holds this text.
  pub code: Option<String>,
  /// Naming this account in a poly-fungible transfer.
  pub nft_account: Option<String>,
  /// Starting or continuing this defpact.
  pub pact_id: Option<String>,
}

fn tx_query(f: &TxFilter) -> Query {
  let mut from = String::from("transactions t JOIN blocks b ON b.id = t.block");
  if f.min_depth.is_some() {
    from.push_str(" JOIN chains c ON c.chain = t.chain");
  }
  let mut q = Query::new(TX, &from, ("t.block_time", "t.id"));
  q.when("t.sender = ?", f.sender.clone());
  q.when(
    "EXISTS (SELECT 1 FROM events e WHERE e.tx = t.id AND e.module = ?)",
    f.module.clone(),
  );
  q.when("b.hash = ?", f.block.map(|h| h.0.to_vec()));
  q.when("t.chain = ?", f.chain.map(|c| c.0));
  q.when("t.request_key = ?", f.request_key.clone());
  q.when("t.height >= ?", f.min_height.map(int));
  q.when("t.height <= ?", f.max_height.map(int));
  q.when("t.height + ? <= c.head_height", f.min_depth.map(int));
  q.when("t.id IN (SELECT tx FROM signers WHERE pubkey = ?)", f.signer.clone());
  q.when(
    "t.id IN (SELECT rowid FROM transaction_code WHERE transaction_code MATCH ?)",
    f.code.as_deref().map(phrase),
  );
  q.when("t.pact_id = ?", f.pact_id.clone());
  if let Some(account) = &f.nft_account {
    q.and(
      "t.id IN (SELECT tx FROM transfers WHERE token IS NOT NULL AND sender = ? \
       UNION SELECT tx FROM transfers WHERE token IS NOT NULL AND receiver = ?)",
      vec![param(account.clone()), param(account.clone())],
    );
  }
  q
}

/// FTS5's phrase for `text`, which matches it anywhere in the code.
fn phrase(text: &str) -> String {
  format!("\"{}\"", text.replace('"', "\"\""))
}

/// A page of transactions.
///
/// # Errors
///
/// SQLite failing.
pub fn transactions(conn: &Connection, f: &TxFilter, window: &Window) -> Result<Page<TxRow>, IndexError> {
  tx_query(f).page(conn, window, |r| tx_row(r, 2))
}

/// How many transactions the filter passes.
///
/// # Errors
///
/// SQLite failing.
pub fn count_transactions(conn: &Connection, f: &TxFilter) -> Result<u64, IndexError> {
  tx_query(f).count(conn)
}

/// The transaction with this row id.
///
/// # Errors
///
/// SQLite failing.
pub fn transaction_by_id(conn: &Connection, id: i64) -> Result<Option<TxRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!(
    "SELECT {TX} FROM transactions t JOIN blocks b ON b.id = t.block WHERE t.id = ?"
  ))?;
  let mut rows = q.query([id])?;
  rows.next()?.map(|r| tx_row(r, 0)).transpose()
}

/// An event, with its block's hash and its transaction's request key (the
/// coinbase's for a coinbase event).
#[derive(Clone, Debug)]
pub struct EventRow {
  pub id: i64,
  pub block: i64,
  pub block_hash: BlockHash,
  pub tx: Option<i64>,
  pub request_key: Option<Vec<u8>>,
  pub chain: ChainId,
  pub height: u64,
  pub block_time: i64,
  pub position: u64,
  pub module: String,
  pub name: String,
  pub qualified: String,
  pub module_hash: Vec<u8>,
  pub params: String,
  /// The block's parent, whose hash names a coinbase.
  pub parent: BlockHash,
}

const EVENT: &str = "e.id, e.block, b.hash, e.tx, t.request_key, e.chain, e.height, e.block_time, e.position, \
                     e.module, e.name, e.qualified, e.module_hash, e.params, b.header";

fn event_row(r: &Row<'_>, at: usize) -> Result<EventRow, IndexError> {
  Ok(EventRow {
    id: r.get(at)?,
    block: r.get(at + 1)?,
    block_hash: hash(&r.get::<_, Vec<u8>>(at + 2)?)?,
    tx: r.get(at + 3)?,
    request_key: r.get(at + 4)?,
    chain: ChainId(r.get(at + 5)?),
    height: uint(r.get(at + 6)?),
    block_time: r.get(at + 7)?,
    position: uint(r.get(at + 8)?),
    module: r.get(at + 9)?,
    name: r.get(at + 10)?,
    qualified: r.get(at + 11)?,
    module_hash: r.get(at + 12)?,
    params: r.get(at + 13)?,
    parent: header(&r.get::<_, Vec<u8>>(at + 14)?)?.parent(),
  })
}

/// What a list of events is filtered by.
#[derive(Clone, Debug, Default)]
pub struct EventFilter {
  pub qualified: Option<String>,
  pub module: Option<String>,
  pub block: Option<BlockHash>,
  pub request_key: Option<Vec<u8>>,
  pub chain: Option<ChainId>,
  pub min_height: Option<u64>,
  pub max_height: Option<u64>,
  pub min_depth: Option<u64>,
  pub position: Option<u64>,
  /// A `parametersFilter`, already checked to parse.
  pub params: Option<String>,
  pub tx: Option<i64>,
  /// Coinbase events only.
  pub coinbase: bool,
  /// Events with a row id above this, for subscriptions.
  pub after_id: Option<i64>,
  /// A Postgres `LIKE` pattern the qualified name matches.
  pub name_like: Option<String>,
  /// A Postgres `LIKE` pattern the parameters' JSON matches.
  pub params_like: Option<String>,
  /// A Postgres `LIKE` pattern the qualified name or the parameters match.
  pub search_like: Option<String>,
}

fn event_query(f: &EventFilter) -> Query {
  let mut from = String::from("events e JOIN blocks b ON b.id = e.block LEFT JOIN transactions t ON t.id = e.tx");
  if f.min_depth.is_some() {
    from.push_str(" JOIN chains c ON c.chain = e.chain");
  }
  let mut q = Query::new(EVENT, &from, ("e.block_time", "e.id"));
  q.when("e.qualified = ?", f.qualified.clone());
  q.when("e.module = ?", f.module.clone());
  q.when("b.hash = ?", f.block.map(|h| h.0.to_vec()));
  q.when("t.request_key = ?", f.request_key.clone());
  q.when("e.chain = ?", f.chain.map(|c| c.0));
  q.when("e.height >= ?", f.min_height.map(int));
  q.when("e.height <= ?", f.max_height.map(int));
  q.when("e.height + ? <= c.head_height", f.min_depth.map(int));
  q.when("e.position = ?", f.position.map(int));
  q.when("params_match(e.params, ?)", f.params.clone());
  q.when("e.tx = ?", f.tx);
  if f.coinbase {
    q.and("e.tx IS NULL", Vec::new());
  }
  q.when("e.id > ?", f.after_id);
  q.when("pg_like(e.qualified, ?)", f.name_like.clone());
  q.when("pg_like(e.params, ?)", f.params_like.clone());
  if let Some(p) = &f.search_like {
    q.and(
      "(pg_like(e.qualified, ?) OR pg_like(e.params, ?))",
      vec![param(p.clone()), param(p.clone())],
    );
  }
  q
}

/// A page of events.
///
/// # Errors
///
/// SQLite failing.
pub fn events(conn: &Connection, f: &EventFilter, window: &Window) -> Result<Page<EventRow>, IndexError> {
  event_query(f).page(conn, window, |r| event_row(r, 2))
}

/// How many events the filter passes.
///
/// # Errors
///
/// SQLite failing.
pub fn count_events(conn: &Connection, f: &EventFilter) -> Result<u64, IndexError> {
  event_query(f).count(conn)
}

/// The events of a block in the order they were emitted: the coinbase's,
/// then each transaction's.
///
/// # Errors
///
/// SQLite failing.
pub fn block_events(conn: &Connection, block: i64, window: &Window) -> Result<(Page<EventRow>, u64), IndexError> {
  let mut q = Query::new(
    EVENT,
    "events e JOIN blocks b ON b.id = e.block LEFT JOIN transactions t ON t.id = e.tx",
    ("e.block", "e.id"),
  );
  q.and("e.block = ?", vec![param(block)]);
  Ok((q.page(conn, window, |r| event_row(r, 2))?, q.count(conn)?))
}

/// The event with this row id.
///
/// # Errors
///
/// SQLite failing.
pub fn event_by_id(conn: &Connection, id: i64) -> Result<Option<EventRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!(
    "SELECT {EVENT} FROM events e JOIN blocks b ON b.id = e.block LEFT JOIN transactions t ON t.id = e.tx WHERE e.id = ?"
  ))?;
  let mut rows = q.query([id])?;
  rows.next()?.map(|r| event_row(r, 0)).transpose()
}

/// A transfer, with its event's place and the other side of a cross-chain
/// transfer.
#[derive(Clone, Debug)]
pub struct TransferRow {
  pub id: i64,
  pub block: i64,
  pub block_hash: BlockHash,
  pub tx: Option<i64>,
  pub request_key: Option<Vec<u8>>,
  pub chain: ChainId,
  pub height: u64,
  pub block_time: i64,
  pub position: u64,
  pub module: String,
  pub module_hash: Vec<u8>,
  pub token: Option<String>,
  pub sender: String,
  pub receiver: String,
  pub amount: String,
  /// The transaction's command, for its creation time.
  pub command: Option<Vec<u8>>,
  pub counterpart: Option<i64>,
  pub parent: BlockHash,
}

const TRANSFER: &str = "x.id, x.block, b.hash, x.tx, t.request_key, x.chain, x.height, x.block_time, e.position, \
                        x.module, e.module_hash, x.token, x.sender, x.receiver, x.amount, t.command, \
                        coalesce((SELECT target FROM crosschain WHERE source = x.id), \
                                 (SELECT source FROM crosschain WHERE target = x.id)), b.header";

const TRANSFER_FROM: &str = "transfers x JOIN events e ON e.id = x.event JOIN blocks b ON b.id = x.block \
                             LEFT JOIN transactions t ON t.id = x.tx";

fn transfer_row(r: &Row<'_>, at: usize) -> Result<TransferRow, IndexError> {
  Ok(TransferRow {
    id: r.get(at)?,
    block: r.get(at + 1)?,
    block_hash: hash(&r.get::<_, Vec<u8>>(at + 2)?)?,
    tx: r.get(at + 3)?,
    request_key: r.get(at + 4)?,
    chain: ChainId(r.get(at + 5)?),
    height: uint(r.get(at + 6)?),
    block_time: r.get(at + 7)?,
    position: uint(r.get(at + 8)?),
    module: r.get(at + 9)?,
    module_hash: r.get(at + 10)?,
    token: r.get(at + 11)?,
    sender: r.get(at + 12)?,
    receiver: r.get(at + 13)?,
    amount: r.get(at + 14)?,
    command: r.get(at + 15)?,
    counterpart: r.get(at + 16)?,
    parent: header(&r.get::<_, Vec<u8>>(at + 17)?)?.parent(),
  })
}

/// What a list of transfers is filtered by.
#[derive(Clone, Debug, Default)]
pub struct TransferFilter {
  /// Sender or receiver.
  pub account: Option<String>,
  pub module: Option<String>,
  /// Poly-fungible transfers only, or fungible ones only.
  pub nft: Option<bool>,
  pub chain: Option<ChainId>,
  pub block: Option<BlockHash>,
  pub request_key: Option<Vec<u8>>,
  pub tx: Option<i64>,
  /// Coinbase transfers only.
  pub coinbase: bool,
  /// The transfer's event's place among its transaction's.
  pub position: Option<u64>,
  pub min_height: Option<u64>,
  pub max_height: Option<u64>,
}

fn transfer_query(f: &TransferFilter) -> Query {
  let mut q = Query::new(TRANSFER, TRANSFER_FROM, ("x.block_time", "x.id"));
  if let Some(account) = &f.account {
    let side = |column: &str| match &f.module {
      Some(module) => (
        format!("{column} = ? AND module = ?"),
        vec![param(account.clone()), param(module.clone())],
      ),
      None => (format!("{column} = ?"), vec![param(account.clone())]),
    };
    q.any_of("x.id", "transfers", vec![side("sender"), side("receiver")]);
  }
  q.when("x.module = ?", f.module.clone());
  match f.nft {
    Some(true) => {
      q.and("x.token IS NOT NULL", Vec::new());
    },
    Some(false) => {
      q.and("x.token IS NULL", Vec::new());
    },
    None => {},
  }
  q.when("x.chain = ?", f.chain.map(|c| c.0));
  q.when("b.hash = ?", f.block.map(|h| h.0.to_vec()));
  q.when("t.request_key = ?", f.request_key.clone());
  q.when("x.tx = ?", f.tx);
  if f.coinbase {
    q.and("x.tx IS NULL", Vec::new());
  }
  q.when("e.position = ?", f.position.map(int));
  q.when("x.height >= ?", f.min_height.map(int));
  q.when("x.height <= ?", f.max_height.map(int));
  q
}

/// A page of transfers.
///
/// # Errors
///
/// SQLite failing.
pub fn transfers(conn: &Connection, f: &TransferFilter, window: &Window) -> Result<Page<TransferRow>, IndexError> {
  transfer_query(f).page(conn, window, |r| transfer_row(r, 2))
}

/// How many transfers the filter passes.
///
/// # Errors
///
/// SQLite failing.
pub fn count_transfers(conn: &Connection, f: &TransferFilter) -> Result<u64, IndexError> {
  transfer_query(f).count(conn)
}

/// The transfer with this row id.
///
/// # Errors
///
/// SQLite failing.
pub fn transfer_by_id(conn: &Connection, id: i64) -> Result<Option<TransferRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!("SELECT {TRANSFER} FROM {TRANSFER_FROM} WHERE x.id = ?"))?;
  let mut rows = q.query([id])?;
  rows.next()?.map(|r| transfer_row(r, 0)).transpose()
}

/// An account the index has seen in a transfer, with its cached balance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
  pub module: String,
  pub account: String,
  pub chain: ChainId,
  pub token: String,
  pub balance: Option<String>,
  /// The guard as Pact JSON.
  pub guard: Option<String>,
  pub stale: bool,
}

fn account_row(r: &Row<'_>) -> rusqlite::Result<AccountRow> {
  Ok(AccountRow {
    module: r.get(0)?,
    account: r.get(1)?,
    chain: ChainId(r.get(2)?),
    token: r.get(3)?,
    balance: r.get(4)?,
    guard: r.get(5)?,
    stale: r.get(6)?,
  })
}

const ACCOUNT: &str = "module, account, chain, token, balance, guard, stale";

/// The chains `account` holds `module` on, fungible only, in chain order.
///
/// # Errors
///
/// SQLite failing.
pub fn fungible_account(conn: &Connection, module: &str, account: &str) -> Result<Vec<AccountRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!(
    "SELECT {ACCOUNT} FROM accounts WHERE module = ? AND account = ? AND token = '' ORDER BY chain"
  ))?;
  Ok(q.query_map([module, account], account_row)?.collect::<Result<_, _>>()?)
}

/// The poly-fungible tokens `account` holds, by chain, module and token.
///
/// # Errors
///
/// SQLite failing.
pub fn token_balances(conn: &Connection, account: &str) -> Result<Vec<AccountRow>, IndexError> {
  let mut q = conn.prepare_cached(&format!(
    "SELECT {ACCOUNT} FROM accounts WHERE account = ? AND token != '' ORDER BY chain, module, token"
  ))?;
  Ok(q.query_map([account], account_row)?.collect::<Result<_, _>>()?)
}

/// The accounts of `module` whose keyset guard has `pubkey`, by chain,
/// on `chain` only when given.
///
/// # Errors
///
/// SQLite failing.
pub fn accounts_by_key(
  conn: &Connection,
  module: &str,
  pubkey: &str,
  chain: Option<ChainId>,
) -> Result<Vec<AccountRow>, IndexError> {
  let mut q = conn.prepare_cached(
    "SELECT a.module, a.account, a.chain, a.token, a.balance, a.guard, a.stale FROM account_keys k
     JOIN accounts a ON a.module = k.module AND a.account = k.account AND a.chain = k.chain AND a.token = ''
     WHERE k.pubkey = ?1 AND k.module = ?2 AND (?3 IS NULL OR k.chain = ?3) ORDER BY a.account, a.chain",
  )?;
  Ok(
    q.query_map(rusqlite::params![pubkey, module, chain.map(|c| c.0)], account_row)?
      .collect::<Result<_, _>>()?,
  )
}

/// A module or interface a transaction deployed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleRow {
  pub chain: ChainId,
  pub name: String,
  pub height: u64,
  pub tx: i64,
}

/// The modules deployed on `chain` (every chain without), latest
/// deployment first, keyed by height and row.
///
/// # Errors
///
/// SQLite failing.
pub fn modules(conn: &Connection, chain: Option<ChainId>, window: &Window) -> Result<Page<ModuleRow>, IndexError> {
  let mut q = Query::new("m.chain, m.name, m.height, m.tx", "modules m", ("m.height", "m.tx"));
  q.when("m.chain = ?", chain.map(|c| c.0));
  q.page(conn, window, |r| {
    Ok(ModuleRow {
      chain: ChainId(r.get(2)?),
      name: r.get(3)?,
      height: uint(r.get(4)?),
      tx: r.get(5)?,
    })
  })
}

/// Where the module `name` was deployed on `chain`, latest first.
///
/// # Errors
///
/// SQLite failing.
pub fn module(conn: &Connection, chain: ChainId, name: &str) -> Result<Vec<ModuleRow>, IndexError> {
  let mut q = conn.prepare_cached(
    "SELECT chain, name, height, tx FROM modules WHERE chain = ? AND name = ? ORDER BY height DESC, tx DESC",
  )?;
  let rows = q.query_map(rusqlite::params![chain.0, name], |r| {
    Ok(ModuleRow {
      chain: ChainId(r.get(0)?),
      name: r.get(1)?,
      height: uint(r.get(2)?),
      tx: r.get(3)?,
    })
  })?;
  Ok(rows.collect::<Result<_, _>>()?)
}

/// The key a row would have in its list, for subscriptions that start
/// after it.
///
/// # Errors
///
/// SQLite failing.
pub fn max_event_id(conn: &Connection) -> Result<i64, IndexError> {
  Ok(conn.query_row("SELECT coalesce(max(id), 0) FROM events", [], |r| r.get(0))?)
}

/// The key of a time-ordered row: its block time and row id.
#[must_use]
pub fn time_key(block_time: i64, id: i64) -> Key {
  Key(block_time, id)
}

/// The row id of the transaction with this request key on `chain`.
///
/// # Errors
///
/// SQLite failing.
pub fn transaction_id(conn: &Connection, chain: ChainId, request_key: &[u8]) -> Result<Option<i64>, IndexError> {
  Ok(
    conn
      .query_row(
        "SELECT id FROM transactions WHERE request_key = ? AND chain = ?",
        rusqlite::params![request_key, chain.0],
        |r| r.get(0),
      )
      .optional()?,
  )
}

/// The amounts the transactions of each chain's genesis block mint, for
/// the chains whose genesis is indexed: `genesis` names each chain's
/// genesis height.
///
/// # Errors
///
/// SQLite failing.
pub fn genesis_mints(conn: &Connection, genesis: &[(ChainId, u64)]) -> Result<Vec<String>, IndexError> {
  let mut q = conn.prepare_cached(
    "SELECT amount FROM transfers WHERE chain = ? AND height = ? AND sender = '' AND tx IS NOT NULL AND token IS NULL \
     AND module = 'coin' ORDER BY id",
  )?;
  let mut out = Vec::new();
  for (chain, height) in genesis {
    let rows = q.query_map(rusqlite::params![chain.0, int(*height)], |r| r.get::<_, String>(0))?;
    for r in rows {
      out.push(r?);
    }
  }
  Ok(out)
}

/// Cached fungible balances of `account` or of `module` (or both), on
/// `chains` when given, keyed by chain and row.
///
/// # Errors
///
/// SQLite failing.
pub fn balances(
  conn: &Connection,
  account: Option<&str>,
  module: Option<&str>,
  chains: Option<&[ChainId]>,
  window: &Window,
) -> Result<Page<AccountRow>, IndexError> {
  let mut q = Query::new(
    "a.module, a.account, a.chain, a.token, a.balance, a.guard, a.stale",
    "accounts a",
    ("a.chain", "a.rowid"),
  );
  q.and("a.token = ''", Vec::new());
  q.when("a.account = ?", account.map(str::to_owned));
  q.when("a.module = ?", module.map(str::to_owned));
  chain_list(&mut q, "a.chain", chains);
  q.page(conn, window, |r| {
    Ok(AccountRow {
      module: r.get(2)?,
      account: r.get(3)?,
      chain: ChainId(r.get(4)?),
      token: r.get(5)?,
      balance: r.get(6)?,
      guard: r.get(7)?,
      stale: r.get(8)?,
    })
  })
}

/// The fungibles the index has seen on each chain, keyed by chain and
/// the first account row naming them.
///
/// # Errors
///
/// SQLite failing.
pub fn tokens(conn: &Connection, window: &Window) -> Result<Page<(String, ChainId)>, IndexError> {
  let q = Query::new(
    "g.module, g.chain",
    "(SELECT module, chain, min(rowid) AS first FROM accounts WHERE token = '' GROUP BY module, chain) g",
    ("g.chain", "g.first"),
  );
  q.page(conn, window, |r| Ok((r.get(2)?, ChainId(r.get(3)?))))
}
