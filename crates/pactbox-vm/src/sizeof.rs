//! `sizeOf` (version 0): the reference's estimate of a value's serialised
//! size, which prices reads, writes and hashing.
//!
//! The estimate mirrors the shape of the reference's Haskell types: a
//! single-constructor record costs one tag byte plus its fields, a type with
//! several constructors two, a constructor without fields one (alone) or two
//! (among several). Counting stops at a limit, the bytes the remaining gas
//! could pay for, and reports the count it reached.

use pactbox_db::{DefPactContinuation, DefPactExec, DefRef, DefView, Namespace, NestedDefPactExec, Yield};
use pactbox_ir::{
  Arg, Body, CapMeta, ConstValue, Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, Expr, ExprId, Form,
  Governance, IfCapMeta, IfDef, Import, Interface, Literal, ManagedMeta, Module, NameKind, Step,
};
use pactbox_num::{Decimal, Integer};
use pactbox_value::{
  CapToken, FullyQualifiedName, Guard, KeySet, KeySetName, KeySetPredicate, ModRef, ModuleName, NamespaceName, Object,
  PactValue, QualifiedName, Schema, TableName, TableValue, Type,
};

/// The count passed its limit, at this many bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LimitReached(pub u64);

pub(crate) struct Sizer {
  total: u64,
  limit: u64,
  /// Bytes per source location in definitions: 0 where the reference
  /// erases them, an `Int` line on chain, a four-`Int` span in the REPL.
  info: u64,
  /// Bytes per native reference: a constructor tag and a byte, wrapped once
  /// more in the REPL's builtin type.
  builtin: u64,
}

type R = Result<(), LimitReached>;

impl Sizer {
  #[must_use]
  pub(crate) fn new(limit: u64) -> Self {
    Self {
      total: 0,
      limit,
      info: 0,
      builtin: 2,
    }
  }

  /// A sizer for definitions with the given per-location and per-native
  /// byte counts.
  pub(crate) fn for_code(limit: u64, info: u64, builtin: u64) -> Self {
    Self {
      total: 0,
      limit,
      info,
      builtin,
    }
  }

  #[must_use]
  pub(crate) fn total(&self) -> u64 {
    self.total
  }

  fn count(&mut self, n: u64) -> R {
    self.total = self.total.saturating_add(n);
    if self.total > self.limit {
      Err(LimitReached(self.total))
    } else {
      Ok(())
    }
  }

  /// A record: one tag byte.
  fn record(&mut self) -> R {
    self.count(1)
  }

  /// A constructor of a type with several.
  fn variant(&mut self) -> R {
    self.count(2)
  }

  fn array_header(&mut self) -> R {
    self.count(5)
  }

  pub(crate) fn text(&mut self, t: &str) -> R {
    self.count(t.len() as u64 + 4)
  }

  pub(crate) fn integer(&mut self, i: &Integer) -> R {
    self.count(i.bits().max(64) / 8)
  }

  fn int(&mut self) -> R {
    self.count(5)
  }

  fn bool(&mut self) -> R {
    self.count(1)
  }

  fn bytes(&mut self, b: &[u8]) -> R {
    self.count(b.len() as u64 + 4)
  }

  fn decimal(&mut self, d: &Decimal) -> R {
    self.record()?;
    self.count(1)?;
    self.integer(d.mantissa())
  }

  fn maybe<T>(&mut self, v: Option<&T>, f: impl FnOnce(&mut Self, &T) -> R) -> R {
    self.variant()?;
    match v {
      Some(x) => f(self, x),
      None => Ok(()),
    }
  }

  fn list<T>(&mut self, items: impl IntoIterator<Item = T>, mut f: impl FnMut(&mut Self, T) -> R) -> R {
    self.array_header()?;
    for x in items {
      f(self, x)?;
    }
    Ok(())
  }

  fn namespace_name(&mut self, n: &NamespaceName) -> R {
    self.text(&n.0)
  }

  pub(crate) fn module_name(&mut self, m: &ModuleName) -> R {
    self.record()?;
    self.text(&m.name)?;
    self.maybe(m.namespace.as_ref(), Self::namespace_name)
  }

  fn qualified_name(&mut self, q: &QualifiedName) -> R {
    self.record()?;
    self.text(&q.name)?;
    self.module_name(&q.module)
  }

  fn fqn(&mut self, f: &FullyQualifiedName) -> R {
    self.record()?;
    self.module_name(&f.module)?;
    self.text(&f.name)?;
    self.bytes(&f.hash.0.0)
  }

  fn keyset_name(&mut self, k: &KeySetName) -> R {
    self.record()?;
    self.text(&k.name)?;
    self.maybe(k.namespace.as_ref(), Self::namespace_name)
  }

  pub(crate) fn keyset(&mut self, ks: &KeySet) -> R {
    self.record()?;
    self.list(ks.keys.iter(), |s, k| s.text(k))?;
    self.variant()?;
    match &ks.predicate {
      KeySetPredicate::KeysAll | KeySetPredicate::Keys2 | KeySetPredicate::KeysAny => Ok(()),
      KeySetPredicate::Custom(q) => {
        self.variant()?;
        self.qualified_name(q)
      },
      KeySetPredicate::CustomBare(b) => {
        self.variant()?;
        self.text(b)
      },
    }
  }

  pub(crate) fn guard(&mut self, g: &Guard) -> R {
    self.variant()?;
    self.guard_body(g)
  }

  /// The guard a constructor of `Guard` holds, without the constructor,
  /// which is what hashing a principal's guard is charged for.
  pub(crate) fn guard_body(&mut self, g: &Guard) -> R {
    match g {
      Guard::KeySet(ks) => self.keyset(ks),
      Guard::KeySetRef(k) => self.keyset_name(k),
      Guard::User(u) => {
        self.record()?;
        self.qualified_name(&u.function)?;
        self.list(u.args.iter(), Self::value)
      },
      Guard::Capability(c) => {
        self.record()?;
        self.qualified_name(&c.name)?;
        self.list(c.args.iter(), Self::value)?;
        self.maybe(c.pact_id.as_ref(), |s, p| s.text(&p.0))
      },
      Guard::Module(m) => {
        self.record()?;
        self.module_name(&m.module)?;
        self.text(&m.name)
      },
      Guard::DefPact(d) => {
        self.record()?;
        self.text(&d.pact_id.0)?;
        self.text(&d.name)
      },
    }
  }

  fn table_name(&mut self, t: &TableName) -> R {
    self.record()?;
    self.text(&t.name)?;
    self.module_name(&t.module)
  }

  fn schema(&mut self, sc: &Schema) -> R {
    self.record()?;
    self.qualified_name(&sc.name)?;
    self.list(sc.fields.iter(), |s, (k, t)| {
      s.record()?;
      s.text(&k.0)?;
      s.ty(t)
    })
  }

  fn ty(&mut self, t: &Type) -> R {
    self.variant()?;
    match t {
      Type::Prim(_) => self.count(1),
      Type::List(t) => self.ty(t),
      Type::ModRef(ms) => self.list(ms.iter(), Self::module_name),
      Type::Object(sc) | Type::Table(sc) => self.schema(sc),
      Type::AnyList | Type::AnyObject | Type::CapToken | Type::Any => Ok(()),
    }
  }

  fn modref(&mut self, m: &ModRef) -> R {
    self.record()?;
    self.module_name(&m.module)?;
    self.list(m.implements.iter(), Self::module_name)
  }

  fn cap_token(&mut self, c: &CapToken) -> R {
    self.record()?;
    self.fqn(&c.name)?;
    self.list(c.args.iter(), Self::value)
  }

  fn table_value(&mut self, t: &TableValue) -> R {
    self.record()?;
    self.table_name(&t.name)?;
    self.bytes(&t.hash.0.0)?;
    self.schema(&t.schema)
  }

  pub(crate) fn object(&mut self, o: &Object) -> R {
    self.list(o.iter(), |s, (k, v)| {
      s.record()?;
      s.text(&k.0)?;
      s.value(v)
    })
  }

  pub(crate) fn value(&mut self, v: &PactValue) -> R {
    self.variant()?;
    match v {
      PactValue::String(t) => {
        self.variant()?;
        self.text(t)
      },
      PactValue::Integer(i) => {
        self.variant()?;
        self.integer(i)
      },
      PactValue::Decimal(d) => {
        self.variant()?;
        self.decimal(d)
      },
      PactValue::Unit => self.variant(),
      PactValue::Bool(_) => {
        self.variant()?;
        self.bool()
      },
      PactValue::List(l) => self.list(l.iter(), Self::value),
      PactValue::Guard(g) => self.guard(g),
      PactValue::Object(o) => self.object(o),
      PactValue::ModRef(m) => self.modref(m),
      PactValue::CapToken(c) => self.cap_token(c),
      PactValue::Time(_) => self.count(8),
      PactValue::Table(t) => self.table_value(t),
    }
  }

  pub(crate) fn namespace(&mut self, n: &Namespace) -> R {
    self.record()?;
    self.namespace_name(&n.name)?;
    self.guard(&n.user)?;
    self.guard(&n.admin)
  }

  fn yield_(&mut self, y: &Yield) -> R {
    self.record()?;
    self.object(&y.data)?;
    self.maybe(y.provenance.as_ref(), |s, p| {
      s.record()?;
      s.text(&p.target_chain)?;
      s.bytes(&p.module_hash.0.0)
    })?;
    self.maybe(y.source_chain.as_ref(), |s, c| s.text(c))
  }

  fn continuation(&mut self, c: &DefPactContinuation) -> R {
    self.record()?;
    self.qualified_name(&c.name)?;
    self.list(c.args.iter(), Self::value)
  }

  fn nested(&mut self, n: &NestedDefPactExec) -> R {
    self.record()?;
    self.int()?;
    self.maybe(n.yield_.as_ref(), Self::yield_)?;
    self.int()?;
    self.text(&n.id.0)?;
    self.continuation(&n.continuation)?;
    self.list(n.nested.iter(), |s, (k, v)| {
      s.record()?;
      s.text(&k.0)?;
      s.nested(v)
    })
  }

  pub(crate) fn defpact_exec(&mut self, e: &DefPactExec) -> R {
    self.record()?;
    self.int()?;
    self.maybe(e.yield_.as_ref(), Self::yield_)?;
    self.int()?;
    self.text(&e.id.0)?;
    self.continuation(&e.continuation)?;
    self.bool()?;
    self.list(e.nested.iter(), |s, (k, v)| {
      s.record()?;
      s.text(&k.0)?;
      s.nested(v)
    })
  }
}

/// Definitions and terms, mirroring the reference's `Module`, `Def` and
/// `Term` types.
impl Sizer {
  fn info(&mut self) -> R {
    self.count(self.info)
  }

  fn bytes_of(&mut self, h: &pactbox_value::Hash) -> R {
    self.bytes(&h.0)
  }

  fn arg(&mut self, a: &Arg) -> R {
    self.record()?;
    self.text(&a.name)?;
    self.maybe(a.ty.as_ref(), Self::ty)?;
    self.info()
  }

  fn args(&mut self, args: &[Arg]) -> R {
    self.list(args.iter(), Self::arg)
  }

  fn literal(&mut self, l: &Literal) -> R {
    self.variant()?;
    match l {
      Literal::String(t) => self.text(t),
      Literal::Integer(i) => self.integer(i),
      Literal::Decimal(d) => self.decimal(d),
      Literal::Unit => Ok(()),
      Literal::Bool(_) => self.bool(),
    }
  }

  fn expr(&mut self, arena: &Body, id: ExprId) -> R {
    pactbox_syntax::stack::grow(|| self.expr_inner(arena, id))
  }

  fn expr_inner(&mut self, arena: &Body, id: ExprId) -> R {
    self.variant()?;
    match arena.expr(id) {
      Expr::Var(n) => {
        self.record()?;
        self.text(&n.text)?;
        self.variant()?;
        match &n.kind {
          NameKind::Bound(_) => self.count(9)?,
          NameKind::TopLevel(m, h) => {
            self.module_name(m)?;
            self.bytes_of(&h.0)?;
          },
          NameKind::ModRef(m, ifs) => {
            self.module_name(m)?;
            self.list(ifs.iter(), Self::module_name)?;
          },
          NameKind::Dynamic { member, .. } => {
            self.record()?;
            self.text(member)?;
            self.count(9)?;
          },
        }
      },
      Expr::Lam { args, body } => {
        self.args(args)?;
        self.expr(arena, *body)?;
      },
      Expr::Let { arg, value, body } => {
        self.arg(arg)?;
        self.expr(arena, *value)?;
        self.expr(arena, *body)?;
      },
      Expr::App { func, args } => {
        self.expr(arena, *func)?;
        self.list(args.iter(), |s, a| s.expr(arena, *a))?;
      },
      Expr::Sequence(first, second) => {
        self.expr(arena, *first)?;
        self.expr(arena, *second)?;
      },
      Expr::Nullary(first) => self.expr(arena, *first)?,
      Expr::Form(f) => {
        self.variant()?;
        let parts: &[ExprId] = match f {
          Form::And(first, second)
          | Form::Or(first, second)
          | Form::Enforce(first, second)
          | Form::WithCapability(first, second)
          | Form::EnforceOne(first, second)
          | Form::Try(first, second) => &[*first, *second],
          Form::If(first, second, third) => &[*first, *second, *third],
          Form::CreateUserGuard(first) | Form::Error(first) | Form::Pure(first) => &[*first],
        };
        for p in parts {
          self.expr(arena, *p)?;
        }
      },
      Expr::Builtin(_) | Expr::HostNative(_) => self.count(self.builtin)?,
      Expr::Const(l) => self.literal(l)?,
      Expr::List(items) => self.list(items.iter(), |s, first| s.expr(arena, *first))?,
      Expr::Object(fields) => self.list(fields.iter(), |s, (k, first)| {
        s.record()?;
        s.text(&k.0)?;
        s.expr(arena, *first)
      })?,
      Expr::Value(v) => self.value(v)?,
    }
    self.info()
  }

  fn body(&mut self, b: &Body) -> R {
    self.expr(b, b.root())
  }

  fn fqn_ref(&mut self, f: &pactbox_value::FullyQualifiedName) -> R {
    self.variant()?;
    self.fqn(f)
  }

  fn defun(&mut self, d: &Defun) -> R {
    self.record()?;
    self.arg(&d.spec)?;
    self.args(&d.args)?;
    self.body(&d.body)?;
    self.info()
  }

  fn defconst(&mut self, d: &DefConst) -> R {
    self.record()?;
    self.arg(&d.spec)?;
    self.variant()?;
    match &d.value {
      ConstValue::Term(b) => self.body(b)?,
      ConstValue::Value(v) => self.value(v)?,
    }
    self.info()
  }

  fn managed_param(&mut self, index: u32, param: &str) -> R {
    self.record()?;
    self.int()?;
    let _ = index;
    self.text(param)
  }

  fn defcap(&mut self, d: &DefCap) -> R {
    self.record()?;
    self.arg(&d.spec)?;
    self.args(&d.args)?;
    self.body(&d.body)?;
    self.variant()?;
    if let CapMeta::Managed(m) = &d.meta {
      self.variant()?;
      if let ManagedMeta::User { index, param, manager } = m {
        self.managed_param(*index, param)?;
        self.fqn_ref(manager)?;
      }
    }
    self.info()
  }

  fn defschema(&mut self, d: &DefSchema) -> R {
    self.record()?;
    self.text(&d.name)?;
    self.list(d.schema.fields.iter(), |s, (k, t)| {
      s.record()?;
      s.text(&k.0)?;
      s.ty(t)
    })?;
    self.info()
  }

  fn deftable(&mut self, d: &DefTable) -> R {
    self.record()?;
    self.text(&d.name)?;
    self.variant()?;
    self.schema(&d.schema)?;
    self.info()
  }

  fn defpact(&mut self, d: &DefPact) -> R {
    self.record()?;
    self.arg(&d.spec)?;
    self.args(&d.args)?;
    self.list(d.steps.iter(), |s, step| {
      s.variant()?;
      match step {
        Step::Plain(b) => s.body(b),
        Step::WithRollback(b, r) => {
          s.body(b)?;
          s.body(r)
        },
        Step::LegacyEntity { entity, body } => {
          s.body(entity)?;
          s.body(body)
        },
        Step::LegacyEntityWithRollback { entity, body, rollback } => {
          s.body(entity)?;
          s.body(body)?;
          s.body(rollback)
        },
      }
    })?;
    self.info()
  }

  fn def(&mut self, d: &Def) -> R {
    self.variant()?;
    match d {
      Def::Defun(d) => self.defun(d),
      Def::Const(d) => self.defconst(d),
      Def::Cap(d) => self.defcap(d),
      Def::Schema(d) => self.defschema(d),
      Def::Table(d) => self.deftable(d),
      Def::Pact(d) => self.defpact(d),
    }
  }

  fn def_ref(&mut self, d: &DefRef) -> R {
    self.variant()?;
    match d.view() {
      DefView::Defun(d) => self.defun(d),
      DefView::Const(d) => self.defconst(d),
      DefView::Cap(d) => self.defcap(d),
      DefView::Schema(d) => self.defschema(d),
      DefView::Table(d) => self.deftable(d),
      DefView::Pact(d) => self.defpact(d),
      DefView::Signature => Ok(()),
    }
  }

  fn import(&mut self, i: &Import) -> R {
    self.record()?;
    self.module_name(&i.module)?;
    self.maybe(i.hash.as_ref(), |s, h| s.bytes_of(&h.0))?;
    self.maybe(i.imported.as_ref(), |s, names| s.list(names.iter(), |s, n| s.text(n)))
  }

  pub(crate) fn module(&mut self, m: &Module) -> R {
    self.record()?;
    self.module_name(&m.name)?;
    self.variant()?;
    match &m.governance {
      Governance::KeySet(k) => self.keyset_name(k)?,
      Governance::Capability(f) => self.fqn_ref(f)?,
    }
    self.list(m.defs.iter(), Self::def)?;
    self.list(m.blessed.iter(), |s, h| s.bytes_of(&h.0))?;
    self.list(m.imports.iter(), Self::import)?;
    self.list(m.implements.iter(), Self::module_name)?;
    self.bytes_of(&m.hash.0)?;
    self.bytes_of(&m.tx_hash)?;
    self.legacy_code(&m.code)?;
    self.info()
  }

  /// A Pact 4 module's source, which the reference sizes only when there
  /// is one.
  fn legacy_code(&mut self, code: &str) -> R {
    if code.is_empty() { Ok(()) } else { self.text(code) }
  }

  fn if_def(&mut self, d: &IfDef) -> R {
    self.variant()?;
    match d {
      IfDef::Defun(d) => {
        self.record()?;
        self.arg(&d.spec)?;
        self.args(&d.args)?;
        self.info()
      },
      IfDef::Const(d) => self.defconst(d),
      IfDef::Cap(d) => {
        self.record()?;
        self.arg(&d.spec)?;
        self.args(&d.args)?;
        self.variant()?;
        if let IfCapMeta::Managed(m) = &d.meta {
          self.variant()?;
          if let Some(m) = m {
            self.managed_param(m.index, &m.param)?;
            self.text(&m.manager)?;
          }
        }
        self.info()
      },
      IfDef::Schema(d) => self.defschema(d),
      IfDef::Pact(d) => {
        self.record()?;
        self.arg(&d.spec)?;
        self.args(&d.args)?;
        self.info()
      },
    }
  }

  pub(crate) fn interface(&mut self, i: &Interface) -> R {
    self.record()?;
    self.module_name(&i.name)?;
    self.list(i.defs.iter(), Self::if_def)?;
    self.list(i.imports.iter(), Self::import)?;
    self.bytes_of(&i.hash.0)?;
    self.bytes_of(&i.tx_hash)?;
    self.legacy_code(&i.code)?;
    self.info()
  }

  /// A stored module: the module or interface and its dependencies.
  pub(crate) fn stored_module(&mut self, m: &pactbox_db::StoredModule) -> R {
    self.variant()?;
    match &m.module {
      pactbox_ir::ModuleData::Module(md) => self.module(md)?,
      pactbox_ir::ModuleData::Interface(i) => self.interface(i)?,
    }
    self.list(m.deps.iter(), |s, (f, d)| {
      s.record()?;
      s.fqn(f)?;
      s.def_ref(d)
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn size(v: &PactValue) -> u64 {
    let mut s = Sizer::new(u64::MAX);
    s.value(v).unwrap();
    s.total()
  }

  #[test]
  fn literals() {
    assert_eq!(size(&PactValue::Integer(Integer::from(1))), 2 + 2 + 8);
    assert_eq!(size(&PactValue::String("abc".into())), 2 + 2 + 7);
    assert_eq!(size(&PactValue::Unit), 4);
    assert_eq!(size(&PactValue::Bool(true)), 5);
  }

  /// The reference's `SizeOfTests`.
  #[test]
  fn reference_sizes() {
    let mut s = Sizer::new(u64::MAX);
    s.int().unwrap();
    assert_eq!(s.total(), 5, "Int 1");
    let mut s = Sizer::new(u64::MAX);
    s.text("a").unwrap();
    assert_eq!(s.total(), 5, "the text \"a\"");
    let mut s = Sizer::new(u64::MAX);
    s.object(&Object::from_fields([])).unwrap();
    let empty = s.total();
    s.object(&Object::from_fields([(
      pactbox_value::Field("a".into()),
      PactValue::Unit,
    )]))
    .unwrap();
    assert_eq!(s.total() - empty - 5 - 1 - size(&PactValue::Unit), 5, "Field \"a\"");
    assert_eq!(size(&PactValue::Integer(Integer::from(1))), 12, "PInteger 1");
    let small = Object::from_fields([(pactbox_value::Field("a".into()), PactValue::Integer(Integer::from(1)))]);
    assert_eq!(size(&PactValue::Object(small.into())), 25, "{{a: 1}}");
  }
}
