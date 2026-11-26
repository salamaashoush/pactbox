//! Types as inference sees them: unification variables, row-typed objects
//! and tables, module references by the interfaces they implement, and the
//! dynamic type `*` that every type is consistent with.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use kda_pact_value::{Field, ModuleName, PrimType, QualifiedName, Schema, Text, Type};

/// A unification variable: an index into the checker's variable table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Tv(pub(crate) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
  Type,
  Row,
  ModRef,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
  /// `*`: a value whose type is only known at run time.
  Dyn,
  Prim(PrimType),
  Var(Tv),
  /// Functions are curried, as natives and user functions can be applied
  /// partially.
  Fun(Box<Ty>, Box<Ty>),
  /// A function of no arguments.
  Nullary(Box<Ty>),
  List(Box<Ty>),
  Object(Row),
  Table(Row),
  ModRef(ModRef),
  Cap,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
  pub(crate) fields: BTreeMap<Field, Ty>,
  pub(crate) tail: Tail,
}

/// What a row holds beyond its listed fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tail {
  /// Nothing: the fields are exactly those listed, as in a schema type or
  /// an object literal.
  Closed,
  /// Fields not yet known.
  Open(Tv),
  /// Any fields at all, as in an unannotated `object`.
  Dyn,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ModRef {
  Var(Tv),
  /// A module reference implementing at least `interfaces`; `module` is
  /// set when the reference is a module named in the code, whose
  /// interfaces are therefore exactly known.
  Known {
    interfaces: BTreeSet<ModuleName>,
    module: Option<ModuleName>,
  },
}

impl Row {
  pub(crate) fn closed(fields: BTreeMap<Field, Ty>) -> Self {
    Self {
      fields,
      tail: Tail::Closed,
    }
  }

  pub(crate) fn dynamic(fields: BTreeMap<Field, Ty>) -> Self {
    Self {
      fields,
      tail: Tail::Dyn,
    }
  }

  pub(crate) fn open(fields: BTreeMap<Field, Ty>, tail: Tv) -> Self {
    Self {
      fields,
      tail: Tail::Open(tail),
    }
  }
}

impl Ty {
  pub(crate) const INTEGER: Self = Self::Prim(PrimType::Integer);
  pub(crate) const DECIMAL: Self = Self::Prim(PrimType::Decimal);
  pub(crate) const BOOL: Self = Self::Prim(PrimType::Bool);
  pub(crate) const STRING: Self = Self::Prim(PrimType::String);
  pub(crate) const GUARD: Self = Self::Prim(PrimType::Guard);
  pub(crate) const TIME: Self = Self::Prim(PrimType::Time);
  pub(crate) const UNIT: Self = Self::Prim(PrimType::Unit);

  pub(crate) fn list(t: Self) -> Self {
    Self::List(Box::new(t))
  }

  /// `a -> b -> ... -> ret`, or `() -> ret` without parameters.
  pub(crate) fn fun(params: Vec<Self>, ret: Self) -> Self {
    if params.is_empty() {
      return Self::Nullary(Box::new(ret));
    }
    params
      .into_iter()
      .rev()
      .fold(ret, |acc, p| Self::Fun(Box::new(p), Box::new(acc)))
  }

  /// Every variable in the type, in order of first appearance.
  pub(crate) fn vars(&self, out: &mut Vec<Tv>) {
    let mut push = |v: Tv| {
      if !out.contains(&v) {
        out.push(v);
      }
    };
    match self {
      Self::Var(v) | Self::ModRef(ModRef::Var(v)) => push(*v),
      Self::Fun(a, b) => {
        a.vars(out);
        b.vars(out);
      },
      Self::Nullary(t) | Self::List(t) => t.vars(out),
      Self::Object(r) | Self::Table(r) => r.vars(out),
      Self::Dyn | Self::Prim(_) | Self::ModRef(ModRef::Known { .. }) | Self::Cap => {},
    }
  }

  /// Replaces variables by `f`, leaving the rest of the type as it is.
  pub(crate) fn map_vars(&self, f: &impl Fn(Tv) -> Option<Tv>) -> Self {
    match self {
      Self::Var(v) => Self::Var(f(*v).unwrap_or(*v)),
      Self::ModRef(ModRef::Var(v)) => Self::ModRef(ModRef::Var(f(*v).unwrap_or(*v))),
      Self::Fun(a, b) => Self::Fun(Box::new(a.map_vars(f)), Box::new(b.map_vars(f))),
      Self::Nullary(t) => Self::Nullary(Box::new(t.map_vars(f))),
      Self::List(t) => Self::List(Box::new(t.map_vars(f))),
      Self::Object(r) => Self::Object(r.map_vars(f)),
      Self::Table(r) => Self::Table(r.map_vars(f)),
      Self::Dyn | Self::Prim(_) | Self::ModRef(ModRef::Known { .. }) | Self::Cap => self.clone(),
    }
  }
}

impl Ty {
  /// The type as an annotation would write it, when it is fully known: no
  /// variable, no `*`, no open row, not a function.
  pub(crate) fn ground(&self) -> Option<Type> {
    Some(match self {
      Self::Prim(p) => Type::Prim(*p),
      Self::List(t) => Type::List(Box::new(t.ground()?)),
      Self::Object(r) => Type::Object(r.ground()?),
      Self::Table(r) => Type::Table(r.ground()?),
      Self::ModRef(ModRef::Known { interfaces, .. }) => Type::ModRef(interfaces.clone()),
      Self::Cap => Type::CapToken,
      Self::Dyn | Self::Var(_) | Self::ModRef(ModRef::Var(_)) | Self::Fun(..) | Self::Nullary(_) => return None,
    })
  }

  /// A function type's parameters and result; a non-function is a result
  /// with no parameters.
  pub(crate) fn params_and_result(&self) -> (Vec<&Self>, &Self) {
    let mut params = Vec::new();
    let mut t = self;
    loop {
      match t {
        Self::Fun(a, b) => {
          params.push(&**a);
          t = b;
        },
        Self::Nullary(r) => return (params, r),
        _ => return (params, t),
      }
    }
  }
}

impl Row {
  /// A closed row as an unnamed schema.
  fn ground(&self) -> Option<Schema> {
    if self.tail != Tail::Closed {
      return None;
    }
    let fields = self
      .fields
      .iter()
      .map(|(k, t)| Some((k.clone(), t.ground()?)))
      .collect::<Option<_>>()?;
    Some(Schema {
      name: QualifiedName {
        name: Text::default(),
        module: ModuleName::new("", None),
      },
      fields,
    })
  }
}

impl Row {
  pub(crate) fn vars(&self, out: &mut Vec<Tv>) {
    for t in self.fields.values() {
      t.vars(out);
    }
    if let Tail::Open(v) = self.tail
      && !out.contains(&v)
    {
      out.push(v);
    }
  }

  pub(crate) fn map_vars(&self, f: &impl Fn(Tv) -> Option<Tv>) -> Self {
    Self {
      fields: self.fields.iter().map(|(k, t)| (k.clone(), t.map_vars(f))).collect(),
      tail: match self.tail {
        Tail::Open(v) => Tail::Open(f(v).unwrap_or(v)),
        t => t,
      },
    }
  }
}

/// Type classes over a single type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
  /// `integer` or `decimal`.
  Num,
  /// Comparable with `<` and friends.
  Ord,
  /// A value rather than a function; values can be compared with `=`,
  /// shown, hashed and stored.
  Value,
  /// `string` or a list: what `reverse`, `take` and `drop` work on.
  ListLike,
  /// `string`, a list or an object: what `length` measures.
  Sized,
  /// A guard, or a keyset name.
  EnforceRead,
}

/// Constraints solved once enough of their types are known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Constraint {
  Class(Class, Ty),
  /// `-`, `*`, `/`, `^`, `log`: integers and decimals mix, and the result
  /// is a decimal unless both operands are integers.
  Arith(Ty, Ty, Ty),
  /// `+`: arithmetic, or concatenation of strings, lists or objects.
  Plus(Ty, Ty, Ty),
  /// The first row's fields are among the second's, with the same types:
  /// the partial object `update` writes.
  SubRow(Row, Row),
  /// `fold`'s initial value: of the accumulator's type, or an integer
  /// where the accumulator is a decimal, as in `(fold (+) 0 amounts)`.
  Widen(Ty, Ty),
  /// `=` and `!=`: values of one type, as values of different types are
  /// never equal.
  Same(Ty, Ty),
  /// `contains`: a string in a string, a field name in an object, or an
  /// element in a list.
  Contains(Ty, Ty),
  /// `at` with a computed key: an integer index into a list, or a field
  /// name into an object.
  At(Ty, Ty, Ty),
  /// `take` and `drop`: a count on a string or list, or a list of field
  /// names on an object.
  Take(Ty, Ty, Ty),
}

impl Constraint {
  pub(crate) fn vars(&self, out: &mut Vec<Tv>) {
    match self {
      Self::Class(_, t) => t.vars(out),
      Self::Arith(a, b, c) | Self::Plus(a, b, c) | Self::At(a, b, c) | Self::Take(a, b, c) => {
        a.vars(out);
        b.vars(out);
        c.vars(out);
      },
      Self::SubRow(a, b) => {
        a.vars(out);
        b.vars(out);
      },
      Self::Contains(a, b) | Self::Same(a, b) | Self::Widen(a, b) => {
        a.vars(out);
        b.vars(out);
      },
    }
  }

  pub(crate) fn map_vars(&self, f: &impl Fn(Tv) -> Option<Tv>) -> Self {
    match self {
      Self::Class(c, t) => Self::Class(*c, t.map_vars(f)),
      Self::Arith(a, b, c) => Self::Arith(a.map_vars(f), b.map_vars(f), c.map_vars(f)),
      Self::Plus(a, b, c) => Self::Plus(a.map_vars(f), b.map_vars(f), c.map_vars(f)),
      Self::At(a, b, c) => Self::At(a.map_vars(f), b.map_vars(f), c.map_vars(f)),
      Self::Take(a, b, c) => Self::Take(a.map_vars(f), b.map_vars(f), c.map_vars(f)),
      Self::SubRow(a, b) => Self::SubRow(a.map_vars(f), b.map_vars(f)),
      Self::Contains(a, b) => Self::Contains(a.map_vars(f), b.map_vars(f)),
      Self::Same(a, b) => Self::Same(a.map_vars(f), b.map_vars(f)),
      Self::Widen(a, b) => Self::Widen(a.map_vars(f), b.map_vars(f)),
    }
  }
}

/// A definition's type, quantified over the variables it does not fix and
/// qualified by the constraints on them.
#[derive(Clone, Debug)]
pub(crate) struct Scheme {
  pub(crate) vars: Vec<(Tv, Kind)>,
  pub(crate) constraints: Vec<(&'static str, Constraint)>,
  pub(crate) ty: Ty,
  /// A defpact's type when called from step `i` of another defpact, which
  /// runs its own step `i` and returns that step's value. Empty for
  /// anything else.
  pub(crate) steps: Vec<Ty>,
}

impl Scheme {
  pub(crate) fn mono(ty: Ty) -> Self {
    Self {
      vars: Vec::new(),
      constraints: Vec::new(),
      ty,
      steps: Vec::new(),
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

/// Renders fully resolved types, naming variables `'a`, `'b`, ... in the
/// order they are first printed, so one message names each variable once.
#[derive(Default)]
pub(crate) struct Printer {
  names: Vec<Tv>,
}

impl Printer {
  fn var(&mut self, v: Tv) -> String {
    let i = self.names.iter().position(|n| *n == v).unwrap_or_else(|| {
      self.names.push(v);
      self.names.len() - 1
    });
    let letter = char::from(b'a' + u8::try_from(i % 26).unwrap_or(0));
    if i < 26 {
      format!("'{letter}")
    } else {
      format!("'{letter}{}", i / 26)
    }
  }

  pub(crate) fn ty(&mut self, t: &Ty) -> String {
    match t {
      Ty::Dyn => "*".to_owned(),
      Ty::Prim(p) => prim_name(*p).to_owned(),
      Ty::Var(v) => self.var(*v),
      Ty::Fun(..) => {
        let mut out = String::new();
        let mut cur = t;
        while let Ty::Fun(a, b) = cur {
          let a = if matches!(**a, Ty::Fun(..) | Ty::Nullary(_)) {
            format!("({})", self.ty(a))
          } else {
            self.ty(a)
          };
          let _ = write!(out, "{a} -> ");
          cur = b;
        }
        out.push_str(&self.ty(cur));
        out
      },
      Ty::Nullary(r) => format!("() -> {}", self.ty(r)),
      Ty::List(e) => format!("[{}]", self.ty(e)),
      Ty::Object(r) => format!("object{{{}}}", self.row(r)),
      Ty::Table(r) => format!("table{{{}}}", self.row(r)),
      Ty::ModRef(ModRef::Var(v)) => format!("module{{{}}}", self.var(*v)),
      Ty::ModRef(ModRef::Known { interfaces, .. }) => {
        let names: Vec<String> = interfaces.iter().map(ToString::to_string).collect();
        format!("module{{{}}}", names.join(", "))
      },
      Ty::Cap => "capability".to_owned(),
    }
  }

  pub(crate) fn row(&mut self, r: &Row) -> String {
    let mut parts: Vec<String> = r
      .fields
      .iter()
      .map(|(k, t)| format!("{}:{}", k.0, self.ty(t)))
      .collect();
    match r.tail {
      Tail::Closed => {},
      Tail::Open(v) => parts.push(format!("..{}", self.var(v))),
      Tail::Dyn => parts.push("*".to_owned()),
    }
    parts.join(", ")
  }
}

pub(crate) fn field_list(fields: &[Field]) -> String {
  let names: Vec<String> = fields.iter().map(|f| format!("`{}`", f.0)).collect();
  names.join(", ")
}
