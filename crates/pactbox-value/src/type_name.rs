//! A value's type as the reference names it: `typeof` and argument type
//! errors use different names for some types.

use std::collections::BTreeSet;
use std::fmt;

use crate::names::{ModuleName, QualifiedName};
use crate::types::{PrimType, Type};
use crate::value::PactValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeName<'a> {
  Prim(PrimType),
  List,
  Object,
  /// A module reference and the interfaces it implements.
  ModRef(&'a BTreeSet<ModuleName>),
  CapToken,
  /// A table and its schema's name.
  Table(&'a QualifiedName),
}

impl TypeName<'_> {
  /// The name in `failed to call native function ... with argument(s) of
  /// type(s): ...` errors. A capability token is `closure` there.
  #[must_use]
  pub fn arg_type(&self) -> &'static str {
    match self {
      Self::Prim(p) => prim_name(*p),
      Self::List => "list",
      Self::Object => "object",
      Self::ModRef(_) => "modref",
      Self::CapToken => "closure",
      Self::Table(_) => "table",
    }
  }
}

/// `typeof`'s name: `module{i1, i2}`, `table{m.s}`, `CAPTOKEN`.
impl fmt::Display for TypeName<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Prim(p) => f.write_str(prim_name(*p)),
      Self::List => f.write_str("list"),
      Self::Object => f.write_str("object"),
      Self::ModRef(ifaces) => {
        f.write_str("module{")?;
        for (i, m) in ifaces.iter().enumerate() {
          if i > 0 {
            f.write_str(", ")?;
          }
          write!(f, "{m}")?;
        }
        f.write_str("}")
      },
      Self::CapToken => f.write_str("CAPTOKEN"),
      Self::Table(schema) => write!(f, "table{{{schema}}}"),
    }
  }
}

pub(crate) fn prim_name(p: PrimType) -> &'static str {
  match p {
    PrimType::Integer => "integer",
    PrimType::Decimal => "decimal",
    PrimType::Bool => "bool",
    PrimType::String => "string",
    PrimType::Guard => "guard",
    PrimType::Time => "time",
    PrimType::Unit => "unit",
  }
}

impl PactValue {
  #[must_use]
  pub fn type_name(&self) -> TypeName<'_> {
    match self {
      PactValue::String(_) => TypeName::Prim(PrimType::String),
      PactValue::Integer(_) => TypeName::Prim(PrimType::Integer),
      PactValue::Decimal(_) => TypeName::Prim(PrimType::Decimal),
      PactValue::Bool(_) => TypeName::Prim(PrimType::Bool),
      PactValue::Unit => TypeName::Prim(PrimType::Unit),
      PactValue::Time(_) => TypeName::Prim(PrimType::Time),
      PactValue::Guard(_) => TypeName::Prim(PrimType::Guard),
      PactValue::List(_) => TypeName::List,
      PactValue::Object(_) => TypeName::Object,
      PactValue::ModRef(m) => TypeName::ModRef(&m.implements),
      PactValue::CapToken(_) => TypeName::CapToken,
      PactValue::Table(t) => TypeName::Table(&t.schema.name),
    }
  }
}

/// `renderType`, the form types take in runtime error messages:
/// `[integer]`, `object{m.s}`, `module{i}`, `*`.
impl fmt::Display for Type {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Type::Prim(p) => f.write_str(prim_name(*p)),
      Type::List(t) => write!(f, "[{t}]"),
      Type::AnyList => f.write_str("list"),
      Type::ModRef(ms) => TypeName::ModRef(ms).fmt(f),
      Type::Object(s) => write!(f, "object{{{}}}", s.name),
      Type::AnyObject => f.write_str("object"),
      Type::Table(s) => write!(f, "table{{{}}}", s.name),
      Type::CapToken => f.write_str("CAPTOKEN"),
      Type::Any => f.write_str("*"),
    }
  }
}

#[cfg(test)]
mod tests {
  use crate::render::tests::{dec, int, list, obj, user_guard};
  use crate::value::PactValue;

  // Checked against pact 5.4.1: `typeof`, and the type list of
  // `failed to call native function + with argument(s) of type(s): ...`.
  #[test]
  fn names() {
    let cases = [
      (int(1), "integer", "integer"),
      (dec("1.0"), "decimal", "decimal"),
      (PactValue::Unit, "unit", "unit"),
      (list(vec![]), "list", "list"),
      (obj(vec![]), "object", "object"),
      (user_guard("m.ug", vec![]), "guard", "guard"),
    ];
    for (v, typeof_name, arg_name) in cases {
      assert_eq!(v.type_name().to_string(), typeof_name);
      assert_eq!(v.type_name().arg_type(), arg_name);
    }
  }
}
