//! A worker that does no work: it returns the work unchanged once blocks
//! are asked for. `POST /make-blocks` with `{"<chain>": n, ...}` adds `n`
//! blocks to each chain's goal. A mining thread waits until some chain
//! has a goal left, then takes one off its own chain's goal if that has
//! one, and returns its work whichever chain it is on, as
//! chainweb-mining-client's on-demand worker does.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::routing::any;
use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::ChainId;
use pactbox_value::json::Json;

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;

/// How often a waiting thread looks whether its job went stale.
const LOOK: Duration = Duration::from_millis(100);

/// Blocks asked for, by chain.
#[derive(Debug, Default)]
pub struct Goals {
  goals: Mutex<BTreeMap<ChainId, u64>>,
  added: Condvar,
}

impl Goals {
  /// Adds `counts` to the goals.
  pub fn add(&self, counts: &BTreeMap<ChainId, u64>) {
    let mut goals = self.goals.lock().unwrap_or_else(PoisonError::into_inner);
    for (chain, n) in counts {
      let goal = goals.entry(*chain).or_default();
      *goal = goal.saturating_add(*n);
    }
    self.added.notify_all();
  }

  /// Waits until some chain has a goal left and takes one off `chain`'s;
  /// `false` when `stop` is raised first.
  fn take(&self, chain: ChainId, stop: &Stop) -> bool {
    let mut goals = self.goals.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
      if stop.raised() {
        return false;
      }
      if goals.values().any(|g| *g != 0) {
        if let Some(g) = goals.get_mut(&chain) {
          *g = g.saturating_sub(1);
        }
        return true;
      }
      goals = self
        .added
        .wait_timeout(goals, LOOK)
        .unwrap_or_else(PoisonError::into_inner)
        .0;
    }
  }
}

pub struct OnDemand {
  log: Logger,
  goals: Arc<Goals>,
  address: SocketAddr,
}

impl OnDemand {
  /// The worker, its server listening on `address` on a thread of its
  /// own.
  ///
  /// # Errors
  ///
  /// The address not taking connections.
  pub fn start(log: Logger, address: SocketAddr) -> std::io::Result<Self> {
    let goals = Arc::new(Goals::default());
    let listener = std::net::TcpListener::bind(address)?;
    let address = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    let served = Arc::clone(&goals);
    let server_log = log.tagged("on-demand server");
    std::thread::Builder::new()
      .name("on-demand".to_owned())
      .spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
          Ok(r) => r,
          Err(e) => return server_log.error(format!("server exited unexpectedly: {e}")),
        };
        let served = runtime.block_on(async move {
          let listener = tokio::net::TcpListener::from_std(listener)?;
          axum::serve(listener, router(served)).await
        });
        if let Err(e) = served {
          server_log.error(format!("server exited unexpectedly: {e}"));
        }
      })?;
    Ok(Self { log, goals, address })
  }

  /// Where `/make-blocks` is served.
  #[must_use]
  pub fn address(&self) -> SocketAddr {
    self.address
  }
}

impl Worker for OnDemand {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    if !self.goals.take(job.chain, stop) {
      return Ok(None);
    }
    self.log.info(format!("block demanded for chain {}", job.chain));
    Ok(Some(job.work.clone()))
  }
}

/// `POST /make-blocks`; anything else is not found.
fn router(goals: Arc<Goals>) -> Router {
  Router::new().fallback(any(move |method: Method, uri: axum::http::Uri, body: Bytes| {
    let goals = Arc::clone(&goals);
    async move {
      if uri.path() != "/make-blocks" {
        return text(
          StatusCode::NOT_FOUND,
          "The on-demand worker's only endpoint is /make-block",
        );
      }
      let mut r = if method != Method::POST {
        text(StatusCode::METHOD_NOT_ALLOWED, "")
      } else if let Some(counts) = std::str::from_utf8(&body).ok().and_then(parse_counts) {
        goals.add(&counts);
        text(StatusCode::OK, "[]")
      } else {
        text(StatusCode::BAD_REQUEST, "invalid request body")
      };
      r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
      r
    }
  }))
}

fn text(status: StatusCode, body: &'static str) -> Response {
  let mut r = Response::new(Body::from(body));
  *r.status_mut() = status;
  r
}

/// `{"<chain>": n, ...}`: chain ids as keys, natural numbers as values.
fn parse_counts(text: &str) -> Option<BTreeMap<ChainId, u64>> {
  let json = Json::parse(text)?;
  let Json::Object(members) = &json else {
    return None;
  };
  members
    .iter()
    .map(|(k, v)| match v {
      Json::Number(n) => Some((ChainId(k.parse().ok()?), n.parse().ok()?)),
      _ => None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn goals_let_any_chain_through_while_one_is_left() {
    let goals = Goals::default();
    goals.add(&parse_counts(r#"{"0": 2, "3": 1}"#).expect("counts"));
    let stop = Stop::new();
    assert!(goals.take(ChainId(0), &stop));
    assert!(goals.take(ChainId(7), &stop));
    assert!(goals.take(ChainId(0), &stop));
    assert!(goals.take(ChainId(3), &stop));
    stop.raise();
    assert!(!goals.take(ChainId(0), &stop));
    assert_eq!(parse_counts("[1]"), None);
  }
}
