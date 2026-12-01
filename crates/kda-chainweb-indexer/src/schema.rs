//! The index's tables, and the migrations that bring a file to the
//! current schema. Each migration runs once, in order, in the transaction
//! that records it; `meta.schema` is the number applied.
//!
//! Hashes are 32-byte blobs, heights and times integers (times in
//! microseconds), decimals Pact decimal text. `block_time` (the block's
//! creation time) is repeated on the rows lists are ordered by, so that
//! "newest first" across chains is an index scan on `(.., block_time, id)`.
//! A request key is unique on a chain only: genesis payloads shared by
//! several chains carry the same commands.

use rusqlite::{Connection, OptionalExtension, Transaction};

const MIGRATIONS: &[&str] = &["CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

   CREATE TABLE chains (
     chain INTEGER PRIMARY KEY, floor INTEGER NOT NULL,
     head_height INTEGER, head_hash BLOB,
     blocks INTEGER NOT NULL, transactions INTEGER NOT NULL, gas TEXT NOT NULL);

   CREATE TABLE blocks (
     id INTEGER PRIMARY KEY, chain INTEGER NOT NULL, height INTEGER NOT NULL,
     hash BLOB NOT NULL UNIQUE, creation_time INTEGER NOT NULL,
     header BLOB NOT NULL, miner TEXT NOT NULL, miner_data BLOB NOT NULL,
     coinbase BLOB NOT NULL, transactions INTEGER NOT NULL, gas TEXT NOT NULL,
     UNIQUE (chain, height));
   CREATE INDEX blocks_by_time ON blocks (creation_time, id);
   CREATE INDEX blocks_by_height ON blocks (height, chain);

   CREATE TABLE transactions (
     id INTEGER PRIMARY KEY,
     block INTEGER NOT NULL REFERENCES blocks ON DELETE CASCADE,
     chain INTEGER NOT NULL, height INTEGER NOT NULL, block_time INTEGER NOT NULL,
     position INTEGER NOT NULL, request_key BLOB NOT NULL,
     sender TEXT NOT NULL, success INTEGER NOT NULL, gas INTEGER NOT NULL,
     pact_id TEXT, step INTEGER,
     command BLOB NOT NULL, output BLOB NOT NULL,
     UNIQUE (block, position), UNIQUE (request_key, chain));
   CREATE INDEX transactions_by_time ON transactions (block_time, id);
   CREATE INDEX transactions_by_sender ON transactions (sender, block_time, id);
   CREATE INDEX transactions_by_pact ON transactions (pact_id) WHERE pact_id IS NOT NULL;
   CREATE VIRTUAL TABLE transaction_code USING fts5 (
     code, content='', contentless_delete=1, tokenize='trigram');

   CREATE TABLE signers (
     tx INTEGER NOT NULL REFERENCES transactions ON DELETE CASCADE,
     position INTEGER NOT NULL, pubkey TEXT NOT NULL,
     PRIMARY KEY (tx, position));
   CREATE INDEX signers_by_key ON signers (pubkey, tx);

   CREATE TABLE events (
     id INTEGER PRIMARY KEY,
     block INTEGER NOT NULL REFERENCES blocks ON DELETE CASCADE,
     tx INTEGER REFERENCES transactions ON DELETE CASCADE,
     chain INTEGER NOT NULL, height INTEGER NOT NULL, block_time INTEGER NOT NULL,
     position INTEGER NOT NULL, module TEXT NOT NULL, name TEXT NOT NULL,
     qualified TEXT NOT NULL, module_hash BLOB NOT NULL, params TEXT NOT NULL);
   CREATE INDEX events_by_name ON events (qualified, block_time, id);
   CREATE INDEX events_by_module ON events (module, block_time, id);
   CREATE INDEX events_by_block ON events (block);
   CREATE INDEX events_by_tx ON events (tx) WHERE tx IS NOT NULL;

   CREATE TABLE transfers (
     id INTEGER PRIMARY KEY,
     event INTEGER NOT NULL UNIQUE REFERENCES events ON DELETE CASCADE,
     block INTEGER NOT NULL, tx INTEGER,
     chain INTEGER NOT NULL, height INTEGER NOT NULL, block_time INTEGER NOT NULL,
     module TEXT NOT NULL, token TEXT,
     sender TEXT NOT NULL, receiver TEXT NOT NULL, amount TEXT NOT NULL);
   CREATE INDEX transfers_by_time ON transfers (block_time, id);
   CREATE INDEX transfers_by_sender ON transfers (sender, module, block_time, id);
   CREATE INDEX transfers_by_receiver ON transfers (receiver, module, block_time, id);
   CREATE INDEX transfers_by_block ON transfers (block);
   CREATE INDEX transfers_by_tx ON transfers (tx) WHERE tx IS NOT NULL;

   CREATE TABLE crosschain (
     pact_id TEXT PRIMARY KEY,
     source INTEGER REFERENCES transfers ON DELETE SET NULL,
     target INTEGER REFERENCES transfers ON DELETE SET NULL,
     target_chain INTEGER NOT NULL);
   CREATE INDEX crosschain_by_source ON crosschain (source) WHERE source IS NOT NULL;
   CREATE INDEX crosschain_by_target ON crosschain (target) WHERE target IS NOT NULL;

   CREATE TABLE accounts (
     module TEXT NOT NULL, account TEXT NOT NULL, chain INTEGER NOT NULL,
     token TEXT NOT NULL DEFAULT '',
     balance TEXT, guard TEXT, read_at INTEGER, stale INTEGER NOT NULL,
     PRIMARY KEY (module, account, chain, token));
   CREATE INDEX accounts_by_account ON accounts (account);
   CREATE INDEX accounts_stale ON accounts (chain, module, account, token) WHERE stale = 1;
   CREATE TABLE account_keys (
     pubkey TEXT NOT NULL, module TEXT NOT NULL, account TEXT NOT NULL,
     chain INTEGER NOT NULL, PRIMARY KEY (pubkey, module, account, chain));
   CREATE INDEX account_keys_by_account ON account_keys (module, account, chain);

   CREATE TABLE modules (
     chain INTEGER NOT NULL, name TEXT NOT NULL,
     tx INTEGER NOT NULL REFERENCES transactions ON DELETE CASCADE,
     height INTEGER NOT NULL, hash BLOB, PRIMARY KEY (chain, name, tx));
   CREATE INDEX modules_by_tx ON modules (tx);"];

/// The schema this build writes.
pub const SCHEMA: usize = MIGRATIONS.len();

/// Settings every connection to the index takes.
pub(crate) fn configure(conn: &Connection) -> rusqlite::Result<()> {
  conn.execute_batch(
    "PRAGMA foreign_keys = ON;
     PRAGMA busy_timeout = 5000;",
  )
}

/// Brings `conn` to [`SCHEMA`], applying each migration it lacks.
///
/// # Errors
///
/// SQLite failing, or a file written by a later schema.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), String> {
  conn
    .execute_batch(
      "PRAGMA journal_mode = WAL;
       PRAGMA synchronous = NORMAL;
       PRAGMA temp_store = MEMORY;
       PRAGMA cache_size = -64000;
       PRAGMA mmap_size = 268435456;",
    )
    .map_err(|e| e.to_string())?;
  let applied = applied(conn).map_err(|e| e.to_string())?;
  if applied > SCHEMA {
    return Err(format!("the index has schema {applied}, this build knows {SCHEMA}"));
  }
  for (n, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute_batch(sql).map_err(|e| format!("migration {}: {e}", n + 1))?;
    record(&tx, n + 1).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
  }
  Ok(())
}

fn applied(conn: &Connection) -> rusqlite::Result<usize> {
  let has_meta: bool = conn.query_row(
    "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'meta')",
    [],
    |r| r.get(0),
  )?;
  if !has_meta {
    return Ok(0);
  }
  let value: Option<String> = conn
    .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| r.get(0))
    .optional()?;
  Ok(value.and_then(|v| v.parse().ok()).unwrap_or(0))
}

fn record(tx: &Transaction<'_>, n: usize) -> rusqlite::Result<()> {
  tx.execute(
    "INSERT INTO meta (key, value) VALUES ('schema', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    [n.to_string()],
  )
  .map(drop)
}
