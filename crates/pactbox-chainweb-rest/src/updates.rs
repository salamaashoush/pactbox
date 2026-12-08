//! `GET header/updates` and `GET block/updates`: server-sent events, one
//! `BlockHeader` event for each block a cut the backend moves to adds,
//! from the cut it had when the stream opened. A block a reorganisation
//! takes back is not announced.
//!
//! Chainweb compares each cut with the one before chain by chain, in its
//! `HashMap`'s order, walking the two heads down to where they meet, and
//! merges the chains' walks, each from its highest block down, ordered by
//! `chain + height * chains`, with a block taken back counting
//! negatively. The walks are not sorted, so the merge does not sort them;
//! the events come in the order that merge leaves them in.

use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use http_body::Frame;
use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_version::ChainId;
use pactbox_chainweb_version::hash_map::chain_order_on;
use pactbox_crypto::encode_base16;
use pactbox_value::json::Json;
use tokio::sync::Notify;
use tokio::sync::futures::OwnedNotified;

use crate::backend::{Backend, Internal};
use crate::http::{plain, status};
use crate::routes::{Items, Service};

/// Maximum concurrent SSE header/block update streams per service router.
const MAX_UPDATE_STREAMS: usize = 2000;

/// The stream, from the backend's cut now.
pub(crate) fn stream(service: &Service, items: Items, open_streams: &Arc<AtomicUsize>) -> Response {
  let prev = open_streams.fetch_add(1, Ordering::AcqRel);
  if prev >= MAX_UPDATE_STREAMS {
    open_streams.fetch_sub(1, Ordering::AcqRel);
    return plain(StatusCode::SERVICE_UNAVAILABLE, "too many update streams");
  }
  let Ok(heads) = service.backend.heads() else {
    open_streams.fetch_sub(1, Ordering::AcqRel);
    return status(StatusCode::INTERNAL_SERVER_ERROR);
  };
  let updates = Updates {
    backend: Arc::clone(&service.backend),
    payloads: items == Items::Blocks,
    cut: heads.into_iter().map(|h| (h.chain(), h)).collect(),
    pending: VecDeque::new(),
    wake: Box::pin(Arc::clone(&service.blocks).notified_owned()),
    blocks: Arc::clone(&service.blocks),
    open_streams: Arc::clone(open_streams),
  };
  let mut r = plain(StatusCode::OK, Body::new(updates));
  r.headers_mut()
    .insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
  r
}

struct Updates {
  backend: Arc<dyn Backend>,
  payloads: bool,
  cut: BTreeMap<ChainId, BlockHeader>,
  pending: VecDeque<Bytes>,
  blocks: Arc<Notify>,
  wake: Pin<Box<OwnedNotified>>,
  open_streams: Arc<AtomicUsize>,
}

impl Drop for Updates {
  fn drop(&mut self) {
    self.open_streams.fetch_sub(1, Ordering::AcqRel);
  }
}

impl Updates {
  /// The events of the backend's cut since the last one seen.
  fn catch_up(&mut self) -> Result<(), Internal> {
    let b = &*self.backend;
    let heads = b.heads()?;
    if heads.iter().all(|h| self.cut.get(&h.chain()) == Some(h)) {
      return Ok(());
    }
    let added = added(b, &self.cut, &heads)?;
    self.cut = heads.into_iter().map(|h| (h.chain(), h)).collect();
    let events: Vec<Bytes> = added
      .iter()
      .map(|h| event(b, h, self.payloads))
      .collect::<Result<_, _>>()?;
    self.pending.extend(events);
    Ok(())
  }
}

impl http_body::Body for Updates {
  type Data = Bytes;
  type Error = std::convert::Infallible;

  fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
    loop {
      if let Some(event) = self.pending.pop_front() {
        return Poll::Ready(Some(Ok(Frame::data(event))));
      }
      // Register waiter before draining so blocks sealed concurrently cannot be missed.
      self.wake.as_mut().enable();
      if self.catch_up().is_err() {
        return Poll::Ready(None);
      }
      if !self.pending.is_empty() {
        continue;
      }
      match self.wake.as_mut().poll(cx) {
        Poll::Ready(()) => {
          let next = Arc::clone(&self.blocks).notified_owned();
          self.wake = Box::pin(next);
        },
        Poll::Pending => return Poll::Pending,
      }
    }
  }
}

/// A block of a chain's walk: added, or taken back.
struct Step {
  order: i128,
  added: Option<BlockHeader>,
}

/// The blocks `next` adds to `cut`, in the order Chainweb streams them.
fn added(
  backend: &dyn Backend,
  cut: &BTreeMap<ChainId, BlockHeader>,
  next: &[BlockHeader],
) -> Result<Vec<BlockHeader>, Internal> {
  let mut pairs: Vec<(&BlockHeader, &BlockHeader)> = next
    .iter()
    .filter_map(|n| cut.get(&n.chain()).map(|p| (p, n)))
    .collect();
  pairs.sort_by_key(|(_, n)| chain_order_on(&backend.version().name, n.chain()));
  let mut merged = Vec::new();
  for (old, new) in pairs.into_iter().rev() {
    merged = merge(merged, walk(backend, old, new)?);
  }
  Ok(merged.into_iter().filter_map(|s| s.added).collect())
}

/// `branchDiff`: from both heads down to where they meet, the old head's
/// side taken back and the new head's added, the higher first and both at
/// a height they share.
fn walk(backend: &dyn Backend, old: &BlockHeader, new: &BlockHeader) -> Result<Vec<Step>, Internal> {
  let order = |h: &BlockHeader| {
    let chains = backend.version().graph_at(h.height()).chains().count();
    i128::from(h.chain().0) + i128::from(h.height()) * i128::try_from(chains).unwrap_or(i128::MAX)
  };
  let parent = |h: &BlockHeader| backend.header(h.chain(), &h.parent());
  let mut steps = Vec::new();
  let (mut l, mut r) = (old.clone(), new.clone());
  while l.hash() != r.hash() {
    let (back, ahead) = (l.height() >= r.height(), r.height() >= l.height());
    if back {
      steps.push(Step {
        order: -order(&l),
        added: None,
      });
    }
    if ahead {
      steps.push(Step {
        order: order(&r),
        added: Some(r.clone()),
      });
    }
    if back {
      match parent(&l)? {
        Some(p) => l = p,
        None => break,
      }
    }
    if ahead {
      match parent(&r)? {
        Some(p) => r = p,
        None => break,
      }
    }
  }
  Ok(steps)
}

/// streaming's `mergeOn`, which takes from the left on a tie.
fn merge(left: Vec<Step>, right: Vec<Step>) -> Vec<Step> {
  let mut out = Vec::with_capacity(left.len() + right.len());
  let mut left = left.into_iter().peekable();
  let mut right = right.into_iter().peekable();
  loop {
    let take_left = match (left.peek(), right.peek()) {
      (Some(l), Some(r)) => l.order <= r.order,
      (Some(_), None) => true,
      (None, Some(_)) => false,
      (None, None) => break,
    };
    out.extend(if take_left { left.next() } else { right.next() });
  }
  out
}

/// A `BlockHeader` event: the header as an object, the block's payload
/// with its outputs for the block stream, its transaction count, its proof
/// of work hash and its target, written through aeson's `Value`, so with
/// sorted keys.
fn event(backend: &dyn Backend, header: &BlockHeader, payloads: bool) -> Result<Bytes, Internal> {
  let payload = backend
    .payload(header.chain(), &header.payload_hash())?
    .ok_or_else(|| Internal(format!("the payload of {}", header.hash())))?;
  let big_endian = |bytes: &[u8; 32]| {
    let mut b = *bytes;
    b.reverse();
    encode_base16(&b)
  };
  let mut data = String::from("{\"header\":");
  data.push_str(&header.to_object_json(&backend.version().name));
  if payloads {
    data.push_str(",\"payloadWithOutputs\":");
    data.push_str(&payload.to_json());
  }
  data.push_str(",\"powHash\":\"");
  data.push_str(&big_endian(&header.pow_hash(backend.version())));
  data.push_str("\",\"target\":\"");
  data.push_str(&big_endian(header.target()));
  data.push_str("\",\"txCount\":");
  data.push_str(&payload.transactions.transactions.len().to_string());
  data.push('}');
  let value = Json::parse(&data).ok_or_else(|| Internal("an update that is not JSON".to_owned()))?;
  Ok(Bytes::from(format!("event:BlockHeader\ndata:{}\n\n", value.encode())))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn steps(orders: &[i128]) -> Vec<Step> {
    orders.iter().map(|&order| Step { order, added: None }).collect()
  }

  #[test]
  fn the_merge_takes_from_the_left_on_ties_and_does_not_sort() {
    let merged = merge(steps(&[3, 1]), steps(&[2, 3, 0]));
    let orders: Vec<i128> = merged.iter().map(|s| s.order).collect();
    assert_eq!(orders, vec![2, 3, 1, 3, 0]);
  }
}
