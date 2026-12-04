//! Lowering from the syntax tree to the IR, with the reference desugarer's
//! observable behaviour: its rewrites, lookup order, de Bruijn indices,
//! definition order, and which error it reports first.
//!
//! A form is desugared whole before any name in it is resolved, so a
//! syntax-level error anywhere in a module beats every resolution error.
//! Nothing is evaluated: constants stay terms for the VM to evaluate before
//! the module is hashed.

mod desugar;
mod models;
mod resolve;
pub(crate) mod scc;
mod sugar;

use std::collections::BTreeSet;

use kda_pact_syntax::LineIndex;
use kda_pact_syntax::ast::Item;
use kda_pact_value::{FullyQualifiedName, Hash, KeySetName, ModuleHash, ModuleName, QualifiedName, Text};

use std::cell::RefCell;

use self::desugar::{Desugarer, SDef, SDefKind, SGov, SInterface, SModule};
pub use self::models::{program_models, source_models};
use self::resolve::{Current, Resolver, check_implements};
use self::scc::{Component, Deps, components};
use crate::bind::Rebound;
use crate::def::{DefKind, Governance, Interface, Module, TopLevel};
use crate::env::LowerEnv;
use crate::error::{LowerError, LowerErrorKind as K};
use crate::extended::ModuleExtended;
use crate::hash::{interface_placeholder, module_placeholder};
use crate::term::{SourceName, Span};

/// A lowered top-level form and the modules it depends on.
#[derive(Debug)]
pub struct Lowered {
  pub top_level: TopLevel,
  /// Other modules whose members the form refers to.
  pub deps: BTreeSet<ModuleName>,
  /// The sites the environment's binding changed, in source order.
  pub rebound: Vec<Rebound>,
  /// The extended types a top-level term, `defun` or `defconst` carried;
  /// a module or interface keeps its own in its `extended`.
  pub extended: ModuleExtended,
}

/// The module REPL top-level definitions belong to.
#[must_use]
pub fn repl_module() -> (ModuleName, ModuleHash) {
  (
    ModuleName::new("#repl", None),
    ModuleHash(Hash(std::sync::Arc::from(&b"#repl"[..]))),
  )
}

/// The text a form is lowered from and the name its spans carry.
#[derive(Clone, Copy, Debug)]
pub struct SourceText<'a> {
  pub name: &'a SourceName,
  pub text: &'a str,
  /// Indexes `text`.
  pub lines: &'a LineIndex,
}

impl SourceText<'_> {
  /// The span of the byte range `start..end` of the text.
  #[must_use]
  pub fn span(&self, start: u32, end: u32) -> Span {
    Span {
      source: self.name.clone(),
      start: self.lines.line_col(self.text, start),
      end: self.lines.line_col(self.text, end.max(start)),
    }
  }
}

/// Options that control lowering behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LowerOptions {
  /// Permit self- and mutually-recursive `defun` definitions within a
  /// module. Non-`defun` cycles (`defconst`, `defschema`, `deftable`,
  /// `defcap`, `defpact`) remain rejected.
  pub allow_recursion: bool,
  /// Permit opt-in extended types (`u8`..`u128`, `field`, `bytes32`,
  /// `(vec N T)`, `(maybe T)`, `(either A B)`, etc.).
  pub extended_types: bool,
  /// Permit opt-in Pact syntax sugars (`defcircuit`, `definit`, `defledger`,
  /// `defenum`, `match`, `when`, `unless`, `->`, `->>`, punned objects,
  /// `maybe`/`either` constructors, `ledger.*` calls).
  pub syntax_sugars: bool,
}

impl LowerOptions {
  #[must_use]
  pub const fn extended() -> Self {
    Self {
      allow_recursion: false,
      extended_types: true,
      syntax_sugars: true,
    }
  }

  /// The parser options that accept the syntax these options lower.
  #[must_use]
  pub const fn parse_options(self) -> kda_pact_syntax::ParseOptions {
    kda_pact_syntax::ParseOptions {
      extended_types: self.extended_types,
      syntax_sugars: self.syntax_sugars,
    }
  }
}

/// Lowers one top-level form of `source`, which must have parsed without
/// errors. A module's or interface's `code` is left empty.
///
/// # Errors
///
/// The reference's desugar and resolution errors, or whatever the
/// environment fails with while loading modules.
pub fn lower<E: LowerEnv>(item: Item<'_>, source: SourceText<'_>, env: &mut E) -> Result<Lowered, E::Error> {
  lower_with(item, source, env, LowerOptions::default())
}

/// Lowers one top-level form of `source` under explicit [`LowerOptions`].
/// A module's or interface's `code` is left empty.
///
/// # Errors
///
/// The reference's desugar and resolution errors, or whatever the
/// environment fails with while loading modules.
pub fn lower_with<E: LowerEnv>(
  item: Item<'_>,
  source: SourceText<'_>,
  env: &mut E,
  options: LowerOptions,
) -> Result<Lowered, E::Error> {
  let flags = env.flags();
  let host = |name: &str| env.host_native(name);
  let host_apply = |native, argc| env.host_apply(native, argc);
  let d = Desugarer {
    source,
    flags,
    options,
    host: &host,
    host_apply: &host_apply,
    binding: env.binding(),
    rebound: RefCell::default(),
    ctx: RefCell::default(),
  };
  // The desugar phase only reads the environment; resolution needs it
  // mutably, so each arm desugars fully before resolving.
  let mut lowered = match item {
    Item::Module(m) => {
      let sm = d.module(m)?;
      let sites = d.rebound.take();
      with_sites(lower_module(sm, env, options)?, sites)
    },
    Item::Interface(i) => {
      let si = d.interface(i)?;
      let sites = d.rebound.take();
      with_sites(lower_interface(si, env)?, sites)
    },
    Item::Use(u) => {
      let si = d.import(u)?;
      let sites = d.rebound.take();
      let mut r = Resolver::new(env);
      r.import(&si.import, &si.span)?;
      with_sites(
        Lowered {
          top_level: TopLevel::Use(si.import),
          deps: r.deps,
          rebound: r.rebound,
          extended: ModuleExtended::default(),
        },
        sites,
      )
    },
    Item::Expr(e) => {
      let node = d.expr(e)?;
      let sites = d.rebound.take();
      let extended = d.ctx.take().extended;
      let mut r = Resolver::new(env);
      let body = r.top_term(&node)?;
      with_sites(
        Lowered {
          top_level: TopLevel::Term(body),
          deps: r.deps,
          rebound: r.rebound,
          extended,
        },
        sites,
      )
    },
    Item::Defun(f) => {
      let sd = d.defun(f)?;
      let sites = d.rebound.take();
      let extended = d.ctx.take().extended;
      with_sites(lower_repl_def(&sd, env, extended)?, sites)
    },
    Item::Defconst(c) => {
      let sd = d.defconst(c)?;
      let sites = d.rebound.take();
      let extended = d.ctx.take().extended;
      with_sites(lower_repl_def(&sd, env, extended)?, sites)
    },
  };
  lowered.rebound.sort();
  lowered.rebound.dedup();
  Ok(lowered)
}

fn with_sites(mut lowered: Lowered, mut desugared: Vec<Rebound>) -> Lowered {
  lowered.rebound.append(&mut desugared);
  lowered
}

fn repl_resolver<E: LowerEnv>(env: &mut E) -> Resolver<'_, E> {
  let mut r = Resolver::new(env);
  r.current = Some(Current {
    name: repl_module().0,
    implements: Vec::new(),
    interface: false,
  });
  r
}

/// A REPL `defun` sees itself, a `defconst` does not get the chance: both
/// are bound at top level before their bodies are lowered.
fn lower_repl_def<E: LowerEnv>(sd: &SDef, env: &mut E, extended: ModuleExtended) -> Result<Lowered, E::Error> {
  let (module, hash) = repl_module();
  let fqn = FullyQualifiedName {
    module,
    name: sd.name.clone(),
    hash,
  };
  let mut r = repl_resolver(env);
  let top_level = match &sd.kind {
    SDefKind::Defun(sig, body) => {
      let defun = r.defun_with(sd, sig, body, |r| r.replace_top_level(&sd.name, fqn, DefKind::Defun))?;
      TopLevel::ReplDefun(defun)
    },
    SDefKind::Const { spec_span, ty, value } => {
      r.replace_top_level(&sd.name, fqn, DefKind::Const);
      TopLevel::ReplDefConst(r.defconst(sd, spec_span.clone(), ty.as_ref(), value)?)
    },
    _ => unreachable!("REPL scripts define only functions and constants at top level"),
  };
  Ok(Lowered {
    top_level,
    deps: r.deps,
    rebound: r.rebound,
    extended,
  })
}

/// Definitions in dependency order; any disallowed cycle is an error at its
/// first definition. Collecting the dependencies forces every term.
fn ordered(defs: &[SDef], module: &ModuleName, allow_recursion: bool) -> Result<Vec<Component>, LowerError> {
  let names: BTreeSet<Text> = defs.iter().map(|d| d.name.clone()).collect();
  let dependencies = defs
    .iter()
    .map(|d| Deps::of(d, module, &names))
    .collect::<Result<Vec<_>, _>>()?;
  let keys: Vec<&str> = defs.iter().map(|d| &*d.name).collect();
  let edges: Vec<Vec<&str>> = dependencies.iter().map(|s| s.iter().map(|t| &**t).collect()).collect();
  let mut comps = Vec::with_capacity(defs.len());
  for c in components(&keys, &edges) {
    match c {
      Component::Acyclic(i) => comps.push(Component::Acyclic(i)),
      Component::Cyclic(cycle) => {
        if allow_recursion && cycle.iter().all(|&i| matches!(defs[i].kind, SDefKind::Defun(..))) {
          comps.push(Component::Cyclic(cycle));
        } else {
          let names = cycle.iter().map(|&i| defs[i].name.clone()).collect();
          return Err(LowerError::new(
            K::RecursionDetected(module.clone(), names),
            defs[cycle[0]].span.clone(),
          ));
        }
      },
    }
  }
  Ok(comps)
}

fn governance<E: LowerEnv>(sm: &SModule, name: &ModuleName, hash: &ModuleHash) -> Result<Governance, E::Error> {
  let invalid = |n: &Text| {
    LowerError::new(
      K::InvalidGovernanceRef(QualifiedName {
        name: n.clone(),
        module: name.clone(),
      }),
      sm.span.clone(),
    )
  };
  match &sm.governance {
    SGov::KeySet(raw) => match KeySetName::parse(raw) {
      Some(k) => Ok(Governance::KeySet(k)),
      None => Err(LowerError::new(K::InvalidKeysetNameFormat(raw.clone()), sm.span.clone()).into()),
    },
    SGov::Cap(cap) => match find_forcing(&sm.defs, cap)? {
      Some(SDef {
        kind: SDefKind::Cap(sig, ..),
        name: cap,
        ..
      }) if sig.args.is_empty() => Ok(Governance::Capability(FullyQualifiedName {
        module: name.clone(),
        name: cap.clone(),
        hash: hash.clone(),
      })),
      Some(d) => Err(invalid(&d.name).into()),
      None => Err(invalid(cap).into()),
    },
  }
}

/// The first definition named `name`, forcing each definition up to it as
/// the reference's search does.
fn find_forcing<'d>(defs: &'d [SDef], name: &Text) -> Result<Option<&'d SDef>, LowerError> {
  for d in defs {
    d.force()?;
    if &d.name == name {
      return Ok(Some(d));
    }
  }
  Ok(None)
}

fn lower_module<E: LowerEnv>(sm: SModule, env: &mut E, options: LowerOptions) -> Result<Lowered, E::Error> {
  let placeholder = module_placeholder();
  let mut r = Resolver::new(env);
  let name = r.mangle(sm.name.clone());
  let governance = governance::<E>(&sm, &name, &placeholder)?;
  let comps = ordered(&sm.defs, &name, options.allow_recursion)?;
  for imp in &sm.imports {
    r.import(&imp.import, &sm.span)?;
  }
  let mut implements = Vec::with_capacity(sm.implements.len());
  for i in &sm.implements {
    implements.push(r.resolve_interface_name(i, &sm.span)?);
  }
  r.current = Some(Current {
    name: name.clone(),
    implements: implements.clone(),
    interface: false,
  });
  let mut seen = BTreeSet::new();
  let mut defs = Vec::with_capacity(sm.defs.len());
  for comp in comps {
    match comp {
      Component::Acyclic(i) => {
        let sd = &sm.defs[i];
        if !seen.insert(sd.name.clone()) {
          return Err(duplicate(&sd.name, &name, &sm.span).into());
        }
        let def = r.def(sd)?;
        r.bind_own(&sd.name, &placeholder, def.kind(), true);
        defs.push(def);
      },
      Component::Cyclic(cycle) => {
        for &i in &cycle {
          let sd = &sm.defs[i];
          if !seen.insert(sd.name.clone()) {
            return Err(duplicate(&sd.name, &name, &sm.span).into());
          }
        }
        for &i in &cycle {
          let sd = &sm.defs[i];
          r.bind_own(&sd.name, &placeholder, DefKind::Defun, true);
        }
        for i in cycle {
          let sd = &sm.defs[i];
          let def = r.def(sd)?;
          defs.push(def);
        }
      },
    }
  }
  r.current = None;
  for i in &implements {
    check_implements(&mut r, &defs, &name, i, &sm.span)?;
  }
  let module = Module {
    name,
    governance,
    defs,
    blessed: sm.blessed,
    imports: sm.imports.into_iter().map(|i| i.import).collect(),
    implements,
    hash: placeholder,
    tx_hash: r.env.tx_hash(),
    code: Text::default(),
    models: sm.models,
    extended: sm.extended,
    span: sm.span,
  };
  r.env.module_lowered(&module)?;
  Ok(Lowered {
    top_level: TopLevel::Module(module),
    deps: r.deps,
    rebound: r.rebound,
    extended: ModuleExtended::default(),
  })
}

fn lower_interface<E: LowerEnv>(si: SInterface, env: &mut E) -> Result<Lowered, E::Error> {
  let placeholder = interface_placeholder();
  let mut r = Resolver::new(env);
  let name = r.mangle(si.name.clone());
  let comps = ordered(&si.defs, &name, false)?;
  for imp in &si.imports {
    r.import(&imp.import, &si.span)?;
  }
  r.current = Some(Current {
    name: name.clone(),
    implements: Vec::new(),
    interface: true,
  });
  let mut seen = BTreeSet::new();
  let mut functions = BTreeSet::new();
  let mut defs = Vec::with_capacity(si.defs.len());
  for comp in comps {
    let Component::Acyclic(i) = comp else {
      unreachable!("interface lowering forbids all cycles");
    };
    let sd = &si.defs[i];
    if !seen.insert(sd.name.clone()) {
      return Err(duplicate(&sd.name, &name, &si.span).into());
    }
    let def = r.if_def(sd, &functions)?;
    if let Some(kind) = def.kind() {
      r.bind_own(&sd.name, &placeholder, kind, false);
    }
    if matches!(sd.kind, SDefKind::IfDefun(_)) {
      functions.insert(sd.name.clone());
    }
    defs.push(def);
  }
  let interface = Interface {
    name,
    defs,
    imports: si.imports.into_iter().map(|i| i.import).collect(),
    hash: placeholder,
    tx_hash: r.env.tx_hash(),
    code: Text::default(),
    models: si.models,
    extended: si.extended,
    span: si.span,
  };
  r.env.interface_lowered(&interface)?;
  Ok(Lowered {
    top_level: TopLevel::Interface(interface),
    deps: r.deps,
    rebound: r.rebound,
    extended: ModuleExtended::default(),
  })
}

fn duplicate(def: &Text, module: &ModuleName, span: &Span) -> LowerError {
  LowerError::new(
    K::DuplicateDefinition(QualifiedName {
      name: def.clone(),
      module: module.clone(),
    }),
    span.clone(),
  )
}
