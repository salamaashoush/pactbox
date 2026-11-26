//! An in-memory transaction for lowering tests, standing in for the VM: it
//! deploys lowered modules (with literal constants evaluated in place) and
//! follows `(namespace 'ns)`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::hash::hash_top_level;
use kda_pact_ir::{
  Body, Builtin, ConstValue, Def, DefKind, Expr, ExprId, Flags, HostApply, HostNativeId, IfDef, Literal, LowerEnv,
  LowerError, ModuleData, SourceName, SourceText, Span, TopLevel, lower,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_value::{Field, FullyQualifiedName, Hash, ModuleName, NamespaceName, Object, PactValue, Text};

pub(crate) type HostLookup = Arc<dyn Fn(&str) -> Option<HostNativeId>>;
pub(crate) type HostRewrite = Arc<dyn Fn(HostNativeId, usize) -> Option<HostApply>>;

#[derive(Default)]
pub(crate) struct TestEnv {
  pub(crate) modules: BTreeMap<ModuleName, ModuleData>,
  pub(crate) namespace: Option<NamespaceName>,
  pub(crate) top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  pub(crate) flags: Flags,
  pub(crate) host: Option<HostLookup>,
  pub(crate) host_apply: Option<HostRewrite>,
}

/// The REPL natives the tests use, numbered by their position in the
/// reference's `ReplOnlyBuiltin`.
const REPL_NATIVES: &[(&str, u16)] = &[
  ("expect", 0),
  ("expect-failure", 1),
  ("print", 4),
  ("begin-tx", 12),
  ("env-gas", 20),
  ("continue-pact", 28),
];

/// The reference's `desugarAppArity` for those natives.
fn repl_rewrite(native: HostNativeId, argc: usize) -> Option<HostApply> {
  let rewrite = |to: u16, suspend: &[usize], unless_nullary| HostApply {
    native: HostNativeId(to),
    suspend: suspend.to_vec(),
    unless_nullary,
  };
  Some(match (native.0, argc) {
    (0, 3) => rewrite(0, &[1, 2], Some(2)),
    (1, 2) => rewrite(1, &[1], Some(1)),
    (1, 3) => rewrite(2, &[2], Some(1)),
    (12, 1) => rewrite(13, &[], None),
    (20, 1) => rewrite(21, &[], None),
    (28, 2) => rewrite(29, &[], None),
    (28, 3) => rewrite(30, &[], None),
    (28, 4) => rewrite(31, &[], None),
    _ => return None,
  })
}

impl TestEnv {
  /// An environment with the REPL natives above.
  pub(crate) fn repl() -> Self {
    Self {
      host: Some(Arc::new(|name: &str| {
        REPL_NATIVES
          .iter()
          .find(|(n, _)| *n == name)
          .map(|&(_, id)| HostNativeId(id))
      })),
      host_apply: Some(Arc::new(repl_rewrite)),
      ..Self::default()
    }
  }
}

impl LowerEnv for TestEnv {
  type Error = LowerError;

  fn flags(&self) -> Flags {
    self.flags
  }

  fn host_native(&self, name: &str) -> Option<HostNativeId> {
    self.host.as_ref().and_then(|h| h(name))
  }

  fn host_apply(&self, native: HostNativeId, argc: usize) -> Option<HostApply> {
    self.host_apply.as_ref().and_then(|h| h(native, argc))
  }

  fn namespace(&self) -> Option<NamespaceName> {
    self.namespace.clone()
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[][..]))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top.insert(name, (fqn, kind));
  }
}

/// The value of a constant whose body is literal data.
fn literal_value(b: &Body, id: ExprId) -> PactValue {
  match b.expr(id) {
    Expr::Const(Literal::String(s)) => PactValue::String(s.clone()),
    Expr::Const(Literal::Integer(i)) => PactValue::Integer(i.clone()),
    Expr::Const(Literal::Decimal(d)) => PactValue::Decimal(d.clone()),
    Expr::Const(Literal::Bool(v)) => PactValue::Bool(*v),
    Expr::Const(Literal::Unit) => PactValue::Unit,
    Expr::List(items) => PactValue::List(items.iter().map(|&x| literal_value(b, x)).collect()),
    Expr::Object(fields) => PactValue::Object(Arc::new(Object::from_fields(
      fields.iter().map(|(k, x)| (Field(k.0.clone()), literal_value(b, *x))),
    ))),
    e => panic!("constant is not literal data: {e:?}"),
  }
}

fn evaluate(c: &mut ConstValue) {
  if let ConstValue::Term(b) = c {
    *c = ConstValue::Value(literal_value(b, b.root()));
  }
}

impl TestEnv {
  /// Hashes and deploys a lowered module or interface, as the VM does after
  /// constant evaluation; follows a `(namespace "ns")` term.
  pub(crate) fn commit(&mut self, mut t: TopLevel) -> TopLevel {
    match &mut t {
      TopLevel::Module(m) => {
        for d in &mut m.defs {
          if let Def::Const(c) = d {
            evaluate(&mut c.value);
          }
        }
      },
      TopLevel::Interface(i) => {
        for d in &mut i.defs {
          if let IfDef::Const(c) = d {
            evaluate(&mut c.value);
          }
        }
      },
      TopLevel::Term(b) => {
        if let Expr::App { func, args } = b.expr(b.root())
          && matches!(b.expr(*func), Expr::Builtin(Builtin::Namespace))
          && let [arg] = args.as_slice()
          && let Expr::Const(Literal::String(ns)) = b.expr(*arg)
        {
          self.namespace = Some(NamespaceName(ns.clone()));
        }
      },
      _ => {},
    }
    hash_top_level(&mut t).unwrap_or_else(|e| panic!("{e}"));
    match &t {
      TopLevel::Module(m) => {
        for d in &m.defs {
          let fqn = FullyQualifiedName {
            module: m.name.clone(),
            name: Text::from(d.name()),
            hash: m.hash.clone(),
          };
          self.top.insert(Text::from(d.name()), (fqn, d.kind()));
        }
        self
          .modules
          .insert(m.name.clone(), ModuleData::Module(Arc::new(m.clone())));
      },
      TopLevel::Interface(i) => {
        for d in &i.defs {
          if let Some(kind) = d.kind() {
            let fqn = FullyQualifiedName {
              module: i.name.clone(),
              name: Text::from(d.name()),
              hash: i.hash.clone(),
            };
            self.top.insert(Text::from(d.name()), (fqn, kind));
          }
        }
        self
          .modules
          .insert(i.name.clone(), ModuleData::Interface(Arc::new(i.clone())));
      },
      _ => {},
    }
    t
  }
}

/// Lowers and commits each form of a REPL script, stopping at the first
/// error.
pub(crate) fn run(env: &mut TestEnv, src: &str) -> Result<Vec<TopLevel>, LowerError> {
  let parse = parse(src, Entry::Repl);
  assert!(parse.errors.is_empty(), "syntax errors: {:?}", parse.errors);
  let lines = LineIndex::new(src);
  let mut out = Vec::new();
  let items: Vec<Item<'_>> = SourceFile::new(src, &parse).items().collect();
  for item in items {
    let source = SourceText {
      name: &SourceName::default(),
      text: src,
      lines: &lines,
    };
    let lowered = lower(item, source, env)?;
    out.push(env.commit(lowered.top_level));
  }
  Ok(out)
}
