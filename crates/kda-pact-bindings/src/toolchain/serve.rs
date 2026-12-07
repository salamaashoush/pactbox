//! Chainweb's Pact API, and the development routes `pact dev` and the test
//! host add beside it, answered from an in-process network: the browser's
//! counterpart of `kda-chainweb-rest` over `NetworkBackend`, which needs a
//! thread and a socket the browser does not give. A send seals its block at
//! once, as the development networks' on-demand mining does.

use kda_pact_api::{Command, LocalOptions, Payload, SpvRequest, SubmitBatch};
use kda_pact_crypto::PactHash;
use kda_pact_network::{ChainId, LocalResult, Network, NetworkError, SnapshotId};
use serde_json::{Map, Value, json};

/// `/local` of a command's JSON on `chain`: its result's JSON.
///
/// # Errors
///
/// A command that does not decode, an unknown chain, or a metadata failure.
pub(crate) fn local(
  network: &mut Network,
  chain: u32,
  body: &str,
  preflight: bool,
  skip_signatures: bool,
) -> Result<String, String> {
  let command = Command::from_json(body).map_err(|e| e.to_string())?;
  let result = network
    .local(
      ChainId(chain),
      &command,
      LocalOptions {
        preflight,
        skip_signatures,
        rewind_depth: 0,
      },
    )
    .map_err(|e| e.to_string())?;
  match result {
    LocalResult::Legacy(r) | LocalResult::Preflight(r) => Ok(r.to_json()),
    LocalResult::MetadataFailure(errors) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
    LocalResult::Timeout => Err("Transaction timed out".to_owned()),
  }
}

/// `/send` of a `{ "cmds": [...] }` batch on `chain`, sealed in a block at
/// once: the request keys. A command created after the chain's head moves
/// the clock to it first, since the browser's clock and the network's
/// differ.
///
/// # Errors
///
/// A batch that does not decode, a command the mempool refuses, or mining
/// failing.
pub(crate) fn send(network: &mut Network, chain: u32, body: &str) -> Result<Vec<String>, String> {
  let batch = SubmitBatch::from_json(body).map_err(|e| e.to_string())?;
  let created = batch
    .cmds
    .iter()
    .filter_map(|c| Payload::from_client_json(&c.cmd).ok())
    .filter_map(|p| p.meta.creation_time.to_i64())
    .map(|secs| secs.saturating_mul(1_000_000))
    .max();
  if let (Some(created), Some(head)) = (
    created,
    network.chain(ChainId(chain)).map(|c| c.head().header.creation_time()),
  ) && created > head
  {
    network
      .set_time(created.saturating_add(1_000_000))
      .map_err(|e| e.to_string())?;
  }
  let keys = network
    .submit_batch(ChainId(chain), &batch.cmds)
    .map_err(|e| e.to_string())?;
  network.mine().map_err(|e| e.to_string())?;
  Ok(keys.into_iter().map(|k| k.to_string()).collect())
}

/// `/poll` of request keys on `chain`: the results found, by key.
#[must_use]
pub(crate) fn poll(network: &Network, chain: u32, keys: &[String]) -> Map<String, Value> {
  keys
    .iter()
    .filter_map(|text| {
      let key = PactHash::parse(text)?;
      let result = network.poll_confirmed(ChainId(chain), &key, 0)?;
      Some((text.clone(), serde_json::from_str(&result.to_json()).ok()?))
    })
    .collect()
}

/// `/spv` of `{ "requestKey", "targetChainId" }` on `chain`: mines as many
/// cross-chain rounds as the graph requires and returns the base64url SPV proof.
///
/// # Errors
///
/// Invalid JSON body, invalid request key or target chain id, or proof failure.
pub(crate) fn spv(network: &mut Network, chain: u32, body: &str) -> Result<String, String> {
  let req = SpvRequest::from_json(body).map_err(|e| e.to_string())?;
  let key = PactHash::parse(&req.request_key).ok_or_else(|| format!("invalid requestKey `{}`", req.request_key))?;
  let target: u32 = req
    .target_chain_id
    .parse()
    .map_err(|_| format!("invalid targetChainId `{}`", req.target_chain_id))?;
  let proof = network
    .mine_spv_proof(ChainId(chain), &key, ChainId(target))
    .map_err(|e| e.to_string())?;
  Ok(proof.to_base64())
}

/// Moves the network's clock up to `now_micros`, sealing a round, when its
/// latest block is older. A browser network's blocks are on a clock of its
/// own, where a native one runs on the wall clock, which a test's client
/// builds commands at.
///
/// # Errors
///
/// Mining failing.
pub(crate) fn catch_up(network: &mut Network, now_micros: i64) -> Result<(), NetworkError> {
  let head = network
    .chains()
    .iter()
    .map(|c| c.head().header.creation_time())
    .max()
    .unwrap_or(0);
  if now_micros > head {
    network.set_time(now_micros)?;
  }
  Ok(())
}

/// An answer: its status and JSON body.
pub(crate) struct Answer {
  pub(crate) status: u16,
  pub(crate) body: String,
}

fn ok(body: &Value) -> Answer {
  Answer {
    status: 200,
    body: body.to_string(),
  }
}

fn refused(status: u16, message: impl Into<String>) -> Answer {
  Answer {
    status,
    body: json!({ "error": message.into() }).to_string(),
  }
}

fn snapshot_status(e: &NetworkError) -> u16 {
  match e {
    NetworkError::UnknownSnapshot(_) => 404,
    NetworkError::SnapshotsRequireMemory | NetworkError::TimeBeforeHead { .. } => 400,
    _ => 500,
  }
}

fn id_of(body: &Value) -> Result<SnapshotId, Answer> {
  body["id"]
    .as_u64()
    .map(SnapshotId)
    .ok_or_else(|| refused(400, "missing `id`"))
}

/// The Pact API route `/chainweb/0.0/<version>/chain/<chain>/pact/api/v1/<op>`
/// or `/chainweb/0.0/<version>/chain/<chain>/pact/spv`.
fn pact_route(path: &str) -> Option<(u32, &str)> {
  let rest = path.strip_prefix("/chainweb/0.0/")?;
  let mut parts = rest.split('/');
  let _version = parts.next()?;
  if parts.next()? != "chain" {
    return None;
  }
  let chain = parts.next()?.parse().ok()?;
  if parts.next()? != "pact" {
    return None;
  }
  match parts.next()? {
    "spv" => parts.next().is_none().then_some((chain, "spv")),
    "api" => {
      if parts.next()? != "v1" {
        return None;
      }
      let op = parts.next()?;
      parts.next().is_none().then_some((chain, op))
    },
    _ => None,
  }
}

/// Answers `method target` with `body` from `network`: Chainweb's Pact API
/// (`local`, `send`, `poll`, `listen`), `/make-blocks`, and the development
/// routes `/dev/snapshot`, `/dev/revert`, `/dev/release` and `/dev/time`,
/// whose `advance` counts from the wall clock `now_micros` when the network
/// lags it.
pub(crate) fn route(network: &mut Network, method: &str, target: &str, body: &str, now_micros: i64) -> Answer {
  let (path, query) = target.split_once('?').unwrap_or((target, ""));
  let flag = |name: &str| {
    query
      .split('&')
      .find_map(|pair| pair.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
  };
  if method != "POST" {
    return refused(405, format!("{method} {path}: only POST is answered here"));
  }
  let json: Value = if body.trim().is_empty() {
    Value::Object(Map::new())
  } else {
    match serde_json::from_str(body) {
      Ok(v) => v,
      Err(e) => return refused(400, format!("invalid JSON: {e}")),
    }
  };
  if let Some((chain, op)) = pact_route(path) {
    return match op {
      "local" => match local(
        network,
        chain,
        body,
        flag("preflight") == Some("true"),
        flag("signatureVerification") == Some("false"),
      ) {
        Ok(result) => Answer {
          status: 200,
          body: result,
        },
        Err(e) => refused(400, e),
      },
      "send" => match send(network, chain, body) {
        Ok(keys) => ok(&json!({ "requestKeys": keys })),
        Err(e) => refused(400, e),
      },
      "poll" => {
        let keys: Vec<String> = json["requestKeys"]
          .as_array()
          .map(|keys| keys.iter().filter_map(|k| k.as_str().map(ToOwned::to_owned)).collect())
          .unwrap_or_default();
        ok(&Value::Object(poll(network, chain, &keys)))
      },
      "listen" => {
        let key = json["listen"].as_str().unwrap_or_default().to_owned();
        match poll(network, chain, std::slice::from_ref(&key)).remove(&key) {
          Some(result) => ok(&result),
          None => refused(404, "request key not found"),
        }
      },
      "spv" => match spv(network, chain, body) {
        Ok(proof) => ok(&Value::String(proof)),
        Err(e) => refused(400, e),
      },
      other => refused(404, format!("no Pact API endpoint {other}")),
    };
  }
  let result = match path {
    "/dev/snapshot" => network.take_snapshot().map(|id| json!({ "id": id.0 })),
    "/dev/revert" => match id_of(&json) {
      Ok(id) => network.revert_snapshot(id).map(|()| json!({})),
      Err(answer) => return answer,
    },
    "/dev/release" => match id_of(&json) {
      Ok(id) => Ok(json!({ "released": network.release_snapshot(id) })),
      Err(answer) => return answer,
    },
    "/dev/time" => {
      if let Some(seconds) = json["advance"].as_u64() {
        catch_up(network, now_micros)
          .and_then(|()| network.advance_time(seconds))
          .map(|time| json!({ "time": time }))
      } else if let Some(micros) = json["set"].as_i64() {
        network.set_time(micros).map(|time| json!({ "time": time }))
      } else {
        return refused(400, "expected `advance` (seconds) or `set` (microseconds)");
      }
    },
    "/make-blocks" => {
      let rounds = json
        .as_object()
        .map_or(0, |counts| counts.values().filter_map(Value::as_u64).max().unwrap_or(0));
      (0..rounds).try_for_each(|_| network.mine()).map(|()| json!({}))
    },
    other => return refused(404, format!("no route {other}")),
  };
  match result {
    Ok(value) => ok(&value),
    Err(e) => refused(snapshot_status(&e), e.to_string()),
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_network::NetworkConfig;

  use super::*;

  #[test]
  fn reads_the_pact_api_route() {
    assert_eq!(
      pact_route("/chainweb/0.0/development/chain/3/pact/api/v1/send"),
      Some((3, "send"))
    );
    assert_eq!(pact_route("/chainweb/0.0/development/chain/x/pact/api/v1/send"), None);
    assert_eq!(pact_route("/chainweb/0.0/development/cut"), None);
  }

  #[test]
  fn snapshots_time_and_blocks_answer_as_the_dev_routes_do() {
    let mut network = Network::new(NetworkConfig::development()).unwrap();
    let height = |n: &Network| n.chains()[0].height();
    let start = height(&network);
    let snap = route(&mut network, "POST", "/dev/snapshot", "{}", 0);
    assert_eq!(snap.status, 200);
    let id: Value = serde_json::from_str(&snap.body).unwrap();
    assert_eq!(
      route(&mut network, "POST", "/make-blocks", r#"{"0":2,"1":1}"#, 0).status,
      200
    );
    assert_eq!(height(&network), start + 2);
    assert_eq!(
      route(&mut network, "POST", "/dev/time", r#"{"advance":3600}"#, 0).status,
      200
    );
    assert_eq!(route(&mut network, "POST", "/dev/time", r#"{"set":1}"#, 0).status, 400);
    let revert = format!(r#"{{"id":{}}}"#, id["id"]);
    assert_eq!(route(&mut network, "POST", "/dev/revert", &revert, 0).status, 200);
    assert_eq!(height(&network), start);
    assert_eq!(
      route(&mut network, "POST", "/dev/release", &revert, 0).body,
      r#"{"released":true}"#
    );
    assert_eq!(route(&mut network, "POST", "/dev/revert", &revert, 0).status, 404);
    assert_eq!(route(&mut network, "GET", "/dev/snapshot", "", 0).status, 405);
    assert_eq!(route(&mut network, "POST", "/nowhere", "{}", 0).status, 404);
  }
}
