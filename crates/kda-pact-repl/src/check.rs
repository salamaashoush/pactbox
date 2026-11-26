//! Static checks of a source without running it: every syntax error, every
//! shadowed native, and each module and interface lowered and type
//! checked.
//!
//! Nothing is evaluated, so a module is checked against what the source
//! itself defines: the modules and interfaces before it, those of files it
//! `load`s by a literal path, and the namespace a literal `(namespace ...)`
//! selects. A module that needs anything else, such as a module deployed
//! by code the check cannot follow, is reported as not checked rather than
//! as wrong.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::{
  DefKind, Flags, HostApply, HostNativeId, LowerEnv, LowerError, LowerErrorKind, ModuleData, Span, TopLevel, lower,
};
use kda_pact_syntax::ast::{Expr, Item, NameParts, SourceFile, SyntaxToken};
use kda_pact_syntax::parse;
use kda_pact_typecheck::{Checker, ModuleSource};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::host::resolve;
use crate::natives::ReplNative;
use crate::render;
use crate::shadow;
use crate::source::Source;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
  Error,
  /// Something the check could not decide.
  Warning,
}

impl Severity {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Error => "error",
      Self::Warning => "warning",
    }
  }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
  pub span: Span,
  pub severity: Severity,
  pub message: String,
}

/// The state lowering sees: what the checked sources have defined so far.
#[derive(Default)]
struct Env {
  modules: BTreeMap<ModuleName, ModuleData>,
  top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  namespace: Option<NamespaceName>,
  /// REPL natives resolve: in a script, outside module code unless
  /// `(env-enable-repl-natives true)` came before.
  repl_natives: bool,
  natives_in_modules: bool,
}

impl LowerEnv for Env {
  type Error = LowerError;

  fn flags(&self) -> Flags {
    Flags::default()
  }

  fn namespace(&self) -> Option<NamespaceName> {
    self.namespace.clone()
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[][..]))
  }

  fn host_native(&self, name: &str) -> Option<HostNativeId> {
    if self.repl_natives {
      ReplNative::by_name(name).map(ReplNative::id)
    } else {
      None
    }
  }

  fn host_apply(&self, native: HostNativeId, argc: usize) -> Option<HostApply> {
    ReplNative::from_id(native).map(|n| n.application(argc))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top_level.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top_level.insert(name, (fqn, kind));
  }
}

impl ModuleSource for Env {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}

/// Every diagnostic of the file `name` with text `text`, a program if it is
/// a `.pact` file and a REPL script otherwise, in source order.
#[must_use]
pub fn check(name: &str, text: &str) -> Vec<Diagnostic> {
  let mut out = Vec::new();
  let mut env = Env::default();
  run(&Source::new(name, text), &mut env, Some(&mut out), &mut Vec::new());
  out.sort_by_key(|d| (d.span.start.line, d.span.start.col));
  out
}

/// Checks `src` against `env`, reporting into `out` when it is the file
/// being checked and only collecting definitions when it is one it loads.
/// `loading` holds the files being loaded, so a load cycle stops.
fn run(src: &Rc<Source>, env: &mut Env, mut out: Option<&mut Vec<Diagnostic>>, loading: &mut Vec<String>) {
  let parsed = parse(&src.text, src.entry());
  if !parsed.errors.is_empty() {
    if let Some(out) = out {
      let end = u32::try_from(src.text.trim_end().len()).unwrap_or(u32::MAX);
      let mut seen: Vec<Span> = Vec::new();
      for e in &parsed.errors {
        let error = render::syntax_error(src, &parsed, e, end);
        if seen.contains(&error.span) {
          continue;
        }
        seen.push(error.span.clone());
        out.push(Diagnostic {
          span: error.span.clone(),
          severity: Severity::Error,
          message: error.to_string(),
        });
      }
    }
    return;
  }
  let script = !src.is_pact();
  let items: Vec<Item<'_>> = SourceFile::new(&src.text, &parsed).items().collect();
  for &item in &items {
    if let Some(out) = out.as_deref_mut() {
      for s in shadow::shadows(item, src.source_text(), script) {
        out.push(Diagnostic {
          message: s.notice(),
          span: s.span,
          severity: Severity::Error,
        });
      }
    }
    match item {
      Item::Module(_) | Item::Interface(_) => {
        env.repl_natives = script && env.natives_in_modules;
        let lowered = lower(item, src.source_text(), env);
        if let Some(out) = out.as_deref_mut() {
          match &lowered {
            Ok(l) => typecheck(&l.top_level, env, out),
            Err(e) => out.push(lowering_failure(e, env)),
          }
        }
        if let Ok(l) = lowered {
          define(l.top_level, env);
        }
      },
      Item::Use(_) => {
        env.repl_natives = script;
        let _ = lower(item, src.source_text(), env);
      },
      Item::Expr(e) => directive(e, src, env, loading),
      Item::Defun(_) | Item::Defconst(_) => {},
    }
  }
}

fn define(top_level: TopLevel, env: &mut Env) {
  let data = match top_level {
    TopLevel::Module(m) => ModuleData::Module(Arc::new(m)),
    TopLevel::Interface(i) => ModuleData::Interface(Arc::new(i)),
    _ => return,
  };
  env.modules.insert(data.name().clone(), data);
}

fn typecheck(lowered: &TopLevel, env: &Env, out: &mut Vec<Diagnostic>) {
  let report = match lowered {
    TopLevel::Module(m) => Checker::new(env).check_module(&Arc::new(m.clone())),
    TopLevel::Interface(i) => Checker::new(env).check_interface(i),
    _ => return,
  };
  out.extend(report.diagnostics.into_iter().map(|d| Diagnostic {
    span: d.span,
    severity: Severity::Error,
    message: d.message,
  }));
}

/// A module or interface the check has not seen may exist when the script
/// runs, and a module's hash is only known once its constants are
/// evaluated, so neither is an error here.
fn lowering_failure(e: &LowerError, env: &Env) -> Diagnostic {
  use LowerErrorKind as K;
  let reason = match &e.kind {
    K::NoSuchModule(_) | K::NoSuchInterface(_) | K::ModuleDoesNotExist(_) => {
      Some("it is not defined by this file or a file it loads")
    },
    K::NoSuchModuleMember(m, _) if !env.modules.contains_key(m) => {
      Some("the module is not defined by this file or a file it loads")
    },
    K::InvalidImportModuleHash(..) => Some("module hashes are only known when the code runs"),
    _ => None,
  };
  if let Some(reason) = reason {
    Diagnostic {
      span: e.span.clone(),
      severity: Severity::Warning,
      message: format!("not checked: {e}; {reason}"),
    }
  } else {
    Diagnostic {
      span: e.span.clone(),
      severity: Severity::Error,
      message: e.to_string(),
    }
  }
}

/// The top-level forms that change what later forms are lowered against:
/// `(load "file")`, `(load "file" reset)`, `(namespace 'ns)` and
/// `(env-enable-repl-natives b)` with literal arguments.
fn directive(e: Expr<'_>, src: &Rc<Source>, env: &mut Env, loading: &mut Vec<String>) {
  let Expr::App(app) = e else { return };
  let Some(Expr::Var(head)) = app.head() else { return };
  let Some(NameParts::Bare(head)) = head.parts() else {
    return;
  };
  let args: Vec<Expr<'_>> = app.args().collect();
  match (head.text(), args.as_slice()) {
    ("namespace", [Expr::String(ns)]) => {
      if let Some(ns) = ns.token().and_then(SyntaxToken::string_value) {
        env.namespace = (!ns.is_empty()).then(|| NamespaceName(ns.into()));
      }
    },
    ("env-enable-repl-natives", [Expr::Bool(b)]) => env.natives_in_modules = b.value(),
    ("load", [Expr::String(path), after @ ..]) if src.entry() == kda_pact_syntax::Entry::Repl => {
      let Some(path) = path.token().and_then(SyntaxToken::string_value) else {
        return;
      };
      let reset = matches!(after, [Expr::Bool(b)] if b.value());
      let resolved = resolve(src.name.as_str(), &path);
      if loading.contains(&resolved) {
        return;
      }
      let Ok(text) = std::fs::read_to_string(&resolved) else {
        return;
      };
      if reset {
        *env = Env::default();
      }
      let namespace = env.namespace.clone();
      loading.push(resolved.clone());
      run(&Source::new(&resolved, text), env, None, loading);
      loading.pop();
      env.namespace = namespace;
    },
    _ => {},
  }
}
