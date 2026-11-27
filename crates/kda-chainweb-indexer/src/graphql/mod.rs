//! The Kadena GraphQL API over the index, compatible with indexer-kadena's
//! schema (at `90a4be1`) for every field kept: HTTP (GET and POST) and
//! graphql-ws on `/graphql`.
//!
//! Kept from the reference because clients see it: node ids (base64 of
//! `Type:payload`), the connection shapes and which have `totalCount`, a
//! page of 20 by default, the refusal of `after` with `before` or `last`
//! and of `first` with `last` or `before`, each field's complexity
//! (`(value + children) × multipliers`, fields without one costing their
//! children) with its limit of 4,000, and each scalar's JSON form per
//! field. Fixed
//! rather than copied: `parametersFilter` is honoured, a continuation is a
//! `ContinuationPayload` at every step, `minimumDepth` is measured from
//! each chain's indexed head, the chains are the version's, pages hold
//! at most 1,000 rows, and the depth limit admits every known consumer
//! ([`DEPTH`]). The DEX fields are omitted.

mod account;
mod block;
mod connection;
mod event;
mod ids;
mod network;
mod root;
mod scalars;
mod subscription;
mod transaction;
mod transfer;

use std::net::SocketAddr;
use std::sync::Arc;

use async_graphql::{EmptyMutation, ErrorExtensions, Schema};
use async_graphql_axum::{GraphQLBatchRequest, GraphQLProtocol, GraphQLResponse, GraphQLWebSocket};
use axum::Router;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Request, State};
use axum::http::Method;
use axum::response::{IntoResponse, Response};
use kda_chainweb_rest::AccessLog;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult, LocalOptions};
use rusqlite::Connection;
use tokio::sync::broadcast;

use crate::index::IndexError;
use crate::ingest::Indexed;
use crate::read::Reader;
use crate::source::ChainState;

pub use root::Query;
pub use subscription::Subscription;

/// The schema served on `/graphql`.
pub type KadenaSchema = Schema<Query, EmptyMutation, Subscription>;

/// The reference's complexity limit.
pub const COMPLEXITY: usize = 4000;
/// The depth limit, counted as async-graphql counts it: every field, so
/// one more than the reference's count of fields with a selection. The
/// reference's limit of 9 refuses the wallet SDK's `accountTransfers`
/// (10) and kadena.js's e2e `getTransactions` (11); this is the depth
/// limit library's own default, 12, under which every known consumer's
/// operation passes.
pub const DEPTH: usize = 13;

/// What the resolvers read: the index, chain state through the host or
/// the node, and the writer's commits.
pub struct Api {
  reader: Arc<Reader>,
  state: Option<Arc<dyn ChainState>>,
  version: ChainwebVersion,
  commits: broadcast::Sender<Indexed>,
  host: String,
}

impl Api {
  /// The API over `reader` for `version`, reading chain state through
  /// `state` when there is one, following the writer's `commits`;
  /// `host` is what `networkInfo.networkHost` names.
  #[must_use]
  pub fn new(
    reader: Arc<Reader>,
    state: Option<Arc<dyn ChainState>>,
    version: ChainwebVersion,
    commits: broadcast::Sender<Indexed>,
    host: String,
  ) -> Self {
    Self {
      reader,
      state,
      version,
      commits,
      host,
    }
  }

  /// The schema over this API, with the reference's limits.
  #[must_use]
  pub fn schema(self) -> KadenaSchema {
    Schema::build(Query, EmptyMutation, Subscription)
      .data(Arc::new(self))
      .limit_complexity(COMPLEXITY)
      .limit_depth(DEPTH)
      .finish()
  }

  /// Runs `f` on a reader connection, on a blocking thread.
  pub(crate) async fn read<T: Send + 'static>(
    &self,
    f: impl FnOnce(&Connection) -> Result<T, IndexError> + Send + 'static,
  ) -> async_graphql::Result<T> {
    let reader = Arc::clone(&self.reader);
    tokio::task::spawn_blocking(move || reader.read(f))
      .await
      .map_err(|e| internal(e.to_string()))?
      .map_err(|e| internal(e.to_string()))
  }

  /// Runs `command` on `chain` through the host or the node, on a
  /// blocking thread; `None` without chain state.
  pub(crate) async fn local(
    &self,
    chain: ChainId,
    command: Command,
    options: LocalOptions,
  ) -> Option<Result<CommandResult, String>> {
    let state = Arc::clone(self.state.as_ref()?);
    Some(
      tokio::task::spawn_blocking(move || state.local(chain, &command, options).map_err(|e| e.0))
        .await
        .unwrap_or_else(|e| Err(e.to_string())),
    )
  }

  pub(crate) async fn pending(&self, chain: ChainId, key: kda_pact_crypto::PactHash) -> Option<Command> {
    let state = Arc::clone(self.state.as_ref()?);
    tokio::task::spawn_blocking(move || state.pending(chain, &key))
      .await
      .ok()
      .flatten()
  }

  pub(crate) fn network_id(&self) -> &str {
    self
      .state
      .as_ref()
      .map_or(self.version.name.as_str(), |s| s.network_id())
  }

  pub(crate) fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  pub(crate) fn host(&self) -> &str {
    &self.host
  }

  pub(crate) fn commits(&self) -> broadcast::Receiver<Indexed> {
    self.commits.subscribe()
  }

  /// The version's chains at its latest graph.
  pub(crate) fn chains(&self) -> Vec<ChainId> {
    self.version.graph.chains().collect()
  }
}

/// A union field's value as GraphQL answers it when the query selects
/// nothing of the member it resolves to: `{}`, where async-graphql 7.2
/// answers `null` (the issue drafted in `docs/plans/indexer.md`).
pub(crate) struct Selected<T>(pub(crate) T);

impl<T: async_graphql::OutputType> async_graphql::OutputType for Selected<T> {
  fn type_name() -> std::borrow::Cow<'static, str> {
    T::type_name()
  }

  fn create_type_info(registry: &mut async_graphql::registry::Registry) -> String {
    T::create_type_info(registry)
  }

  async fn resolve(
    &self,
    ctx: &async_graphql::ContextSelectionSet<'_>,
    field: &async_graphql::Positioned<async_graphql::parser::types::Field>,
  ) -> async_graphql::ServerResult<async_graphql::Value> {
    match self.0.resolve(ctx, field).await? {
      async_graphql::Value::Null => Ok(async_graphql::Value::Object(
        async_graphql::indexmap::IndexMap::default(),
      )),
      v => Ok(v),
    }
  }
}

/// An error answered with `extensions.code`.
pub(crate) fn error(code: &'static str, message: impl Into<String>) -> async_graphql::Error {
  async_graphql::Error::new(message).extend_with(|_, e| e.set("code", code))
}

pub(crate) fn internal(message: impl Into<String>) -> async_graphql::Error {
  error("INTERNAL_SERVER_ERROR", message)
}

pub(crate) fn bad_input(message: impl Into<String>) -> async_graphql::Error {
  error("BAD_USER_INPUT", message)
}

/// `@complexity(value: 1, multipliers: ["first", "last"])`: absent
/// multipliers count once.
pub(crate) fn paged(child: usize, first: Option<i32>, last: Option<i32>) -> usize {
  paged_from(1, child, first, last)
}

/// `@complexity(value: <value>, multipliers: ["first", "last"])`.
pub(crate) fn paged_from(value: usize, child: usize, first: Option<i32>, last: Option<i32>) -> usize {
  let times = |n: Option<i32>| n.map_or(1, |n| usize::try_from(n).unwrap_or(0));
  (value + child).saturating_mul(times(first)).saturating_mul(times(last))
}

/// `@complexity(value: 1, multipliers: ["quantity"])`.
pub(crate) fn by_quantity(child: usize, quantity: Option<i32>) -> usize {
  (1 + child).saturating_mul(quantity.map_or(1, |q| usize::try_from(q).unwrap_or(0)))
}

/// The routes: `/graphql` for HTTP and graphql-ws, through the host's
/// CORS policy and access log.
pub fn router(schema: KadenaSchema, log: Arc<AccessLog>) -> Router {
  Router::new()
    .route("/graphql", axum::routing::any(serve))
    .with_state((schema, log))
}

async fn serve(
  State((schema, log)): State<(KadenaSchema, Arc<AccessLog>)>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  kda_chainweb_rest::http::logged(&log, peer, req, |req| async move {
    let (mut parts, body) = req.into_parts();
    if parts.method == Method::GET
      && let Ok(protocol) = GraphQLProtocol::from_request_parts(&mut parts, &()).await
      && let Ok(upgrade) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await
    {
      return upgrade
        .protocols(async_graphql::http::ALL_WEBSOCKET_PROTOCOLS)
        .on_upgrade(move |stream| GraphQLWebSocket::new(stream, schema, protocol).serve())
        .into_response();
    }
    let req = Request::from_parts(parts, body);
    match GraphQLBatchRequest::<async_graphql_axum::rejection::GraphQLRejection>::from_request(req, &()).await {
      Ok(batch) => GraphQLResponse::from(schema.execute_batch(batch.into_inner()).await).into_response(),
      Err(e) => e.into_response(),
    }
  })
  .await
}
