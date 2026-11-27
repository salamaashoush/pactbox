//! The engine run against an in-process network (`kda-pact-network`), as
//! the playground runs it in the browser where there is no node to reach:
//! the same plan, probes, signing and journal records as against a node,
//! answered by the network's own `/local`, mempool and results. Keys are
//! the ones this process holds; there is no keystore, signer program or
//! offline signing here.

use kda_chainweb_version::ChainId;
use kda_pact_api::{LocalOptions, UserSig};
use kda_pact_network::{LocalResult, Network};
use kda_pact_value::Time;

use crate::engine::{Engine, Next, Report, Request, Response};
use crate::journal::{Journal, Record};
use crate::keys::KeyRing;
use crate::plan::Plan;

/// The hash of chain 0's genesis header, which names the network in the
/// journal.
#[must_use]
pub fn genesis(network: &Network) -> String {
  network
    .chain(ChainId(0))
    .and_then(|c| c.block(0))
    .map(|b| b.header.hash().to_string())
    .unwrap_or_default()
}

/// The network's clock: the latest block time of any chain. Commands are
/// created at it, so they are never ahead of the chain whatever its
/// clock, which in a browser is not the wall clock.
fn now(network: &Network) -> Time {
  Time::from_posix_micros(
    network
      .chains()
      .iter()
      .map(|c| c.head().header.creation_time())
      .max()
      .unwrap_or(0),
  )
}

/// Runs `plan` on `network` after `journal`; the report and the records
/// the run adds to the journal. A block is mined after each send, as the
/// development mining schedule mines one for a batch.
#[must_use]
pub fn deploy_in_process(network: &mut Network, plan: Plan, journal: Journal, keys: &KeyRing) -> (Report, Vec<Record>) {
  let mut records = Vec::new();
  if journal.records.is_empty() {
    records.push(Record::Network {
      network_id: plan.network_id.clone(),
      genesis: genesis(network),
    });
  }
  let mut engine = Engine::new(plan, journal, false, now(network));
  loop {
    let wanted = engine.next(now(network));
    records.extend(engine.take_records());
    let request = match wanted {
      Next::Done(report) => return (report, records),
      Next::Request(r) => r,
    };
    let response = match request {
      Request::Local {
        chain,
        command,
        preflight,
      } => Response::Local(
        match network.local(
          chain,
          &command,
          LocalOptions {
            preflight,
            skip_signatures: true,
            rewind_depth: 0,
          },
        ) {
          Ok(LocalResult::Legacy(r) | LocalResult::Preflight(r)) => Ok(Box::new(r)),
          Ok(LocalResult::MetadataFailure(errors)) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
          Err(e) => Err(e.to_string()),
        },
      ),
      Request::Send { chain, command } => Response::Sent(
        network
          .submit_batch(chain, &[command])
          .and_then(|keys| network.mine().map(|()| keys))
          .map_err(|e| e.to_string()),
      ),
      Request::Poll { chain, keys, .. } => Response::Polled(Ok(
        keys
          .iter()
          .filter_map(|k| network.poll_confirmed(chain, k, 0))
          .collect(),
      )),
      Request::Sign {
        hash,
        payload,
        keys: wanted,
        ..
      } => Response::Signed(keys.sign_held(&hash, &payload, &wanted).and_then(|sigs| {
        sigs
          .into_iter()
          .map(|(public, sig)| sig.map(UserSig::Ed25519).ok_or(format!("no secret key for {public}")))
          .collect()
      })),
      Request::Collect { .. } => Response::Collected(Err("offline signing is not available in process".to_owned())),
    };
    engine.answer(response);
  }
}
