//! Lowers Pact source into modules for the checker, standing in for the
//! machine: modules are kept as lowered, constants unevaluated, and no
//! governance or keyset is consulted. `(namespace ...)` with a literal sets
//! the namespace; any other top-level expression is skipped.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::def::DefKind;
use kda_pact_ir::{Interface, LowerEnv, LowerError, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_typecheck::ModuleSource;
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

#[derive(Default)]
pub(crate) struct Loader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  namespace: Option<NamespaceName>,
}

/// What loading one file produced.
#[derive(Debug)]
pub(crate) enum Loaded {
  Module(Arc<Module>),
  Interface(Arc<Interface>),
}

impl Loader {
  /// Lowers every module and interface of `text` in order, starting in
  /// `namespace`, which is also what a non-literal `(namespace ...)` form
  /// selects.
  pub(crate) fn load(&mut self, file: &str, text: &str, namespace: Option<&str>) -> Result<Vec<Loaded>, String> {
    self.namespace = namespace.map(|n| NamespaceName(n.into()));
    let parsed = parse(text, Entry::Program);
    if let Some(e) = parsed.consensus_error() {
      return Err(format!("syntax: {}", e.message(text, &parsed.tokens)));
    }
    let lines = LineIndex::new(text);
    let name = SourceName::new(file);
    let source = SourceText {
      name: &name,
      text,
      lines: &lines,
    };
    let mut out = Vec::new();
    for item in SourceFile::new(text, &parsed).items() {
      match item {
        Item::Expr(e) => {
          let form = e.syntax().text();
          if let Some(arg) = form.strip_prefix("(namespace") {
            let arg = arg.trim().trim_end_matches(')').trim();
            let literal = arg.trim_start_matches('\'').trim_matches('"');
            let ns = if arg.starts_with('\'') || arg.starts_with('"') {
              Some(literal.to_owned())
            } else {
              namespace.map(str::to_owned)
            };
            self.namespace = ns.map(|n| NamespaceName(n.into()));
          }
        },
        Item::Module(_) | Item::Interface(_) | Item::Use(_) => {
          let lowered = lower(item, source, self).map_err(|e| format!("lowering: {e}"))?;
          match lowered.top_level {
            TopLevel::Module(m) => {
              let m = Arc::new(m);
              for def in &m.defs {
                self.top.insert(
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
              self.modules.insert(m.name.clone(), ModuleData::Module(m.clone()));
              out.push(Loaded::Module(m));
            },
            TopLevel::Interface(i) => {
              let i = Arc::new(i);
              self.modules.insert(i.name.clone(), ModuleData::Interface(i.clone()));
              out.push(Loaded::Interface(i));
            },
            _ => {},
          }
        },
        Item::Defun(_) | Item::Defconst(_) => {},
      }
    }
    Ok(out)
  }
}

impl LowerEnv for Loader {
  type Error = LowerError;

  fn namespace(&self) -> Option<NamespaceName> {
    self.namespace.clone()
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[0_u8; 32][..]))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top.insert(name, (fqn, kind));
  }
}

impl ModuleSource for Loader {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}
