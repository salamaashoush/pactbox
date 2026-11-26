//! Module and interface hashes: Blake2b-256 over the reference's CBOR
//! encoding of the lowered definition (`IR/ModuleHashing.hs`,
//! `Serialise/CBOR_V1.hs`).
//!
//! Spans, docs and source never enter the pre-image: every info field is
//! `null`, and the module's own hash and transaction hash are empty.

use crate::{RED_ZONE, STACK_SEGMENT};
use std::fmt;
use std::sync::Arc;

use kda_pact_crypto::blake2b_256;
use kda_pact_value::cbor::{
  Encoder, encode_decimal, encode_fully_qualified_name, encode_keyset_name, encode_module_hash, encode_module_name,
  encode_pact_value, encode_schema, encode_type,
};
use kda_pact_value::{
  CapToken, FullyQualifiedName, Hash, ModuleHash, ModuleName, Object, PactValue, Schema, TableValue,
};

use crate::builtin::Builtin;
use crate::def::{CapMeta, Def, Governance, IfCapMeta, IfDef, Import, Interface, ManagedMeta, Module, Step, TopLevel};
use crate::term::{Arg, Body, ConstValue, Expr, ExprId, Form, Literal, Name, NameKind};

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

/// Why a definition cannot be hashed: a caller bug, since hashing comes
/// after constant evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HashError {
  UnevaluatedConstant(String),
}

impl fmt::Display for HashError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnevaluatedConstant(n) => write!(f, "constant {n} is not evaluated"),
    }
  }
}

impl std::error::Error for HashError {}

type Result<T> = std::result::Result<T, HashError>;

fn digest(bytes: &[u8]) -> ModuleHash {
  ModuleHash(Hash(Arc::from(&blake2b_256(bytes)[..])))
}

/// The bytes a module's hash is taken over.
///
/// # Errors
///
/// A constant not yet evaluated.
pub fn module_preimage(m: &Module) -> Result<Vec<u8>> {
  let mut e = Encoder::new();
  e.array(9);
  encode_module_name(&mut e, &m.name);
  match &m.governance {
    Governance::KeySet(k) => {
      e.tagged(0, 1);
      encode_keyset_name(&mut e, k);
    },
    Governance::Capability(f) => {
      e.tagged(1, 1);
      encode_fully_qualified_name(&mut e, f);
    },
  }
  try_list(&mut e, &m.defs, encode_def)?;
  e.vector(m.blessed.iter(), encode_module_hash);
  e.list(&m.imports, encode_import);
  e.list(&m.implements, encode_module_name);
  e.bytes(&[]);
  e.bytes(&[]);
  e.null();
  Ok(e.into_bytes())
}

/// The bytes an interface's hash is taken over.
///
/// # Errors
///
/// A constant not yet evaluated.
pub fn interface_preimage(i: &Interface) -> Result<Vec<u8>> {
  let mut e = Encoder::new();
  e.array(6);
  encode_module_name(&mut e, &i.name);
  try_list(&mut e, &i.defs, encode_if_def)?;
  e.list(&i.imports, encode_import);
  e.bytes(&[]);
  e.bytes(&[]);
  e.null();
  Ok(e.into_bytes())
}

/// `hashModulePure`: the module's hash, without replacing anything.
///
/// # Errors
///
/// See [`module_preimage`].
pub fn module_hash(m: &Module) -> Result<ModuleHash> {
  Ok(digest(&module_preimage(m)?))
}

/// # Errors
///
/// See [`interface_preimage`].
pub fn interface_hash(i: &Interface) -> Result<ModuleHash> {
  Ok(digest(&interface_preimage(i)?))
}

/// `hashModuleAndReplace` without its gas charge: hashes the module and
/// pins every reference to the module itself to the new hash, wherever it
/// was resolved (including a stale hash of an earlier version).
///
/// # Errors
///
/// See [`module_preimage`].
pub fn hash_module(m: &mut Module) -> Result<()> {
  let hash = module_hash(m)?;
  let own = m.name.clone();
  if let Governance::Capability(f) = &mut m.governance {
    repin_fqn(f, &own, &hash);
  }
  for def in &mut m.defs {
    match def {
      Def::Defun(d) => repin_body(&mut d.body, &own, &hash),
      Def::Const(d) => repin_const(&mut d.value, &own, &hash),
      Def::Cap(d) => {
        repin_body(&mut d.body, &own, &hash);
        if let CapMeta::Managed(ManagedMeta::User { manager, .. }) = &mut d.meta {
          repin_fqn(manager, &own, &hash);
        }
      },
      Def::Pact(d) => {
        for step in &mut d.steps {
          match step {
            Step::Step(b) => repin_body(b, &own, &hash),
            Step::WithRollback(b, r) => {
              repin_body(b, &own, &hash);
              repin_body(r, &own, &hash);
            },
          }
        }
      },
      Def::Schema(_) | Def::Table(_) => {},
    }
  }
  m.hash = hash;
  Ok(())
}

/// `hashInterfaceAndReplace` without its gas charge.
///
/// # Errors
///
/// See [`interface_preimage`].
pub fn hash_interface(i: &mut Interface) -> Result<()> {
  let hash = interface_hash(i)?;
  let own = i.name.clone();
  for def in &mut i.defs {
    if let IfDef::Const(d) = def {
      repin_const(&mut d.value, &own, &hash);
    }
  }
  i.hash = hash;
  Ok(())
}

/// Hashes a lowered module or interface in place; terms and imports have
/// no hash.
///
/// # Errors
///
/// See [`module_preimage`].
pub fn hash_top_level(t: &mut TopLevel) -> Result<()> {
  match t {
    TopLevel::Module(m) => hash_module(m),
    TopLevel::Interface(i) => hash_interface(i),
    TopLevel::Term(_) | TopLevel::Use(_) | TopLevel::ReplDefun(_) | TopLevel::ReplDefConst(_) => Ok(()),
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

fn try_list<T>(e: &mut Encoder, items: &[T], mut item: impl FnMut(&mut Encoder, &T) -> Result<()>) -> Result<()> {
  let mut out = Ok(());
  e.list(items, |e, x| {
    if out.is_ok() {
      out = item(e, x);
    }
  });
  out
}

fn encode_import(e: &mut Encoder, i: &Import) {
  e.array(3);
  encode_module_name(e, &i.module);
  e.maybe(i.hash.as_ref(), encode_module_hash);
  e.maybe(i.imported.as_ref(), |e, names| e.list(names, |e, n| e.text(n)));
}

fn encode_arg(e: &mut Encoder, a: &Arg) {
  e.array(3);
  e.text(&a.name);
  e.maybe(a.ty.as_ref(), encode_type);
  e.null();
}

fn encode_args(e: &mut Encoder, args: &[Arg]) {
  e.list(args, encode_arg);
}

fn encode_schema_fields(e: &mut Encoder, name: &str, s: &Schema) {
  e.array(3);
  e.text(name);
  e.map(s.fields.len());
  for (field, ty) in &s.fields {
    e.text(&field.0);
    encode_type(e, ty);
  }
  e.null();
}

fn encode_const(e: &mut Encoder, spec: &Arg, value: &ConstValue) -> Result<()> {
  let ConstValue::Value(v) = value else {
    return Err(HashError::UnevaluatedConstant(spec.name.to_string()));
  };
  e.array(3);
  encode_arg(e, spec);
  e.tagged(1, 1);
  encode_pact_value(e, v);
  e.null();
  Ok(())
}

fn encode_def(e: &mut Encoder, d: &Def) -> Result<()> {
  match d {
    Def::Defun(d) => {
      e.tagged(0, 1);
      e.array(4);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      encode_body(e, &d.body)?;
      e.null();
    },
    Def::Const(d) => {
      e.tagged(1, 1);
      encode_const(e, &d.spec, &d.value)?;
    },
    Def::Cap(d) => {
      e.tagged(2, 1);
      e.array(5);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      encode_body(e, &d.body)?;
      match &d.meta {
        CapMeta::Event => e.tagged(0, 0),
        CapMeta::Managed(m) => {
          e.tagged(1, 1);
          match m {
            ManagedMeta::User { index, param, manager } => {
              e.tagged(0, 2);
              e.array(2);
              e.uint(u64::from(*index));
              e.text(param);
              encode_fully_qualified_name(e, manager);
            },
            ManagedMeta::Auto => e.tagged(1, 0),
          }
        },
        CapMeta::Unmanaged => e.tagged(2, 0),
      }
      e.null();
    },
    Def::Schema(d) => {
      e.tagged(3, 1);
      encode_schema_fields(e, &d.name, &d.schema);
    },
    Def::Table(d) => {
      e.tagged(4, 1);
      e.array(3);
      e.text(&d.name);
      encode_schema(e, &d.schema);
      e.null();
    },
    Def::Pact(d) => {
      e.tagged(5, 1);
      e.array(4);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      try_list(e, &d.steps, |e, s| match s {
        Step::Step(b) => {
          e.tagged(0, 1);
          encode_body(e, b)
        },
        Step::WithRollback(b, r) => {
          e.tagged(1, 2);
          encode_body(e, b)?;
          encode_body(e, r)
        },
      })?;
      e.null();
    },
  }
  Ok(())
}

fn encode_if_def(e: &mut Encoder, d: &IfDef) -> Result<()> {
  match d {
    IfDef::Defun(d) => {
      e.tagged(0, 1);
      e.array(3);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      e.null();
    },
    IfDef::Const(d) => {
      e.tagged(1, 1);
      encode_const(e, &d.spec, &d.value)?;
    },
    IfDef::Cap(d) => {
      e.tagged(2, 1);
      e.array(4);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      match &d.meta {
        IfCapMeta::Event => e.tagged(0, 0),
        IfCapMeta::Managed(m) => {
          e.tagged(1, 1);
          match m {
            Some(m) => {
              e.tagged(0, 2);
              e.array(2);
              e.uint(u64::from(m.index));
              e.text(&m.param);
              e.text(&m.manager);
            },
            None => e.tagged(1, 0),
          }
        },
        IfCapMeta::Unmanaged => e.tagged(2, 0),
      }
      e.null();
    },
    IfDef::Schema(d) => {
      e.tagged(3, 1);
      encode_schema_fields(e, &d.name, &d.schema);
    },
    IfDef::Pact(d) => {
      e.tagged(4, 1);
      e.array(3);
      encode_arg(e, &d.spec);
      encode_args(e, &d.args);
      e.null();
    },
  }
  Ok(())
}

fn encode_body(e: &mut Encoder, b: &Body) -> Result<()> {
  encode_expr(e, b, b.root())
}

fn encode_name(e: &mut Encoder, n: &Name) {
  e.array(2);
  e.text(&n.text);
  match &n.kind {
    NameKind::Bound(i) => {
      e.tagged(0, 1);
      e.uint(u64::from(*i));
    },
    NameKind::TopLevel(m, h) => {
      e.tagged(1, 2);
      encode_module_name(e, m);
      encode_module_hash(e, h);
    },
    NameKind::ModRef(m, implements) => {
      e.tagged(2, 2);
      encode_module_name(e, m);
      e.list(implements, encode_module_name);
    },
    NameKind::Dynamic { member, index } => {
      e.tagged(3, 1);
      e.array(2);
      e.text(member);
      e.uint(u64::from(*index));
    },
  }
}

fn encode_literal(e: &mut Encoder, l: &Literal) {
  match l {
    Literal::String(s) => {
      e.tagged(0, 1);
      e.text(s);
    },
    Literal::Integer(i) => {
      e.tagged(1, 1);
      e.integer(i);
    },
    Literal::Decimal(d) => {
      e.tagged(2, 1);
      encode_decimal(e, d);
    },
    Literal::Unit => e.tagged(3, 0),
    Literal::Bool(b) => {
      e.tagged(4, 1);
      e.bool(*b);
    },
  }
}

fn encode_form(e: &mut Encoder, body: &Body, form: &Form) -> Result<()> {
  let (tag, children): (u64, &[ExprId]) = match form {
    Form::And(x, y) => (0, &[*x, *y]),
    Form::Or(x, y) => (1, &[*x, *y]),
    Form::If(cond, then, other) => (2, &[*cond, *then, *other]),
    Form::EnforceOne(x, y) => (3, &[*x, *y]),
    Form::Enforce(x, y) => (4, &[*x, *y]),
    Form::WithCapability(x, y) => (5, &[*x, *y]),
    Form::Try(x, y) => (6, &[*x, *y]),
    Form::CreateUserGuard(x) => (7, &[*x]),
    Form::Error(x) => (8, &[*x]),
    Form::Pure(x) => (9, &[*x]),
  };
  e.tagged(tag, children.len());
  for &c in children {
    encode_expr(e, body, c)?;
  }
  Ok(())
}

fn encode_expr(e: &mut Encoder, b: &Body, id: ExprId) -> Result<()> {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || encode_expr_inner(e, b, id))
}

fn encode_expr_inner(e: &mut Encoder, b: &Body, id: ExprId) -> Result<()> {
  match b.expr(id) {
    Expr::Var(n) => {
      e.tagged(0, 2);
      encode_name(e, n);
    },
    Expr::Lam { args, body } => {
      e.tagged(1, 3);
      encode_args(e, args);
      encode_expr(e, b, *body)?;
    },
    Expr::Let { arg, value, body } => {
      e.tagged(2, 4);
      encode_arg(e, arg);
      encode_expr(e, b, *value)?;
      encode_expr(e, b, *body)?;
    },
    Expr::App { func, args } => {
      e.tagged(3, 3);
      encode_expr(e, b, *func)?;
      try_list(e, args, |e, a| encode_expr(e, b, *a))?;
    },
    Expr::Sequence(x, y) => {
      e.tagged(4, 3);
      encode_expr(e, b, *x)?;
      encode_expr(e, b, *y)?;
    },
    Expr::Nullary(x) => {
      e.tagged(5, 2);
      encode_expr(e, b, *x)?;
    },
    Expr::Form(f) => {
      e.tagged(6, 2);
      encode_form(e, b, f)?;
    },
    Expr::Builtin(builtin) => {
      e.tagged(7, 2);
      e.uint(u64::from(builtin.ordinal()));
    },
    Expr::HostNative(native) => {
      e.tagged(7, 2);
      e.uint(Builtin::ALL.len() as u64 + u64::from(native.0));
    },
    Expr::Const(l) => {
      e.tagged(8, 2);
      encode_literal(e, l);
    },
    Expr::List(items) => {
      e.tagged(9, 2);
      try_list(e, items, |e, x| encode_expr(e, b, *x))?;
    },
    Expr::Object(fields) => {
      e.tagged(10, 2);
      try_list(e, fields, |e, (k, x)| {
        e.array(2);
        e.text(&k.0);
        encode_expr(e, b, *x)
      })?;
    },
  }
  e.null();
  Ok(())
}
