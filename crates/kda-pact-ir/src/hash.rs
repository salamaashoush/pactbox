//! Module and interface hashes: Blake2b-256 over the reference's CBOR
//! encoding of the lowered definition (`IR/ModuleHashing.hs`,
//! `Serialise/CBOR_V1.hs`).
//!
//! Spans, docs and source never enter the pre-image: every info field is
//! `null`, and the module's own hash and transaction hash are empty
//! ([`Locations::Erased`]).

use std::sync::Arc;

use kda_pact_crypto::blake2b_256;
use kda_pact_value::{CapToken, FullyQualifiedName, Hash, ModuleHash, ModuleName, Object, PactValue, TableValue};

use crate::cbor::{Locations, encode_interface, encode_module};
use crate::def::{CapMeta, Def, Governance, IfDef, Interface, ManagedMeta, Module, Step, TopLevel};
use crate::env::ModuleData;
use crate::term::{Body, ConstValue, Expr, Name, NameKind};

/// A module's references to its own members carry this hash until the
/// module is hashed.
#[must_use]
pub fn module_placeholder() -> ModuleHash {
  ModuleHash(Hash(Arc::from(&b"#placeholder"[..])))
}

/// An interface's placeholder, which lacks the module one's `#`.
#[must_use]
pub fn interface_placeholder() -> ModuleHash {
  ModuleHash(Hash(Arc::from(&b"placeholder"[..])))
}

fn digest(bytes: &[u8]) -> ModuleHash {
  ModuleHash(Hash(Arc::from(&blake2b_256(bytes)[..])))
}

/// The bytes a module's hash is taken over.
#[must_use]
pub fn module_preimage(m: &Module) -> Vec<u8> {
  encode_module(m, Locations::Erased)
}

/// The bytes an interface's hash is taken over.
#[must_use]
pub fn interface_preimage(i: &Interface) -> Vec<u8> {
  encode_interface(i, Locations::Erased)
}

/// `hashModulePure`: the module's hash, without replacing anything.
#[must_use]
pub fn module_hash(m: &Module) -> ModuleHash {
  digest(&module_preimage(m))
}

#[must_use]
pub fn interface_hash(i: &Interface) -> ModuleHash {
  digest(&interface_preimage(i))
}

/// `hashModuleAndReplace` without its gas charge: hashes the module and
/// pins every reference to the module itself to the new hash, wherever it
/// was resolved (including a stale hash of an earlier version). Pact 4
/// entity steps keep their hashes, as the reference's do.
pub fn hash_module(m: &mut Module) {
  let hash = module_hash(m);
  pin_module(m, &hash);
  m.hash = hash;
}

/// `hashInterfaceAndReplace` without its gas charge.
pub fn hash_interface(i: &mut Interface) {
  let hash = interface_hash(i);
  pin_interface(i, &hash);
  i.hash = hash;
}

/// The hash of a module or interface as stored after deployment, taken
/// again: its references to itself put back to the placeholder they held
/// when it was first hashed. A module Pact 5 deployed hashes to its own
/// hash; one Pact 4 stored carries Pact 4's hash, which this does not
/// reproduce.
#[must_use]
pub fn rehash(m: &ModuleData) -> ModuleHash {
  match m {
    ModuleData::Module(m) => {
      let mut m = Module::clone(m);
      pin_module(&mut m, &module_placeholder());
      module_hash(&m)
    },
    ModuleData::Interface(i) => {
      let mut i = Interface::clone(i);
      pin_interface(&mut i, &interface_placeholder());
      interface_hash(&i)
    },
  }
}

fn pin_module(m: &mut Module, hash: &ModuleHash) {
  let own = m.name.clone();
  if let Governance::Capability(f) = &mut m.governance {
    repin_fqn(f, &own, hash);
  }
  for def in &mut m.defs {
    match def {
      Def::Defun(d) => repin_body(&mut d.body, &own, hash),
      Def::Const(d) => repin_const(&mut d.value, &own, hash),
      Def::Cap(d) => {
        repin_body(&mut d.body, &own, hash);
        if let CapMeta::Managed(ManagedMeta::User { manager, .. }) = &mut d.meta {
          repin_fqn(manager, &own, hash);
        }
      },
      Def::Pact(d) => {
        for step in &mut d.steps {
          match step {
            Step::Plain(b) => repin_body(b, &own, hash),
            Step::WithRollback(b, r) => {
              repin_body(b, &own, hash);
              repin_body(r, &own, hash);
            },
            Step::LegacyEntity { .. } | Step::LegacyEntityWithRollback { .. } => {},
          }
        }
      },
      Def::Schema(_) | Def::Table(_) => {},
    }
  }
}

fn pin_interface(i: &mut Interface, hash: &ModuleHash) {
  let own = i.name.clone();
  for def in &mut i.defs {
    if let IfDef::Const(d) = def {
      repin_const(&mut d.value, &own, hash);
    }
  }
}

/// Hashes a lowered module or interface in place; terms and imports have
/// no hash.
pub fn hash_top_level(t: &mut TopLevel) {
  match t {
    TopLevel::Module(m) => hash_module(m),
    TopLevel::Interface(i) => hash_interface(i),
    TopLevel::Term(_) | TopLevel::Use(_) | TopLevel::ReplDefun(_) | TopLevel::ReplDefConst(_) => {},
  }
}

fn repin_fqn(f: &mut FullyQualifiedName, own: &ModuleName, hash: &ModuleHash) {
  if &f.module == own {
    f.hash = hash.clone();
  }
}

fn repin_body(b: &mut Body, own: &ModuleName, hash: &ModuleHash) {
  for e in b.exprs_mut() {
    if let Expr::Var(Name {
      kind: NameKind::TopLevel(m, h),
      ..
    }) = e
      && m == own
    {
      *h = hash.clone();
    }
  }
}

fn repin_const(c: &mut ConstValue, own: &ModuleName, hash: &ModuleHash) {
  match c {
    ConstValue::Term(b) => repin_body(b, own, hash),
    ConstValue::Value(v) => *v = repin_value(v, own, hash),
  }
}

fn repin_value(v: &PactValue, own: &ModuleName, hash: &ModuleHash) -> PactValue {
  match v {
    PactValue::List(items) => PactValue::List(items.iter().map(|x| repin_value(x, own, hash)).collect()),
    PactValue::Object(o) => PactValue::Object(Arc::new(Object::from_fields(
      o.iter().map(|(k, x)| (k.clone(), repin_value(x, own, hash))),
    ))),
    PactValue::CapToken(c) => {
      let mut name = c.name.clone();
      repin_fqn(&mut name, own, hash);
      PactValue::CapToken(Arc::new(CapToken {
        name,
        args: c.args.iter().map(|x| repin_value(x, own, hash)).collect(),
      }))
    },
    PactValue::Table(t) if &t.name.module == own => PactValue::Table(Arc::new(TableValue {
      name: t.name.clone(),
      hash: hash.clone(),
      schema: t.schema.clone(),
    })),
    _ => v.clone(),
  }
}
