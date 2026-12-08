//! The Chainweb Revolution branch's routes for chains whose payloads a
//! provider other than Pact keeps, served on the networks only the branch
//! defines: a payload by height and hash (`height/<h>/payload/<hash>`) and
//! a batch of them (`payload/batch` with a list of `{"height","hash"}`),
//! in JSON or the provider's binary encoding, on both APIs; the answer of
//! the SPV event route for chains it cannot prove events of; and `/info`'s
//! `nodePayloadProviders`.

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_value::json::{Json, string};

use crate::backend::{Backend, EventProofError, Internal};
use crate::http::{plain, status, typed};
use crate::media::{JSON, JSON_UTF8, OCTET_STREAM, Offer, negotiate};
use crate::routes::{API, Failure, backend, body_within, decode_failure, key_not_found};

/// What the payload routes offer: JSON, or the provider's binary encoding.
const PAYLOAD: [Offer; 3] = [JSON_UTF8, JSON, OCTET_STREAM];

/// The most payloads a batch answers with: the branch's
/// `p2pPayloadBatchLimit`, below the configured limit on both APIs.
const BATCH_LIMIT: usize = 20;

/// The largest batch body read.
const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// `GET height/<h>/payload/<hash>`: the Minimal or EVM payload with `hash`,
/// found only under the height it is for, as the branch keys its payloads by
/// height and hash.
pub(crate) fn payload(
  b: &dyn Backend,
  accept: Option<&[u8]>,
  chain: ChainId,
  height: u64,
  hash: PayloadHash,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, &PAYLOAD) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let binary = offer.header == OCTET_STREAM.header;
  if matches!(b.provider(chain), Some(ProviderKind::Evm { .. })) {
    let found = backend(b.evm_payload(chain, height, &hash, binary))?;
    return Ok(match found {
      Some(bytes) => typed(StatusCode::OK, offer.header, bytes),
      None => key_not_found(&hash),
    });
  }
  let found = backend(b.minimal_payload(chain, &hash))?.filter(|p| p.height == height);
  Ok(match found {
    Some(p) if binary => typed(StatusCode::OK, offer.header, p.encode()),
    Some(p) => typed(StatusCode::OK, offer.header, p.to_json()),
    None => key_not_found(&hash),
  })
}

/// `POST payload/batch`: the payloads of a list of `{"height","hash"}`
/// the backend has, in the order asked, the first [`BATCH_LIMIT`] asked
/// for and no more.
pub(crate) async fn batch(
  b: &dyn Backend,
  req: Request,
  accept: Option<&[u8]>,
  chain: ChainId,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, &PAYLOAD) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let binary = offer.header == OCTET_STREAM.header;
  let text = body_within(req, &API, BODY_LIMIT).await?;
  let wanted: Vec<(u64, PayloadHash)> = ranked_hashes(&text)?.into_iter().take(BATCH_LIMIT).collect();
  if matches!(b.provider(chain), Some(ProviderKind::Evm { .. })) {
    let body = backend(b.evm_payload_batch(chain, &wanted, binary))?;
    return Ok(typed(StatusCode::OK, offer.header, body));
  }
  let mut found = Vec::new();
  for (height, hash) in wanted {
    if let Some(p) = backend(b.minimal_payload(chain, &hash))?.filter(|p| p.height == height) {
      found.push(p);
    }
  }
  Ok(if binary {
    typed(StatusCode::OK, offer.header, MinimalPayload::encode_batch(&found))
  } else {
    let json: Vec<String> = found.iter().map(MinimalPayload::to_json).collect();
    typed(StatusCode::OK, offer.header, format!("[{}]", json.join(",")))
  })
}

/// aeson's name of a JSON value's type, as its errors give it.
fn kind(j: &Json) -> &'static str {
  match j {
    Json::Object(_) => "Object",
    Json::Array(_) => "Array",
    Json::String(_) => "String",
    Json::Number(_) => "Number",
    Json::Bool(_) => "Boolean",
    Json::Null => "Null",
  }
}

/// A batch body, `[{"height": <h>, "hash": <hash>}, ...]`, with aeson's
/// errors for the shapes it is not.
fn ranked_hashes(text: &str) -> Result<Vec<(u64, PayloadHash)>, Failure> {
  let failure = |text: String| Failure::from(decode_failure(text));
  let json = Json::parse(text).ok_or_else(|| failure("Error in $: not a valid json value".to_owned()))?;
  let Json::Array(items) = &json else {
    return Err(failure(format!(
      "Error in $: parsing [] failed, expected Array, but encountered {}",
      kind(&json)
    )));
  };
  items
    .iter()
    .enumerate()
    .map(|(i, item)| {
      if !matches!(item, Json::Object(_)) {
        return Err(failure(format!(
          "Error in $[{i}]: parsing Ranked BlockPayloadHash failed, expected Object, but encountered {}",
          kind(item)
        )));
      }
      let field = |key: &str| {
        item
          .get(key)
          .ok_or_else(|| failure(format!("Error in $[{i}]: key {} not found", show_key(key))))
      };
      let height = match field("height")? {
        Json::Number(n) => n.parse::<u64>().ok(),
        _ => None,
      }
      .ok_or_else(|| failure(format!("Error in $[{i}].height: parsing Word64 failed")))?;
      let hash = field("hash")?
        .as_str()
        .and_then(PayloadHash::parse)
        .ok_or_else(|| failure(format!("Error in $[{i}].hash: parsing BlockPayloadHash failed")))?;
      Ok((height, hash))
    })
    .collect()
}

/// A key as Haskell's `show` quotes it in aeson's errors.
fn show_key(key: &str) -> String {
  format!("\"{key}\"")
}

/// The SPV event route's answer for an event on `source` proved for `target`:
/// 200 JSON on success, 404 plain text when disabled or missing, 422 plain
/// text on invalid/unsupported events, 500 when the provider fails.
pub(crate) fn event_proof(
  b: &dyn Backend,
  target: ChainId,
  source: ChainId,
  height: u64,
  tx: u64,
  event: u64,
) -> Response {
  match b.event_proof(target, source, height, tx, event) {
    Ok(json) => typed(StatusCode::OK, JSON_UTF8.header, json),
    Err(EventProofError::Disabled) => plain(StatusCode::NOT_FOUND, "disabled payload provider on chain"),
    Err(EventProofError::NotFound(msg)) => plain(StatusCode::NOT_FOUND, msg),
    Err(EventProofError::Unprocessable(msg)) => plain(StatusCode::UNPROCESSABLE_ENTITY, msg),
    Err(EventProofError::Internal(_)) => typed(
      StatusCode::INTERNAL_SERVER_ERROR,
      "text/plain; charset=utf-8",
      "Something went wrong",
    ),
  }
}

/// `/info`'s `nodePayloadProviders`: the version's provider of every
/// chain, keyed by the chain as text in text order.
pub(crate) fn node_payload_providers(version: &ChainwebVersion) -> Result<String, Internal> {
  let mut chains: Vec<(String, Option<ProviderKind>)> = version
    .graph
    .chains()
    .map(|c| (c.to_string(), version.provider(c)))
    .collect();
  chains.sort_by(|a, b| a.0.cmp(&b.0));
  let mut out = String::from("{");
  for (i, (chain, provider)) in chains.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    string(&mut out, chain);
    out.push(':');
    match provider {
      Some(ProviderKind::Pact) => out.push_str("{\"type\":\"pact\"}"),
      Some(ProviderKind::Evm { chain_id }) => {
        out.push_str("{\"ethChainId\":");
        out.push_str(&chain_id.to_string());
        out.push_str(",\"type\":\"eth\"}");
      },
      Some(ProviderKind::Minimal) => out.push_str("{\"type\":\"parked\"}"),
      None => return Err(Internal(format!("chain {chain} has no provider"))),
    }
  }
  out.push('}');
  Ok(out)
}
