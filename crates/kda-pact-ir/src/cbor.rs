//! The reference's CBOR of modules and interfaces (`Serialise/CBOR_V1.hs`):
//! the module hash's pre-image, and the stored form of a module or
//! interface with the definitions it depends on.
//!
//! Both are one encoding. They differ in what each location carries
//! ([`Locations`]) and in the module's own hash and transaction hash, which
//! the pre-image leaves empty. The reference never stores a module's source
//! in this encoding.

mod decode;

use crate::{RED_ZONE, STACK_SEGMENT};
use std::fmt;

use kda_pact_value::cbor::{
  Encoder, encode_decimal, encode_document, encode_fully_qualified_name, encode_keyset_name, encode_module_hash,
  encode_module_name, encode_pact_value, encode_schema, encode_type,
};
use kda_pact_value::{FullyQualifiedName, Schema};

use crate::builtin::Builtin;
use crate::def::{CapMeta, Def, Governance, IfCapMeta, IfDef, Import, Interface, ManagedMeta, Module, Step};
use crate::env::ModuleData;
use crate::term::{Arg, Body, ConstValue, Expr, ExprId, Form, Literal, Name, NameKind, Span};

pub use decode::decode_module_data;

/// What a location is encoded as, which depends on where the encoding goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locations {
  /// `null`: the module hash's pre-image, which also leaves the module's
  /// hash and transaction hash empty.
  Erased,
  /// The zero-based start line, as the chain stores modules (`LineInfo`).
  #[default]
  Line,
  /// The source name with the start and end lines and columns, as the
  /// REPL stores modules (`FileLocSpanInfo`).
  Span,
}

/// Why a definition cannot be encoded: a caller bug, since encoding comes
/// after constant evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
  UnevaluatedConstant(String),
}

impl fmt::Display for EncodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnevaluatedConstant(n) => write!(f, "constant {n} is not evaluated"),
    }
  }
}

impl std::error::Error for EncodeError {}

type Result<T> = std::result::Result<T, EncodeError>;

/// A module alone.
///
/// # Errors
///
/// A constant not yet evaluated.
pub fn encode_module(m: &Module, locs: Locations) -> Result<Vec<u8>> {
  let mut e = Encoder::new();
  module(&mut e, locs, m)?;
  Ok(e.into_bytes())
}

/// An interface alone.
///
/// # Errors
///
/// A constant not yet evaluated.
pub fn encode_interface(i: &Interface, locs: Locations) -> Result<Vec<u8>> {
  let mut e = Encoder::new();
  interface(&mut e, locs, i)?;
  Ok(e.into_bytes())
}

/// The stored row of a module or interface: a document holding it and the
/// definitions of other modules it depends on, which `deps` yields in
/// ascending name order.
///
/// # Errors
///
/// A constant not yet evaluated.
pub fn encode_module_data<'a>(
  md: &ModuleData,
  deps: impl ExactSizeIterator<Item = (&'a FullyQualifiedName, &'a Def)>,
  locs: Locations,
) -> Result<Vec<u8>> {
  let mut e = Encoder::new();
  // The reference declares two items and writes three: the tag, the
  // module, and the dependencies after the array's declared end. Its
  // decoder reads the same way.
  e.array(2);
  match md {
    ModuleData::Module(m) => {
      e.uint(0);
      module(&mut e, locs, m)?;
    },
    ModuleData::Interface(i) => {
      e.uint(1);
      interface(&mut e, locs, i)?;
    },
  }
  e.map(deps.len());
  for (fqn, d) in deps {
    encode_fully_qualified_name(&mut e, fqn);
    def(&mut e, locs, d)?;
  }
  Ok(encode_document(&e.into_bytes()))
}

fn module(e: &mut Encoder, locs: Locations, m: &Module) -> Result<()> {
  e.array(9);
  encode_module_name(e, &m.name);
  match &m.governance {
    Governance::KeySet(k) => {
      e.tagged(0, 1);
      encode_keyset_name(e, k);
    },
    Governance::Capability(f) => {
      e.tagged(1, 1);
      encode_fully_qualified_name(e, f);
    },
  }
  try_list(e, &m.defs, |e, d| def(e, locs, d))?;
  e.vector(m.blessed.iter(), encode_module_hash);
  e.list(&m.imports, import);
  e.list(&m.implements, encode_module_name);
  own_hashes(e, locs, &m.hash.0.0, &m.tx_hash.0);
  info(e, locs, &m.span);
  Ok(())
}

fn interface(e: &mut Encoder, locs: Locations, i: &Interface) -> Result<()> {
  e.array(6);
  encode_module_name(e, &i.name);
  try_list(e, &i.defs, |e, d| if_def(e, locs, d))?;
  e.list(&i.imports, import);
  own_hashes(e, locs, &i.hash.0.0, &i.tx_hash.0);
  info(e, locs, &i.span);
  Ok(())
}

fn own_hashes(e: &mut Encoder, locs: Locations, hash: &[u8], tx_hash: &[u8]) {
  if locs == Locations::Erased {
    e.bytes(&[]);
    e.bytes(&[]);
  } else {
    e.bytes(hash);
    e.bytes(tx_hash);
  }
}

fn info(e: &mut Encoder, locs: Locations, span: &Span) {
  match locs {
    Locations::Erased => e.null(),
    Locations::Line => e.uint(u64::from(span.start.line)),
    Locations::Span => {
      e.array(2);
      e.text(span.source.as_str());
      e.array(4);
      e.uint(u64::from(span.start.line));
      e.uint(u64::from(span.start.col));
      e.uint(u64::from(span.end.line));
      e.uint(u64::from(span.end.col));
    },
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

fn import(e: &mut Encoder, i: &Import) {
  e.array(3);
  encode_module_name(e, &i.module);
  e.maybe(i.hash.as_ref(), encode_module_hash);
  e.maybe(i.imported.as_ref(), |e, names| e.list(names, |e, n| e.text(n)));
}

fn arg(e: &mut Encoder, locs: Locations, a: &Arg) {
  e.array(3);
  e.text(&a.name);
  e.maybe(a.ty.as_ref(), encode_type);
  info(e, locs, &a.span);
}

fn args(e: &mut Encoder, locs: Locations, args: &[Arg]) {
  e.list(args, |e, a| arg(e, locs, a));
}

fn schema_fields(e: &mut Encoder, locs: Locations, name: &str, s: &Schema, span: &Span) {
  e.array(3);
  e.text(name);
  e.map(s.fields.len());
  for (field, ty) in &s.fields {
    e.text(&field.0);
    encode_type(e, ty);
  }
  info(e, locs, span);
}

fn constant(e: &mut Encoder, locs: Locations, spec: &Arg, value: &ConstValue, span: &Span) -> Result<()> {
  let ConstValue::Value(v) = value else {
    return Err(EncodeError::UnevaluatedConstant(spec.name.to_string()));
  };
  e.array(3);
  arg(e, locs, spec);
  e.tagged(1, 1);
  encode_pact_value(e, v);
  info(e, locs, span);
  Ok(())
}

fn def(e: &mut Encoder, locs: Locations, d: &Def) -> Result<()> {
  match d {
    Def::Defun(d) => {
      e.tagged(0, 1);
      e.array(4);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
      body(e, locs, &d.body)?;
      info(e, locs, &d.span);
    },
    Def::Const(d) => {
      e.tagged(1, 1);
      constant(e, locs, &d.spec, &d.value, &d.span)?;
    },
    Def::Cap(d) => {
      e.tagged(2, 1);
      e.array(5);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
      body(e, locs, &d.body)?;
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
      info(e, locs, &d.span);
    },
    Def::Schema(d) => {
      e.tagged(3, 1);
      schema_fields(e, locs, &d.name, &d.schema, &d.span);
    },
    Def::Table(d) => {
      e.tagged(4, 1);
      e.array(3);
      e.text(&d.name);
      encode_schema(e, &d.schema);
      info(e, locs, &d.span);
    },
    Def::Pact(d) => {
      e.tagged(5, 1);
      e.array(4);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
      try_list(e, &d.steps, |e, s| match s {
        Step::Step(b) => {
          e.tagged(0, 1);
          body(e, locs, b)
        },
        Step::WithRollback(b, r) => {
          e.tagged(1, 2);
          body(e, locs, b)?;
          body(e, locs, r)
        },
      })?;
      info(e, locs, &d.span);
    },
  }
  Ok(())
}

fn if_def(e: &mut Encoder, locs: Locations, d: &IfDef) -> Result<()> {
  match d {
    IfDef::Defun(d) => {
      e.tagged(0, 1);
      e.array(3);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
      info(e, locs, &d.span);
    },
    IfDef::Const(d) => {
      e.tagged(1, 1);
      constant(e, locs, &d.spec, &d.value, &d.span)?;
    },
    IfDef::Cap(d) => {
      e.tagged(2, 1);
      e.array(4);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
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
      info(e, locs, &d.span);
    },
    IfDef::Schema(d) => {
      e.tagged(3, 1);
      schema_fields(e, locs, &d.name, &d.schema, &d.span);
    },
    IfDef::Pact(d) => {
      e.tagged(4, 1);
      e.array(3);
      arg(e, locs, &d.spec);
      args(e, locs, &d.args);
      info(e, locs, &d.span);
    },
  }
  Ok(())
}

fn body(e: &mut Encoder, locs: Locations, b: &Body) -> Result<()> {
  expr(e, locs, b, b.root())
}

fn name(e: &mut Encoder, n: &Name) {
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

fn literal(e: &mut Encoder, lit: &Literal) {
  match lit {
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

fn form(e: &mut Encoder, locs: Locations, arena: &Body, f: &Form) -> Result<()> {
  let (tag, children): (u64, &[ExprId]) = match f {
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
    expr(e, locs, arena, c)?;
  }
  Ok(())
}

fn expr(e: &mut Encoder, locs: Locations, b: &Body, id: ExprId) -> Result<()> {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || expr_inner(e, locs, b, id))
}

fn expr_inner(e: &mut Encoder, locs: Locations, b: &Body, id: ExprId) -> Result<()> {
  match b.expr(id) {
    Expr::Var(n) => {
      e.tagged(0, 2);
      name(e, n);
    },
    Expr::Lam { args: params, body } => {
      e.tagged(1, 3);
      args(e, locs, params);
      expr(e, locs, b, *body)?;
    },
    Expr::Let {
      arg: binder,
      value,
      body,
    } => {
      e.tagged(2, 4);
      arg(e, locs, binder);
      expr(e, locs, b, *value)?;
      expr(e, locs, b, *body)?;
    },
    Expr::App { func, args } => {
      e.tagged(3, 3);
      expr(e, locs, b, *func)?;
      try_list(e, args, |e, a| expr(e, locs, b, *a))?;
    },
    Expr::Sequence(x, y) => {
      e.tagged(4, 3);
      expr(e, locs, b, *x)?;
      expr(e, locs, b, *y)?;
    },
    Expr::Nullary(x) => {
      e.tagged(5, 2);
      expr(e, locs, b, *x)?;
    },
    Expr::Form(f) => {
      e.tagged(6, 2);
      form(e, locs, b, f)?;
    },
    Expr::Builtin(builtin) => {
      e.tagged(7, 2);
      e.uint(u64::from(builtin.ordinal()));
    },
    Expr::HostNative(native) => {
      e.tagged(7, 2);
      e.uint(Builtin::ALL.len() as u64 + u64::from(native.0));
    },
    Expr::Const(lit) => {
      e.tagged(8, 2);
      literal(e, lit);
    },
    Expr::List(items) => {
      e.tagged(9, 2);
      try_list(e, items, |e, x| expr(e, locs, b, *x))?;
    },
    Expr::Object(fields) => {
      e.tagged(10, 2);
      try_list(e, fields, |e, (k, x)| {
        e.array(2);
        e.text(&k.0);
        expr(e, locs, b, *x)
      })?;
    },
  }
  info(e, locs, b.span(id));
  Ok(())
}
