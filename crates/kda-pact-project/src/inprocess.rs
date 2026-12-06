//! The engine run against an in-process network (`kda-pact-network`), as
//! the playground runs it in the browser where there is no node to reach:
//! the same plan, probes, signing and journal records as against a node,
//! answered by the network's own `/local`, mempool and results. Keys are
//! the ones this process holds; there is no keystore, signer program or
//! offline signing here.

use kda_chainweb_version::ChainId;
use kda_pact_api::{LocalOptions, ModuleDescription, PactResult, UserSig};
use kda_pact_network::{LocalResult, Network, Tx};
use kda_pact_repl::check::analyze_in;
use kda_pact_value::{ModuleName, NamespaceName, PactValue, Time};

use crate::engine::{Engine, Next, Report, Request, Response, SignItem, SignOutcome};
use crate::journal::{Journal, Record};
use crate::keys::KeyRing;
use crate::plan::Plan;
use crate::target::TargetModules;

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
/// development mining schedule mines one for a batch. `on_record` sees each
/// record as the run writes it, so a step's progress can be shown as it
/// lands rather than once the run ends.
#[must_use]
pub fn deploy_in_process(
  network: &mut Network,
  plan: Plan,
  journal: Journal,
  keys: &KeyRing,
  on_record: &mut dyn FnMut(&Record),
) -> (Report, Vec<Record>) {
  let mut run = Run::new(network, plan, journal, false);
  loop {
    match run.resume(network, on_record) {
      Halt::Done(report) => return (report, run.records),
      Halt::Sign { items, .. } => run.answer(signed_with(keys, &items)),
    }
  }
}

/// `pact deploy --dry-run` against `network`: what each step would do on
/// each chain, from the same probes, with nothing sent and nothing for the
/// journal.
#[must_use]
pub fn plan_in_process(network: &mut Network, plan: Plan, journal: Journal, keys: &KeyRing) -> Report {
  let mut run = Run::new(network, plan, journal, true);
  loop {
    match run.resume(network, &mut |_| {}) {
      Halt::Done(report) => return report,
      Halt::Sign { items, .. } => run.answer(signed_with(keys, &items)),
    }
  }
}

/// Each item signed by the keys `keys` holds, side by side.
fn signed_with(keys: &KeyRing, items: &[SignItem]) -> Vec<Result<Vec<UserSig>, String>> {
  let batch: Vec<_> = items
    .iter()
    .map(|item| (&item.hash, item.payload.as_str(), item.keys.as_slice()))
    .collect();
  keys
    .sign_held_each(&batch)
    .into_iter()
    .map(|held| {
      held.and_then(|sigs| {
        sigs
          .into_iter()
          .map(|(public, sig)| {
            sig
              .map(|sig| kda_pact_api::Signer::for_keyset_key(&public, Vec::new()).user_sig(sig))
              .ok_or(format!("no secret key for {public}"))
          })
          .collect()
      })
    })
    .collect()
}

/// Where a run on an in-process network stops: for signatures it cannot
/// make itself, or with the report.
#[derive(Clone, Debug)]
pub enum Halt {
  /// Every chain's command for `step`, in one batch so a wallet approves a
  /// step once across all chains.
  Sign {
    step: String,
    items: Vec<SignItem>,
  },
  Done(Report),
}

/// A deploy on an in-process network that hands each signing to its
/// caller, as a browser hands it to a wallet: [`resume`](Self::resume)
/// runs it to its next signature or its end, and [`answer`](Self::answer)
/// gives the signatures. The network's own requests are answered here.
pub struct Run {
  engine: Engine,
  /// The records the run wrote for the journal, in order.
  pub records: Vec<Record>,
}

impl Run {
  /// A run of `plan` after `journal`; a deploy (not a dry run) into an
  /// empty journal starts it with the network's record.
  #[must_use]
  pub fn new(network: &Network, plan: Plan, journal: Journal, dry_run: bool) -> Self {
    let mut records = Vec::new();
    if journal.records.is_empty() && !dry_run {
      records.push(Record::Network {
        network_id: plan.network_id.clone(),
        genesis: genesis(network),
      });
    }
    Self {
      engine: Engine::new(plan, journal, dry_run, now(network)),
      records,
    }
  }

  /// Runs until a signature is needed or the run ends.
  pub fn resume(&mut self, network: &mut Network, on_record: &mut dyn FnMut(&Record)) -> Halt {
    loop {
      let wanted = self.engine.next(now(network));
      let written = self.engine.take_records();
      for record in &written {
        on_record(record);
      }
      self.records.extend(written);
      let request = match wanted {
        Next::Done(report) => return Halt::Done(report),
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
            Ok(LocalResult::MetadataFailure(errors)) => {
              Err(format!("Metadata validation failed: {}", errors.join(", ")))
            },
            Ok(LocalResult::Timeout) => Err("Transaction timed out".to_owned()),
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
        Request::Sign { step, items } => {
          return Halt::Sign { step, items };
        },
        Request::Collect { .. } => Response::Collected(Err("offline signing is not available in process".to_owned())),
      };
      self.engine.answer(response);
    }
  }

  /// The signatures for each item the last [`Halt::Sign`] asked for, in its
  /// order, or why there are none.
  pub fn answer(&mut self, signatures: Vec<Result<Vec<UserSig>, String>>) {
    let outcomes = signatures
      .into_iter()
      .map(|r| match r {
        Ok(sigs) => SignOutcome::Signed(sigs),
        Err(e) => SignOutcome::Failed(e),
      })
      .collect();
    self.engine.answer(Response::Signed(outcomes));
  }
}

/// The modules and interfaces `chain` of `network` holds, as lowering sees
/// them: `base` (what every development network has), then each other
/// module the chain lists, read back with `describe-module` and lowered in
/// its namespace once the modules it needs are here. A module whose
/// dependencies never arrive is left out.
///
/// # Errors
///
/// A chain the network does not have, or a read it refuses.
pub fn chain_modules(network: &mut Network, chain: ChainId, base: TargetModules) -> Result<TargetModules, String> {
  let mut host = base;
  let names = match &read(network, chain, "(list-modules)")? {
    PactResult::Success(PactValue::List(names)) => names
      .iter()
      .filter_map(|n| match n {
        PactValue::String(s) => Some(s.to_string()),
        _ => None,
      })
      .collect::<Vec<_>>(),
    PactResult::Success(v) => return Err(format!("list-modules gave {}", v.render_show())),
    PactResult::Failure(e) => return Err(e.message.clone()),
  };
  let mut pending = Vec::new();
  for name in names {
    let module = module_name(&name);
    if host.contains(&module) {
      continue;
    }
    let code = format!(
      "(describe-module {})",
      PactValue::String(name.as_str().into()).render_show()
    );
    if let Some(described) = ModuleDescription::from_result(&read(network, chain, &code)?)? {
      pending.push((module, described.code));
    }
  }
  while !pending.is_empty() {
    let before = pending.len();
    pending.retain(|(module, code)| {
      let analysis = analyze_in("target.pact", code, &host, module.namespace.as_ref());
      if analysis.external.iter().any(|(_, found)| !found) {
        return true;
      }
      for m in analysis.modules {
        host.insert(m.data);
      }
      false
    });
    if pending.len() == before {
      break;
    }
  }
  Ok(host)
}

fn module_name(name: &str) -> ModuleName {
  match name.rsplit_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(ns.into()))),
    None => ModuleName::new(name, None),
  }
}

/// A read through `/local`, signatures unchecked.
fn read(network: &mut Network, chain: ChainId, code: &str) -> Result<PactResult, String> {
  let command = network.command(chain, &Tx::exec(code)).map_err(|e| e.to_string())?;
  match network
    .local(
      chain,
      &command,
      LocalOptions {
        preflight: false,
        skip_signatures: true,
        rewind_depth: 0,
      },
    )
    .map_err(|e| e.to_string())?
  {
    LocalResult::Legacy(r) | LocalResult::Preflight(r) => Ok(r.result),
    LocalResult::MetadataFailure(errors) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
    LocalResult::Timeout => Err("Transaction timed out".to_owned()),
  }
}
