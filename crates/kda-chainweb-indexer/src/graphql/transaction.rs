//! Transactions, decoded on read from the command and output bytes the
//! payload held, with `kda-pact-api`'s decoders; the JSON fields
//! (`goodResult`, `badResult`, `continuation`, payload `data`, capability
//! `args`) are the chain's own JSON text.

use std::sync::Arc;

use async_graphql::{Context, ID, Object, Union};
use kda_chainweb_version::ChainId;
use kda_pact_api::{Command, CommandResult, PactResult, PactRpc, Payload, UserSig};
use kda_pact_crypto::encode_base64url;
use kda_pact_value::json::{Json, string};

use super::block::Block;
use super::connection::{Total, connection, window};
use super::event::Event;
use super::scalars::{self, BigInt, DateTime};
use super::transfer::Transfer;
use super::{Api, Selected, ids, internal, paged};
use crate::query::{self, EventFilter, TransferFilter, TxRow};

struct Inner {
  row: Option<TxRow>,
  command: Option<Command>,
  payload: Option<Payload>,
  cmd: Option<Json>,
  output: Option<Json>,
  result: Option<CommandResult>,
}

#[derive(Clone)]
pub(crate) struct Transaction(Arc<Inner>);

impl Transaction {
  /// An indexed transaction.
  pub(crate) fn of(row: TxRow) -> Self {
    let command = Command::from_json(&row.command).ok();
    let mut t = Self::decode(command);
    if let Some(inner) = Arc::get_mut(&mut t.0) {
      inner.output = std::str::from_utf8(&row.output).ok().and_then(Json::parse);
      inner.result = CommandResult::from_json(&row.output).ok();
      inner.row = Some(row);
    }
    t
  }

  /// A command still in a mempool.
  pub(crate) fn pending(command: Command) -> Self {
    Self::decode(Some(command))
  }

  fn decode(command: Option<Command>) -> Self {
    let payload = command.as_ref().and_then(|c| Payload::from_json(c.cmd.as_bytes()).ok());
    let cmd = command.as_ref().and_then(|c| Json::parse(&c.cmd));
    Self(Arc::new(Inner {
      row: None,
      command,
      payload,
      cmd,
      output: None,
      result: None,
    }))
  }

  pub(crate) fn row(&self) -> Option<&TxRow> {
    self.0.row.as_ref()
  }

  fn request_key(&self) -> String {
    match (&self.0.row, &self.0.command) {
      (Some(r), _) => encode_base64url(&r.request_key),
      (None, Some(c)) => c.hash.to_text(),
      (None, None) => String::new(),
    }
  }

  fn rpc(&self) -> Option<&Json> {
    let payload = self.0.cmd.as_ref()?.get("payload")?;
    payload.get("exec").or_else(|| payload.get("cont"))
  }
}

#[Object(name = "Transaction")]
impl Transaction {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    let block = self
      .0
      .row
      .as_ref()
      .map(|r| r.block_hash.to_string())
      .unwrap_or_default();
    ids::id("Transaction", &ids::list(&[&block, &self.request_key()]))
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn cmd(&self) -> TransactionCommand {
    TransactionCommand(self.clone())
  }

  #[graphql(complexity = "child_complexity")]
  async fn hash(&self) -> String {
    self.request_key()
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn result(&self) -> Selected<TransactionInfo> {
    Selected(if self.0.row.is_some() {
      TransactionInfo::TransactionResult(TransactionResult(self.clone()))
    } else {
      TransactionInfo::TransactionMempoolInfo(TransactionMempoolInfo {
        status: Some("pending".to_owned()),
      })
    })
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn sigs(&self) -> Vec<TransactionSignature> {
    self
      .0
      .command
      .iter()
      .flat_map(|c| &c.sigs)
      .map(|s| TransactionSignature {
        sig: match s {
          UserSig::Ed25519(text) | UserSig::SlhDsa(text) => text.clone(),
          UserSig::WebAuthn(w) => w.to_json(),
        },
      })
      .collect()
  }

  /// Orphans are not indexed.
  #[graphql(complexity = "1 + child_complexity")]
  async fn orphaned_transactions(&self) -> Option<Vec<Option<Transaction>>> {
    Some(Vec::new())
  }
}

pub(crate) struct TransactionSignature {
  sig: String,
}

#[Object(name = "TransactionSignature")]
impl TransactionSignature {
  #[graphql(complexity = "child_complexity")]
  async fn sig(&self) -> &String {
    &self.sig
  }
}

pub(crate) struct TransactionCommand(Transaction);

#[Object(name = "TransactionCommand")]
impl TransactionCommand {
  #[graphql(complexity = "1 + child_complexity")]
  async fn meta(&self) -> TransactionMeta {
    TransactionMeta(self.0.clone())
  }

  #[graphql(complexity = "child_complexity")]
  async fn network_id(&self) -> String {
    self
      .0
      .0
      .payload
      .as_ref()
      .and_then(|p| p.network_id.clone())
      .unwrap_or_default()
  }

  #[graphql(complexity = "child_complexity")]
  async fn nonce(&self) -> String {
    self.0.0.payload.as_ref().map(|p| p.nonce.clone()).unwrap_or_default()
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn payload(&self) -> Selected<TransactionPayload> {
    Selected(self.union())
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn signers(&self) -> Vec<Signer> {
    self.list()
  }
}

impl TransactionCommand {
  fn union(&self) -> TransactionPayload {
    let t = &self.0;
    let data = t
      .rpc()
      .and_then(|r| r.get("data"))
      .filter(|d| !matches!(d, Json::Null))
      .map_or_else(|| "{}".to_owned(), Json::to_text);
    match t.0.payload.as_ref().map(|p| &p.rpc) {
      Some(PactRpc::Continuation(c)) => TransactionPayload::ContinuationPayload(ContinuationPayload {
        data,
        pact_id: Some(c.pact_id.0.to_string()),
        proof: c.proof.clone(),
        rollback: Some(c.rollback),
        step: i32::try_from(c.step).ok(),
      }),
      Some(PactRpc::Exec(e)) => {
        let mut code = String::new();
        string(&mut code, &e.code);
        TransactionPayload::ExecutionPayload(ExecutionPayload { code: Some(code), data })
      },
      None => TransactionPayload::ExecutionPayload(ExecutionPayload { code: None, data }),
    }
  }

  fn list(&self) -> Vec<Signer> {
    let t = &self.0;
    let raw = t.0.cmd.as_ref().and_then(|c| c.get("signers")).and_then(Json::as_array);
    t.0
      .payload
      .iter()
      .flat_map(|p| p.signers.iter().enumerate())
      .map(|(i, s)| {
        let caps = raw
          .and_then(|r| r.get(i))
          .and_then(|r| r.get("clist"))
          .and_then(Json::as_array)
          .map(|c| {
            c.iter()
              .map(|cap| TransactionCapability {
                name: cap.get("name").and_then(Json::as_str).unwrap_or_default().to_owned(),
                args: cap.get("args").map_or_else(|| "[]".to_owned(), Json::to_text),
              })
              .collect()
          })
          .unwrap_or_default();
        Signer {
          request_key: t.request_key(),
          position: i,
          pubkey: s.pub_key.clone(),
          address: s.address.clone(),
          scheme: Some(s.scheme.map(|s| s.name().to_owned()).unwrap_or_default()),
          clist: caps,
        }
      })
      .collect()
  }
}

pub(crate) struct TransactionMeta(Transaction);

impl TransactionMeta {
  fn meta(&self) -> Option<&kda_pact_api::PublicMeta> {
    self.0.0.payload.as_ref().map(|p| &p.meta)
  }

  fn created(&self) -> DateTime {
    DateTime::seconds(self.meta().map_or(0, |m| m.creation_time.wrapping_to_i64()))
  }

  fn price(&self) -> String {
    self
      .meta()
      .map_or_else(|| "0".to_owned(), |m| scalars::plain(&m.gas_price.to_string()))
  }

  fn from(&self) -> String {
    self.meta().map(|m| m.sender.clone()).unwrap_or_default()
  }
}

#[Object(name = "TransactionMeta")]
impl TransactionMeta {
  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> BigInt {
    let chain = self
      .0
      .0
      .row
      .as_ref()
      .map(|r| r.chain)
      .or_else(|| self.meta().and_then(|m| m.chain_id.parse().ok().map(ChainId)));
    BigInt::number(chain.map_or(0, |c| c.0))
  }

  #[graphql(complexity = "child_complexity")]
  async fn creation_time(&self) -> DateTime {
    self.created()
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas_limit(&self) -> BigInt {
    BigInt::text(self.meta().map_or(0, |m| m.gas_limit).to_string())
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas_price(&self) -> String {
    self.price()
  }

  #[graphql(complexity = "child_complexity")]
  async fn sender(&self) -> String {
    self.from()
  }

  #[graphql(complexity = "child_complexity")]
  async fn ttl(&self) -> BigInt {
    BigInt::text(self.meta().map_or_else(|| "0".to_owned(), |m| m.ttl.to_string()))
  }
}

#[derive(Union)]
#[graphql(name = "TransactionPayload")]
pub(crate) enum TransactionPayload {
  ContinuationPayload(ContinuationPayload),
  ExecutionPayload(ExecutionPayload),
}

pub(crate) struct ContinuationPayload {
  data: String,
  pact_id: Option<String>,
  proof: Option<String>,
  rollback: Option<bool>,
  step: Option<i32>,
}

#[Object(name = "ContinuationPayload")]
impl ContinuationPayload {
  #[graphql(complexity = "child_complexity")]
  async fn data(&self) -> &String {
    &self.data
  }

  #[graphql(complexity = "child_complexity")]
  async fn pact_id(&self) -> Option<&String> {
    self.pact_id.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn proof(&self) -> Option<&String> {
    self.proof.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn rollback(&self) -> Option<bool> {
    self.rollback
  }

  #[graphql(complexity = "child_complexity")]
  async fn step(&self) -> Option<i32> {
    self.step
  }
}

pub(crate) struct ExecutionPayload {
  code: Option<String>,
  data: String,
}

#[Object(name = "ExecutionPayload")]
impl ExecutionPayload {
  /// The code as a JSON string, as the reference serves it.
  #[graphql(complexity = "child_complexity")]
  async fn code(&self) -> Option<&String> {
    self.code.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn data(&self) -> &String {
    &self.data
  }
}

pub(crate) struct Signer {
  request_key: String,
  position: usize,
  pubkey: String,
  address: Option<String>,
  scheme: Option<String>,
  clist: Vec<TransactionCapability>,
}

#[Object(name = "Signer")]
impl Signer {
  #[graphql(complexity = "child_complexity")]
  async fn address(&self) -> Option<&String> {
    self.address.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id("Signer", &ids::list(&[&self.request_key, &self.position.to_string()]))
  }

  #[graphql(complexity = "child_complexity")]
  async fn order_index(&self) -> Option<i32> {
    i32::try_from(self.position).ok()
  }

  #[graphql(complexity = "child_complexity")]
  async fn pubkey(&self) -> &String {
    &self.pubkey
  }

  #[graphql(complexity = "child_complexity")]
  async fn scheme(&self) -> Option<&String> {
    self.scheme.as_ref()
  }

  #[graphql(complexity = "5 + child_complexity")]
  async fn clist(&self) -> &Vec<TransactionCapability> {
    &self.clist
  }
}

impl Signer {
  /// The signer at `position` of the transaction.
  pub(crate) fn of(t: &Transaction, position: usize) -> Option<Self> {
    TransactionCommand(t.clone()).list().into_iter().nth(position)
  }
}

pub(crate) struct TransactionCapability {
  args: String,
  name: String,
}

#[Object(name = "TransactionCapability")]
impl TransactionCapability {
  #[graphql(complexity = "child_complexity")]
  async fn args(&self) -> &String {
    &self.args
  }

  #[graphql(complexity = "child_complexity")]
  async fn name(&self) -> &String {
    &self.name
  }
}

#[derive(Union)]
#[graphql(name = "TransactionInfo")]
pub(crate) enum TransactionInfo {
  TransactionMempoolInfo(TransactionMempoolInfo),
  TransactionResult(TransactionResult),
}

pub(crate) struct TransactionMempoolInfo {
  status: Option<String>,
}

#[Object(name = "TransactionMempoolInfo")]
impl TransactionMempoolInfo {
  #[graphql(complexity = "child_complexity")]
  async fn status(&self) -> Option<&String> {
    self.status.as_ref()
  }
}

connection!(
  TransactionResultEventsConnection = "TransactionResultEventsConnection",
  TransactionResultEventsConnectionEdge = "TransactionResultEventsConnectionEdge",
  Event,
  edges: nullable,
  total: yes
);
connection!(
  TransactionResultTransfersConnection = "TransactionResultTransfersConnection",
  TransactionResultTransfersConnectionEdge = "TransactionResultTransfersConnectionEdge",
  Transfer,
  edges: nullable,
  total: yes
);

pub(crate) struct TransactionResult(Transaction);

impl TransactionResult {
  fn result(&self) -> Option<&Json> {
    self.0.0.output.as_ref().and_then(|o| o.get("result"))
  }

  fn row(&self) -> async_graphql::Result<&TxRow> {
    self
      .0
      .row()
      .ok_or_else(|| internal("a pending transaction has no result"))
  }
}

#[Object(name = "TransactionResult")]
impl TransactionResult {
  #[graphql(complexity = "child_complexity")]
  async fn bad_result(&self) -> Option<String> {
    match self.result()?.get("status")?.as_str()? {
      "success" => None,
      _ => Some(self.result()?.get("error")?.to_text()),
    }
  }

  #[graphql(complexity = "child_complexity")]
  async fn continuation(&self) -> Option<String> {
    let c = self.0.0.output.as_ref()?.get("continuation")?;
    (!matches!(c, Json::Null)).then(|| c.to_text())
  }

  #[graphql(complexity = "child_complexity")]
  async fn event_count(&self) -> Option<BigInt> {
    self.0.0.result.as_ref().map(|r| BigInt::number(r.events.len() as u64))
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas(&self) -> BigInt {
    BigInt::text(self.0.0.result.as_ref().map_or(0, |r| r.gas).to_string())
  }

  #[graphql(complexity = "child_complexity")]
  async fn good_result(&self) -> Option<String> {
    match self.result()?.get("status")?.as_str()? {
      "success" => Some(self.result()?.get("data")?.to_text()),
      _ => None,
    }
  }

  #[graphql(complexity = "child_complexity")]
  async fn logs(&self) -> Option<String> {
    self
      .0
      .0
      .result
      .as_ref()
      .and_then(|r| r.logs)
      .map(kda_pact_crypto::PactHash::to_text)
  }

  #[graphql(complexity = "child_complexity")]
  async fn transaction_id(&self) -> Option<BigInt> {
    self
      .0
      .0
      .result
      .as_ref()
      .and_then(|r| r.tx_id)
      .map(|t| BigInt::text(t.to_string()))
  }

  #[graphql(complexity = "child_complexity", deprecation = "Use `block.height` instead.")]
  async fn height(&self) -> BigInt {
    BigInt::number(self.0.row().map_or(0, |r| r.height))
  }

  /// The platform data Chainweb attached, as its JSON.
  #[graphql(complexity = "child_complexity", deprecation = "Not used.")]
  async fn metadata(&self) -> String {
    self
      .0
      .0
      .output
      .as_ref()
      .and_then(|o| o.get("metaData"))
      .map_or_else(|| "null".to_owned(), Json::to_text)
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn block(&self, ctx: &Context<'_>) -> async_graphql::Result<Block> {
    let id = self.row()?.block;
    let api = ctx.data_unchecked::<Arc<Api>>();
    api
      .read(move |c| query::block_by_id(c, id))
      .await?
      .map(Block::of)
      .ok_or_else(|| internal("the transaction's block is not indexed"))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<TransactionResultTransfersConnection> {
    let w = window(first, last, after, before)?;
    let filter = TransferFilter {
      tx: Some(self.row()?.id),
      ..TransferFilter::default()
    };
    let api = ctx.data_unchecked::<Arc<Api>>();
    let f = filter.clone();
    let page = api.read(move |c| query::transfers(c, &f, &w)).await?;
    Ok(TransactionResultTransfersConnection::of(
      page,
      Transfer::of,
      Total::count(move |c| query::count_transfers(c, &filter)),
    ))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn events(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<TransactionResultEventsConnection> {
    let w = window(first, last, after, before)?;
    let filter = EventFilter {
      tx: Some(self.row()?.id),
      ..EventFilter::default()
    };
    let api = ctx.data_unchecked::<Arc<Api>>();
    let f = filter.clone();
    let page = api.read(move |c| query::events(c, &f, &w)).await?;
    let known = self.0.0.result.as_ref().map(|r| r.events.len() as u64);
    let total = match known {
      Some(n) => Total::Known(n),
      None => Total::count(move |c| query::count_events(c, &filter)),
    };
    Ok(TransactionResultEventsConnection::of(page, Event::of, total))
  }
}

/// Whether a decoded result succeeded, for the summaries that only say.
pub(crate) fn failed(t: &Transaction) -> Option<String> {
  match &t.0.result.as_ref()?.result {
    PactResult::Success(_) => None,
    PactResult::Failure(e) => Some(e.to_json()),
  }
}

/// `TransactionSummary`: the fields of a transaction search hit.
pub(crate) struct TransactionSummary(pub(crate) Transaction);

#[Object(name = "TransactionSummary")]
impl TransactionSummary {
  #[graphql(complexity = "child_complexity")]
  async fn request_key(&self) -> String {
    self.0.request_key()
  }

  #[graphql(complexity = "child_complexity")]
  async fn height(&self) -> BigInt {
    BigInt::number(self.0.row().map_or(0, |r| r.height))
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> BigInt {
    BigInt::number(self.0.row().map_or(0, |r| r.chain.0))
  }

  #[graphql(complexity = "child_complexity")]
  async fn canonical(&self) -> bool {
    true
  }

  #[graphql(complexity = "child_complexity")]
  async fn creation_time(&self) -> DateTime {
    TransactionMeta(self.0.clone()).created()
  }

  #[graphql(complexity = "child_complexity")]
  async fn bad_result(&self) -> Option<String> {
    failed(&self.0)
  }

  #[graphql(complexity = "child_complexity")]
  async fn sender(&self) -> String {
    TransactionMeta(self.0.clone()).from()
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas(&self) -> String {
    self.0.0.result.as_ref().map_or(0, |r| r.gas).to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas_limit(&self) -> String {
    self.0.0.payload.as_ref().map_or(0, |p| p.meta.gas_limit).to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn gas_price(&self) -> String {
    TransactionMeta(self.0.clone()).price()
  }

  #[graphql(complexity = "child_complexity")]
  async fn code(&self) -> Option<String> {
    match self.0.0.payload.as_ref().map(|p| &p.rpc) {
      Some(PactRpc::Exec(e)) => Some(e.code.clone()),
      _ => None,
    }
  }
}
