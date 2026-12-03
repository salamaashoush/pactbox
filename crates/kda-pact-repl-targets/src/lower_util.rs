//! Shared helpers for parsing and lowering `.pact` sources inside target
//! runtimes against a live [`Machine`]'s database and virtual `zk` stdlib.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{
  DefKind, Interface, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel,
  lower_with,
};
use kda_pact_num::Integer;
use kda_pact_repl::{TargetErrorKind, TargetRuntimeError};

pub(crate) fn int_from_u64(n: u64) -> Integer {
  i64::try_from(n).map_or_else(
    |_| Integer::parse(&n.to_string()).unwrap_or(Integer::ZERO),
    Integer::from,
  )
}

pub(crate) fn int_from_usize(n: usize) -> Integer {
  int_from_u64(u64::try_from(n).unwrap_or(u64::MAX))
}

pub(crate) fn int_from_i128(n: i128) -> Integer {
  i64::try_from(n).map_or_else(
    |_| Integer::parse(&n.to_string()).unwrap_or(Integer::ZERO),
    Integer::from,
  )
}
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{LineIndex, Parse};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};
use kda_pact_vm::Machine;

/// Result of lowering all modules and interfaces from a parsed `.pact` file.
pub(crate) struct LoweredPactFile {
  pub(crate) modules: Vec<Arc<Module>>,
  pub(crate) interfaces: Vec<Arc<Interface>>,
}

struct MachineLowerEnv<'m> {
  machine: &'m mut Machine,
  local_modules: BTreeMap<ModuleName, ModuleData>,
  top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  namespace: Option<NamespaceName>,
}

impl<'m> MachineLowerEnv<'m> {
  fn new(machine: &'m mut Machine, extra_interfaces: &BTreeMap<ModuleName, Arc<Interface>>) -> Self {
    let namespace = machine.state().loaded.namespace.as_ref().map(|ns| ns.name.clone());
    let mut local_modules = BTreeMap::new();
    for (name, iface) in extra_interfaces {
      local_modules.insert(name.clone(), ModuleData::Interface(Arc::clone(iface)));
    }
    Self {
      machine,
      local_modules,
      top_level: BTreeMap::new(),
      namespace,
    }
  }
}

impl LowerEnv for MachineLowerEnv<'_> {
  type Error = LowerError;

  fn namespace(&self) -> Option<NamespaceName> {
    self.namespace.clone()
  }

  fn tx_hash(&self) -> Hash {
    self.machine.tx_env().hash.clone()
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    if let Some(m) = self.local_modules.get(name) {
      return Ok(Some(m.clone()));
    }
    if let Some(stored) = self.machine.state().loaded.modules.get(name) {
      return Ok(Some(stored.module.clone()));
    }
    if let Ok(Some((stored, _))) = self.machine.db_mut().read_module(name) {
      return Ok(Some(stored.module.clone()));
    }
    if name.namespace.is_none()
      && name.name.as_ref() == "zk"
      && let Some(zk_mod) = kda_pact_repl::check::zk_stdlib_ir_module()
    {
      return Ok(Some(ModuleData::Module(zk_mod)));
    }
    Ok(None)
  }

  fn lookup_module(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>, LowerError> {
    self.lookup_module_data(name, span)
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self
      .top_level
      .get(name)
      .cloned()
      .or_else(|| self.machine.state().loaded.top_level.get(name).cloned())
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top_level.insert(name, (fqn, kind));
  }
}

/// Lowers every `(interface ...)` and `(module ...)` in `parsed` under
/// `lower_opts`, resolving imports against `machine`'s DB, `extra_interfaces`,
/// and the virtual `zk` standard library module.
pub(crate) fn lower_pact_file(
  machine: &mut Machine,
  path: &str,
  source: &str,
  parsed: &Parse,
  lower_opts: LowerOptions,
  extra_interfaces: &BTreeMap<ModuleName, Arc<Interface>>,
) -> Result<LoweredPactFile, TargetRuntimeError> {
  if let Some(err) = parsed.consensus_error() {
    return Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("{path}: syntax error: {}", err.message(source, &parsed.tokens)),
    ));
  }
  let lines = LineIndex::new(source);
  let source_name = SourceName::new(path);
  let src_text = SourceText {
    name: &source_name,
    text: source,
    lines: &lines,
  };
  let mut env = MachineLowerEnv::new(machine, extra_interfaces);
  let mut modules = Vec::new();
  let mut interfaces = Vec::new();

  for item in SourceFile::new(source, parsed).items() {
    match item {
      Item::Expr(expr) => {
        if let Some(ns) = extract_namespace_literal(expr) {
          env.namespace = Some(NamespaceName(ns.into()));
        }
      },
      Item::Interface(_) | Item::Module(_) | Item::Use(_) => {
        let lowered = lower_with(item, src_text, &mut env, lower_opts).map_err(|err| {
          TargetRuntimeError::new(TargetErrorKind::Execution, format!("{path}: lowering error: {err}"))
        })?;
        match lowered.top_level {
          TopLevel::Module(m) => {
            let m = Arc::new(m);
            for def in &m.defs {
              env.top_level.insert(
                Text::from(def.name()),
                (
                  FullyQualifiedName {
                    module: m.name.clone(),
                    name: Text::from(def.name()),
                    hash: m.hash.clone(),
                  },
                  def.kind(),
                ),
              );
            }
            env
              .local_modules
              .insert(m.name.clone(), ModuleData::Module(Arc::clone(&m)));
            modules.push(m);
          },
          TopLevel::Interface(i) => {
            let i = Arc::new(i);
            env
              .local_modules
              .insert(i.name.clone(), ModuleData::Interface(Arc::clone(&i)));
            interfaces.push(i);
          },
          _ => {},
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {},
    }
  }

  Ok(LoweredPactFile { modules, interfaces })
}

fn extract_namespace_literal(expr: kda_pact_syntax::ast::Expr<'_>) -> Option<String> {
  use kda_pact_syntax::ast::{Expr, NameParts};
  let Expr::App(app) = expr else {
    return None;
  };
  let Some(Expr::Var(head)) = app.head() else {
    return None;
  };
  if !matches!(head.parts(), Some(NameParts::Bare(t)) if t.text() == "namespace") {
    return None;
  }
  let Some(Expr::String(s)) = app.args().next() else {
    return None;
  };
  let raw = s.syntax().text();
  if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
    Some(raw[1..raw.len() - 1].to_owned())
  } else {
    raw.strip_prefix('\'').map(str::to_owned)
  }
}
