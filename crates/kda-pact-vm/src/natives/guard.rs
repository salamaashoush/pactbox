//! Keysets and guards.

use std::sync::Arc;

use kda_pact_db::DefView;
use kda_pact_ir::Builtin;
use kda_pact_value::principal::Principal;
use kda_pact_value::{
  CapabilityGuard, DefPactGuard, Guard, KeySet, KeySetName, KeySetPredicate, ModuleGuard, PactValue as P, QualifiedName,
};

use super::{Cx, boolean, string};
use crate::env::Flag;
use crate::error::{EvalError, Result};
use crate::gas::{Comparison, Concat, GasArgs, HashOp, ObjOp, StrOp};
use crate::machine::len_int;
use crate::machine::{Machine, qualified};
use crate::value::Value::{self, Pact as V};

fn guard(g: Guard) -> Value {
  V(P::Guard(Arc::new(g)))
}

impl Machine {
  /// `readKeyset'`: a keyset from the message data, charging for each
  /// lookup it makes.
  pub(super) fn read_keyset_data(&mut self, cx: &Cx<'_>, key: &str) -> Result<Option<KeySet>> {
    let Some(v) = self.read_data(cx, key)? else {
      return Ok(None);
    };
    if let P::Object(o) = &v {
      let size = o.len();
      self.charge(cx.span, GasArgs::ObjOp(ObjOp::Lookup("keys", size)))?;
      self.charge(cx.span, GasArgs::ObjOp(ObjOp::Lookup("pred", size)))?;
      let keys_ok = matches!(o.get("keys"), Some(P::List(l)) if l.iter().all(|k| matches!(k, P::String(_))));
      let pred = match o.get("pred") {
        None => Some("keys-all".len()),
        Some(P::String(p)) => Some(p.chars().count()),
        Some(_) => None,
      };
      if let (true, Some(len)) = (keys_ok, pred) {
        self.charge(cx.span, GasArgs::StrOp(StrOp::Parse(len)))?;
      }
    }
    Ok(KeySet::from_data(&v))
  }

  /// pact-5 #33's `enforceKeysetPredicateValidity`: a built-in predicate,
  /// or a qualified name of a module's `defun`, loading the module (and
  /// failing as loading it fails). A bare name is no predicate here.
  fn defined_predicate(&mut self, cx: &Cx<'_>, p: &KeySetPredicate) -> Result<bool> {
    match p {
      KeySetPredicate::KeysAll | KeySetPredicate::KeysAny | KeySetPredicate::Keys2 => Ok(true),
      KeySetPredicate::CustomBare(_) => Ok(false),
      KeySetPredicate::Custom(qn) => {
        let (def, _) = self.module_member(cx.span, qn)?;
        Ok(matches!(def.view(), DefView::Defun(_)))
      },
    }
  }

  pub(super) fn parse_keyset_name(&self, cx: &Cx<'_>, s: &str) -> Result<KeySetName> {
    match KeySetName::parse(s) {
      Some(k) => Ok(k),
      None => self.fail(cx.span, EvalError::InvalidKeysetNameFormat(s.into())),
    }
  }
}

pub(super) fn read_keyset(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k))] = args else {
    return m.args_error(cx, args);
  };
  match m.read_keyset_data(cx, k)? {
    Some(ks) => {
      if m.flag(Flag::EnforceKeyFormats) && ks.invalid_key(m.slh_dsa()).is_some() {
        return m.fail(cx.span, EvalError::InvalidKeysetFormat(ks));
      }
      if m.flag(Flag::EnforcePredicatesFormats) && !m.defined_predicate(cx, &ks.predicate)? {
        return m.fail(cx.span, EvalError::InvalidKeysetFormat(ks));
      }
      Ok(guard(Guard::KeySet(ks)))
    },
    None => m.read_failure(cx),
  }
}

pub(super) fn enforce_guard(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Guard(g))] => {
      m.enforce_guard(cx.span, &cx.ctx, g)?;
      Ok(boolean(true))
    },
    [V(P::String(s))] => {
      m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
      let ksn = m.parse_keyset_name(cx, s)?;
      m.enforce_keyset_name(cx.span, &cx.ctx, &ksn)?;
      Ok(boolean(true))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn keyset_ref_guard(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  let ksn = m.parse_keyset_name(cx, s)?;
  match m.read_keyset_checked(cx, &ksn)? {
    Some(_) => Ok(guard(Guard::KeySetRef(ksn))),
    None => m.fail(cx.span, EvalError::NoSuchKeySet(ksn)),
  }
}

impl Machine {
  /// A keyset read; keyset reads are allowed in every purity.
  fn read_keyset_checked(&mut self, cx: &Cx<'_>, ksn: &KeySetName) -> Result<Option<KeySet>> {
    match self.db.read_keyset(ksn) {
      Ok(k) => Ok(k),
      Err(e) => self.fail(cx.span, EvalError::from(e)),
    }
  }
}

pub(super) fn define_keyset(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (name, ks) = match args {
    [V(P::String(n)), V(P::Guard(g))] if cx.b == Builtin::DefineKeySet => match &**g {
      Guard::KeySet(ks) => {
        m.top_level_only(cx)?;
        (n.clone(), ks.clone())
      },
      _ => return m.args_error(cx, args),
    },
    [V(P::String(n))] if cx.b == Builtin::DefineKeysetData => {
      m.top_level_only(cx)?;
      match m.read_keyset_data(cx, n)? {
        Some(ks) => (n.clone(), ks),
        None => return m.read_failure(cx),
      }
    },
    _ => return m.args_error(cx, args),
  };
  let ksn = m.parse_keyset_name(cx, &name)?;
  match m.read_keyset_checked(cx, &ksn)? {
    Some(old) => {
      m.with_magic_cap(cx.span, "DEFINE_KEYSET", &name, |m| {
        m.enforce_keyset(cx.span, &cx.ctx, &old)
      })?;
    },
    None if !m.flag(Flag::RequireKeysetNs) => {},
    None => {
      let Some(ns) = m.state.loaded.namespace.clone() else {
        return m.fail(cx.span, EvalError::CannotDefineKeysetOutsideNamespace);
      };
      if ksn.namespace.as_ref() != Some(&ns.name) {
        return m.fail(cx.span, EvalError::MismatchingKeysetNamespace(ns.name));
      }
      m.with_magic_cap(cx.span, "NAMESPACE", &ns.name.0, |m| {
        m.enforce_guard(cx.span, &cx.ctx, &ns.user)
      })?;
    },
  }
  let size = m.size_of(cx.span, |s| s.keyset(&ks))?;
  m.charge(cx.span, GasArgs::Write(size))?;
  m.check_write(cx.span, &cx.ctx)?;
  if let Err(e) = m.db.write_keyset(&ksn, ks) {
    return m.fail(cx.span, EvalError::from(e));
  }
  Ok(string("Keyset write success"))
}

pub(super) fn describe_keyset(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  let ksn = m.parse_keyset_name(cx, s)?;
  match m.read_keyset_checked(cx, &ksn)? {
    Some(ks) => Ok(guard(Guard::KeySet(ks))),
    None => m.fail(cx.span, EvalError::NoSuchKeySet(ksn)),
  }
}

pub(super) fn create_capability_guard(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::CapToken(t))] = args else {
    return m.args_error(cx, args);
  };
  let pact_id = if cx.b == Builtin::CreateCapabilityPactGuard {
    Some(m.defpact_id(cx.span)?)
  } else {
    None
  };
  Ok(guard(Guard::Capability(CapabilityGuard {
    name: qualified(&t.name),
    args: t.args.clone(),
    pact_id,
  })))
}

pub(super) fn create_module_guard(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(name))] = args else {
    return m.args_error(cx, args);
  };
  m.warn_deprecated(
    cx,
    "Module guards have been deprecated and will be removed in a future release, please switch to capability guards",
  );
  match m.calling_module() {
    Some(module) => Ok(guard(Guard::Module(ModuleGuard {
      module,
      name: name.clone(),
    }))),
    None => m.native_error(cx, "create-module-guard: must call within module"),
  }
}

pub(super) fn create_defpact_guard(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(name))] = args else {
    return m.args_error(cx, args);
  };
  m.warn_deprecated(
    cx,
    "Pact guards have been deprecated and will be removed in a future release, please switch to capability guards",
  );
  let pact_id = m.defpact_id(cx.span)?;
  Ok(guard(Guard::DefPact(DefPactGuard {
    pact_id,
    name: name.clone(),
  })))
}

impl Machine {
  fn warn_deprecated(&mut self, cx: &Cx<'_>, why: &str) {
    self.warn(cx.span, &format!("Using deprecated native {}: {why}", cx.b.name()));
  }

  /// `createPrincipalForGuard`'s charges.
  fn charge_principal(&mut self, cx: &Cx<'_>, g: &Guard) -> Result<()> {
    match g {
      Guard::KeySet(ks) => {
        let single = matches!(
          Principal::for_guard(g, self.slh_dsa()),
          Principal::Key(_) | Principal::SlhDsaKey(_)
        );
        if !single && let kda_pact_value::KeySetPredicate::Custom(QualifiedName { name, module }) = &ks.predicate {
          let len = name.chars().count()
            + module.name.chars().count()
            + module.namespace.as_ref().map_or(0, |n| n.0.chars().count());
          self.charge(cx.span, GasArgs::Constant(1_000))?;
          return self.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(len))));
        }
        self.charge(cx.span, GasArgs::Constant(1_000))
      },
      Guard::KeySetRef(_) | Guard::Module(_) | Guard::DefPact(_) => self.charge(cx.span, GasArgs::Constant(1_000)),
      Guard::User(_) | Guard::Capability(_) => {
        let size = self.size_of(cx.span, |s| s.guard(g))?;
        self.charge(cx.span, GasArgs::Hash(HashOp::Blake(size)))?;
        self.charge(cx.span, GasArgs::Constant(1_000))
      },
    }
  }
}

pub(super) fn create_principal(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Guard(g))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_principal(cx, g)?;
  Ok(string(Principal::for_guard(g, m.slh_dsa()).to_string()))
}

pub(super) fn is_principal(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  Ok(boolean(kda_pact_value::principal::is_principal(s, m.slh_dsa())))
}

pub(super) fn typeof_principal(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  Ok(string(kda_pact_value::principal::typeof_principal(s, m.slh_dsa())))
}

pub(super) fn validate_principal(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Guard(g)), V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_principal(cx, g)?;
  m.charge(cx.span, GasArgs::Comparison(Comparison::Text(s)))?;
  Ok(boolean(kda_pact_value::principal::validate_principal(
    g,
    s,
    m.slh_dsa(),
  )))
}
