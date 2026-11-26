//! The reference's `JSONRoundtripTests`: what the JSON codecs write they
//! read back, as far as we decode what we encode. Values come back equal
//! as the reference compares them, decimals by their number (its JSON
//! writes a decimal normalised, as aeson writes a `Scientific`).
//!
//! Names, keysets, guards, capability tokens, types and table values travel
//! inside Pact values; signers, capabilities and public metadata inside a
//! command payload; events, defpact states, on-chain errors and their
//! locations inside a command result. The reference also round-trips
//! `PublicData`, `SpanInfo` and a namespace through stable JSON; we have no
//! decoder for the first two and no encoder for the third (Pact 5 stores
//! namespaces as CBOR), so they have no case here.

use std::sync::Arc;

use kda_pact_api::{
  CommandResult, ErrorInfo, ExecMsg, OnChainError, PactEvent, PactResult, PactRpc, Payload, PublicMeta, RequestKey,
  Scheme, SigCapability, Signer,
};
use kda_pact_db::{DefPactContinuation, DefPactExec, NestedDefPactExec, Yield};
use kda_pact_num::Integer;
use kda_pact_value::{CapToken, CapabilityGuard, Guard, KeySet, Object, PactValue, UserGuard};

use crate::generate::Gen;
use crate::run;

/// `v` with every decimal in it normalised.
fn norm(v: &PactValue) -> PactValue {
  match v {
    PactValue::Decimal(d) => PactValue::Decimal(d.normalize()),
    PactValue::List(items) => PactValue::List(items.iter().map(norm).collect()),
    PactValue::Object(o) => PactValue::Object(Arc::new(norm_object(o))),
    PactValue::Guard(g) => PactValue::Guard(Arc::new(match &**g {
      Guard::User(u) => Guard::User(UserGuard {
        function: u.function.clone(),
        args: norms(&u.args),
      }),
      Guard::Capability(c) => Guard::Capability(CapabilityGuard {
        name: c.name.clone(),
        args: norms(&c.args),
        pact_id: c.pact_id.clone(),
      }),
      other => other.clone(),
    })),
    PactValue::CapToken(c) => PactValue::CapToken(Arc::new(CapToken {
      name: c.name.clone(),
      args: norms(&c.args),
    })),
    other => other.clone(),
  }
}

fn norms(vs: &[PactValue]) -> Vec<PactValue> {
  vs.iter().map(norm).collect()
}

fn norm_object(o: &Object) -> Object {
  Object::from_fields(o.iter().map(|(k, v)| (k.clone(), norm(v))))
}

fn same<T: std::fmt::Debug>(name: &str, back: &T, expected: &T) {
  assert_eq!(format!("{back:?}"), format!("{expected:?}"), "{name}");
}

#[test]
fn pact_values() {
  run("PactValue", |g| {
    let v = g.pact_value();
    let json = v.to_stable_json();
    let back = PactValue::from_stable_json(&json).unwrap_or_else(|| panic!("{json} does not decode"));
    same(&json, &norm(&back), &norm(&v));
  });
  run("RowData", |g| {
    let row = PactValue::Object(Arc::new(g.object(0, 4)));
    let json = row.to_stable_json();
    let back = PactValue::from_stable_json(&json).unwrap_or_else(|| panic!("{json} does not decode"));
    same(&json, &norm(&back), &norm(&row));
  });
  run("TableValue", |g| {
    let v = PactValue::Table(Arc::new(g.table_value()));
    let json = v.to_stable_json();
    same(&json, &PactValue::from_stable_json(&json).unwrap(), &v);
  });
}

#[test]
fn keysets() {
  run("KeySet", |g| {
    let ks = g.keyset();
    let json = PactValue::Guard(Arc::new(Guard::KeySet(ks.clone()))).to_stable_json();
    assert_eq!(KeySet::from_stable_json(&json), Some(ks), "{json}");
  });
}

fn sig_capability(g: &mut Gen) -> SigCapability {
  SigCapability {
    name: g.qualified_name(),
    args: g.list(0, 10, Gen::pact_value),
  }
}

/// `signerGen`: a 64-character key and address.
fn signer(g: &mut Gen) -> Signer {
  let address = |g: &mut Gen| -> String { (0..64).map(|_| g.alphanumeric()).collect() };
  let scheme = g.maybe(|g| if g.bool() { Scheme::Ed25519 } else { Scheme::WebAuthn });
  let pub_key = address(g);
  Signer {
    scheme,
    pub_key,
    address: g.maybe(address),
    clist: g.list(0, 10, sig_capability),
  }
}

fn norm_signer(s: &Signer) -> Signer {
  Signer {
    clist: s
      .clist
      .iter()
      .map(|c| SigCapability {
        name: c.name.clone(),
        args: norms(&c.args),
      })
      .collect(),
    ..s.clone()
  }
}

/// `publicMetaGen`.
fn public_meta(g: &mut Gen) -> PublicMeta {
  PublicMeta {
    chain_id: g.ident().to_string(),
    sender: g.ident().to_string(),
    gas_limit: g.u64(),
    gas_price: g.decimal(),
    ttl: Integer::from(g.u64_in(1, 100).cast_signed()),
    creation_time: Integer::from(g.u64_in(1, 100).cast_signed()),
  }
}

#[test]
fn payloads_with_signers_and_public_meta() {
  run("Signer", |g| {
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: g.ident().to_string(),
        data: PactValue::Unit,
      }),
      nonce: g.ident().to_string(),
      meta: public_meta(g),
      signers: g.list(0, 4, signer),
      verifiers: None,
      network_id: g.maybe(|g| g.ident().to_string()),
    };
    let json = payload.to_json();
    let back = Payload::from_json(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
    same(
      &json,
      &back.signers.iter().map(norm_signer).collect::<Vec<_>>(),
      &payload.signers.iter().map(norm_signer).collect::<Vec<_>>(),
    );
    assert_eq!(
      back.meta.gas_price.normalize(),
      payload.meta.gas_price.normalize(),
      "{json}"
    );
    same(
      &json,
      &PublicMeta {
        gas_price: back.meta.gas_price.normalize(),
        ..back.meta.clone()
      },
      &PublicMeta {
        gas_price: payload.meta.gas_price.normalize(),
        ..payload.meta.clone()
      },
    );
    assert_eq!(back.network_id, payload.network_id);
  });
}

fn norm_yield(y: &Yield) -> Yield {
  Yield {
    data: Arc::new(norm_object(&y.data)),
    ..y.clone()
  }
}

fn norm_continuation(c: &DefPactContinuation) -> DefPactContinuation {
  DefPactContinuation {
    name: c.name.clone(),
    args: norms(&c.args),
  }
}

fn norm_nested(e: &NestedDefPactExec) -> NestedDefPactExec {
  NestedDefPactExec {
    yield_: e.yield_.as_ref().map(norm_yield),
    continuation: norm_continuation(&e.continuation),
    nested: e.nested.iter().map(|(k, v)| (k.clone(), norm_nested(v))).collect(),
    ..e.clone()
  }
}

fn norm_exec(e: &DefPactExec) -> DefPactExec {
  DefPactExec {
    yield_: e.yield_.as_ref().map(norm_yield),
    continuation: norm_continuation(&e.continuation),
    nested: e.nested.iter().map(|(k, v)| (k.clone(), norm_nested(v))).collect(),
    ..e.clone()
  }
}

fn norm_result(r: &CommandResult) -> CommandResult {
  CommandResult {
    result: match &r.result {
      PactResult::Success(v) => PactResult::Success(norm(v)),
      PactResult::Failure(e) => PactResult::Failure(e.clone()),
    },
    continuation: r.continuation.as_ref().map(norm_exec),
    events: r
      .events
      .iter()
      .map(|e| PactEvent {
        params: norms(&e.params),
        ..e.clone()
      })
      .collect(),
    ..r.clone()
  }
}

/// `pactEventGen`.
fn event(g: &mut Gen) -> PactEvent {
  let name = g.ident().to_string();
  let params = g.list(0, 5, Gen::pact_value);
  PactEvent {
    name,
    params,
    module: g.module_name(),
    module_hash: g.module_hash(),
  }
}

/// `pactOnChainErrorGen`: an error type and message, and a location in a
/// function or at the top level.
fn on_chain_error(g: &mut Gen) -> OnChainError {
  OnChainError {
    error_type: g.ident().to_string(),
    message: g.ident().to_string(),
    info: ErrorInfo {
      origin: g.maybe(Gen::fully_qualified_name),
      line: g.u64_in(0, u64::from(u32::MAX)),
    },
  }
}

#[test]
fn command_results_with_events_errors_and_defpacts() {
  run("PactOnChainError", |g| {
    let req_key = RequestKey::from_bytes(kda_pact_crypto::blake2b_256(g.ident().as_bytes()).to_vec());
    let result = if g.bool() {
      PactResult::Success(g.pact_value())
    } else {
      PactResult::Failure(on_chain_error(g))
    };
    let r = CommandResult {
      req_key,
      tx_id: g.maybe(Gen::u64),
      result,
      gas: g.u64(),
      logs: g.maybe(|g| kda_pact_crypto::PactHash::of(g.ident().as_bytes())),
      continuation: g.maybe(Gen::defpact_exec),
      meta_data: None,
      events: g.list(0, 4, event),
    };
    let json = r.to_json();
    let back = CommandResult::from_json(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
    same(&json, &norm_result(&back), &norm_result(&r));
  });
}
