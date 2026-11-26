//! Namespaces and module metadata.

use std::sync::Arc;

use kda_pact_db::{DefView, ExecutionMode, Namespace};
use kda_pact_ir::ModuleData;
use kda_pact_syntax::chars::{is_alpha_num, is_letter};
use kda_pact_value::{Field, ModuleName, NamespaceName, Object, PactValue as P, Text};

use super::{Cx, count, string};
use crate::env::{Flag, NamespacePolicy};
use crate::error::{EvalError, Result};
use crate::gas::GasArgs;
use crate::machine::Machine;
use crate::value::Value::{self, Pact as V};

impl Machine {
  fn read_namespace(&mut self, cx: &Cx<'_>, name: &str) -> Result<Option<Namespace>> {
    match self.db.read_namespace(&NamespaceName(name.into())) {
      Ok(n) => Ok(n),
      Err(e) => self.fail(cx.span, EvalError::from(e)),
    }
  }

  fn charge_namespace_read(&mut self, cx: &Cx<'_>, ns: &Namespace) -> Result<()> {
    let size = self.size_of(cx.span, |s| s.namespace(ns))?;
    self.charge(cx.span, GasArgs::Read(size))
  }

  /// `checkNonLocalAllowed`.
  fn local_only(&self, cx: &Cx<'_>) -> Result<()> {
    if self.env.mode == ExecutionMode::Transactional && self.flag(Flag::DisableHistoryInTransactionalMode) {
      return self.fail(cx.span, EvalError::OperationIsLocalOnly(cx.b.name()));
    }
    Ok(())
  }
}

pub(super) fn namespace(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(n))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  if n.is_empty() {
    m.state.loaded.namespace = None;
    return Ok(string("Namespace reset to root"));
  }
  m.charge_with(cx.span, || GasArgs::Read(count(n.chars().count())))?;
  match m.read_namespace(cx, n)? {
    Some(ns) => {
      m.charge_namespace_read(cx, &ns)?;
      m.state.loaded.namespace = Some(ns);
      Ok(string(format!("Namespace set to {n}")))
    },
    None => m.fail(cx.span, EvalError::NamespaceNotFound(n.clone())),
  }
}

/// A namespace name starts with a Latin-1 letter and continues with Latin-1
/// letters, digits or `%#+-_&$@<>=^?*!|/~`.
fn valid_namespace_name(n: &str) -> bool {
  let latin1 = |c: char| u32::from(c) < 0x100;
  let mut chars = n.chars();
  let Some(h) = chars.next() else { return false };
  latin1(h) && is_letter(h) && chars.all(|c| latin1(c) && (is_alpha_num(c) || "%#+-_&$@<>=^?*!|/~".contains(c)))
}

pub(super) fn define_namespace(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(n)), V(P::Guard(user)), V(P::Guard(admin))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  if !valid_namespace_name(n) {
    return m.native_error(cx, "invalid namespace format");
  }
  let ns = Namespace {
    name: NamespaceName(n.clone()),
    user: (**user).clone(),
    admin: (**admin).clone(),
  };
  m.charge_with(cx.span, || GasArgs::Read(count(n.chars().count())))?;
  let env = Machine::native_env(cx);
  match m.read_namespace(cx, n)? {
    Some(existing) => {
      m.charge_namespace_read(cx, &existing)?;
      m.with_magic_cap(cx.span, "DEFINE_NAMESPACE", n, |m| {
        m.enforce_guard(cx.span, &env, &existing.admin)
      })?;
    },
    None => {
      if let NamespacePolicy::Smart { manager, .. } = m.env.namespace_policy.clone() {
        let (def, fqn) = m.module_member(cx.span, &manager)?;
        if !matches!(def.view(), DefView::Defun(_)) {
          return m.native_error(cx, "Fatal error: namespace manager function is not a defun");
        }
        let admin_guard = V(P::Guard(admin.clone()));
        let r = m.call_defun(cx.span, def, fqn, &cx.ctx, vec![string(n.clone()), admin_guard])?;
        match r {
          V(P::Bool(true)) => {},
          V(P::Bool(false)) => return m.native_error(cx, "Namespace definition not permitted"),
          V(_) => return m.native_error(cx, "Namespace manager function returned an invalid value"),
          Value::Closure(_) => return m.fail(cx.span, EvalError::ExpectedPactValue),
        }
      }
    },
  }
  let size = m.size_of(cx.span, |s| s.namespace(&ns))?;
  m.charge(cx.span, GasArgs::Write(size))?;
  m.check_write(cx.span, &cx.ctx)?;
  if let Err(e) = m.db.write_namespace(ns) {
    return m.fail(cx.span, EvalError::from(e));
  }
  Ok(string(format!("Namespace defined: {n}")))
}

fn object(fields: Vec<(&str, P)>) -> Value {
  V(P::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  ))))
}

pub(super) fn describe_namespace(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(n))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::Read(count(n.chars().count())))?;
  match m.read_namespace(cx, n)? {
    Some(ns) => {
      m.charge_namespace_read(cx, &ns)?;
      Ok(object(vec![
        ("user-guard", P::Guard(Arc::new(ns.user))),
        ("admin-guard", P::Guard(Arc::new(ns.admin))),
        ("namespace-name", P::String(n.clone())),
      ]))
    },
    None => m.fail(cx.span, EvalError::NamespaceNotFound(n.clone())),
  }
}

pub(super) fn describe_module(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  let Some(name) = ModuleName::parse(s) else {
    return m.native_error(cx, "invalid module name format");
  };
  m.top_level_only(cx)?;
  m.local_only(cx)?;
  let Some(stored) = m.lookup_module_data(cx.span, &name)? else {
    return m.fail(cx.span, EvalError::ModuleDoesNotExist(name));
  };
  let source = match m.db.read_module_source(stored.name(), stored.hash()) {
    Ok(s) => s,
    Err(e) => return m.fail(cx.span, EvalError::from(e)),
  };
  let hash = |h: &kda_pact_value::ModuleHash| P::String(kda_pact_crypto::encode_base64url(&h.0.0).into());
  let tx_hash = |h: &kda_pact_value::Hash| P::String(kda_pact_crypto::encode_base64url(&h.0).into());
  Ok(match &stored.module {
    ModuleData::Module(md) => object(vec![
      ("name", P::String(md.name.to_string().into())),
      ("hash", hash(&md.hash)),
      ("tx_hash", tx_hash(&md.tx_hash)),
      ("code", P::String(source.unwrap_or_else(|| md.code.clone()))),
      (
        "interfaces",
        P::List(md.implements.iter().map(|i| P::String(i.to_string().into())).collect()),
      ),
    ]),
    ModuleData::Interface(i) => object(vec![
      ("name", P::String(i.name.to_string().into())),
      ("hash", hash(&i.hash)),
      ("tx_hash", tx_hash(&i.tx_hash)),
      ("code", P::String(source.unwrap_or_else(|| i.code.clone()))),
    ]),
  })
}

/// `static-redeploy`: writes a module back unchanged, with its dependencies
/// as stored. A Pact 4 module's source moves out of the module into the
/// sources table.
pub(super) fn static_redeploy(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  let Some(name) = ModuleName::parse(s) else {
    return m.native_error(cx, "invalid module name format");
  };
  let Some(stored) = m.lookup_module_data(cx.span, &name)? else {
    return m.fail(cx.span, EvalError::ModuleDoesNotExist(name));
  };
  let code = match &stored.module {
    ModuleData::Module(md) => md.code.clone(),
    ModuleData::Interface(i) => i.code.clone(),
  };
  if !code.is_empty() {
    let size = m.size_of(cx.span, |s| s.text(&code))?;
    m.charge(cx.span, GasArgs::Write(size))?;
    m.write_module_source(cx.span, &stored, &code)?;
  }
  m.write_module(cx.span, &stored)?;
  Ok(V(P::Unit))
}

pub(super) fn list_modules(m: &mut Machine, cx: &Cx<'_>, _args: &[Value]) -> Result<Value> {
  m.local_only(cx)?;
  m.check_write(cx.span, &cx.ctx)?;
  let names = match m.db.module_names() {
    Ok(n) => n,
    Err(e) => return m.fail(cx.span, EvalError::from(e)),
  };
  Ok(V(P::List(
    names.iter().map(|n| P::String(Text::from(n.to_string()))).collect(),
  )))
}

pub(super) fn acquire_module_admin(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::ModRef(r))] = args else {
    return m.args_error(cx, args);
  };
  let module = m.get_module(cx.span, &r.module)?;
  let env = Machine::native_env(cx);
  m.acquire_module_admin(cx.span, &env, &module)?;
  Ok(string(format!("Module admin for module {} acquired", r.module)))
}

#[cfg(test)]
mod tests {
  use super::valid_namespace_name;

  #[test]
  fn namespace_names() {
    assert!(valid_namespace_name("free"));
    assert!(valid_namespace_name("aé%#"));
    assert!(!valid_namespace_name(""));
    assert!(!valid_namespace_name("1a"));
    assert!(!valid_namespace_name("a b"));
  }
}
