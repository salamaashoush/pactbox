//! The types of natives. A native applied to literal arguments can have a
//! sharper type than it has as a value: `(at "f" o)` reads the field `f`,
//! `(select t ['a 'b] p)` returns objects with exactly `a` and `b`.

use std::collections::BTreeMap;

use kda_pact_ir::{Builtin, Expr, ExprId, Span};
use kda_pact_value::{Field, ModuleName};

use crate::Checker;
use crate::expr::Cx;
use crate::ty::{Class, Constraint, Kind, ModRef, Row, Ty};

fn fun(params: Vec<Ty>, ret: Ty) -> Ty {
  Ty::fun(params, ret)
}

fn list(t: Ty) -> Ty {
  Ty::list(t)
}

fn fields(fields: &[(&str, Ty)]) -> BTreeMap<Field, Ty> {
  fields.iter().map(|(k, t)| (Field((*k).into()), t.clone())).collect()
}

fn closed(fs: &[(&str, Ty)]) -> Ty {
  Ty::Object(Row::closed(fields(fs)))
}

/// An object with at least these fields, as natives that describe things
/// return: code may read fields added in later versions.
fn at_least(fs: &[(&str, Ty)]) -> Ty {
  Ty::Object(Row::dynamic(fields(fs)))
}

const INT: Ty = Ty::INTEGER;
const DEC: Ty = Ty::DECIMAL;
const BOOL: Ty = Ty::BOOL;
const STR: Ty = Ty::STRING;
const GUARD: Ty = Ty::GUARD;
const TIME: Ty = Ty::TIME;

/// Natives whose type has no variables.
fn monomorphic(b: Builtin) -> Option<Ty> {
  Some(match b {
    Builtin::Not => fun(vec![BOOL], BOOL),
    Builtin::BitwiseAnd | Builtin::BitwiseOr | Builtin::BitwiseXor | Builtin::BitShift | Builtin::Mod => {
      fun(vec![INT, INT], INT)
    },
    Builtin::BitwiseFlip => fun(vec![INT], INT),
    Builtin::Round | Builtin::Ceiling | Builtin::Floor => fun(vec![DEC], INT),
    Builtin::RoundPrec | Builtin::CeilingPrec | Builtin::FloorPrec => fun(vec![DEC, INT], DEC),
    Builtin::Concat | Builtin::HashKeccak256 => fun(vec![list(STR)], STR),
    Builtin::IntToStr => fun(vec![INT, INT], STR),
    Builtin::StrToInt | Builtin::ReadInteger => fun(vec![STR], INT),
    Builtin::StrToIntBase => fun(vec![INT, STR], INT),
    Builtin::Format => fun(vec![STR, list(Ty::Dyn)], STR),
    Builtin::Enumerate => fun(vec![INT, INT], list(INT)),
    Builtin::EnumerateStepN => fun(vec![INT, INT, INT], list(INT)),
    Builtin::ReadMsgDefault => fun(vec![], Ty::Dyn),
    Builtin::ReadDecimal => fun(vec![STR], DEC),
    Builtin::ReadString
    | Builtin::Base64Encode
    | Builtin::Base64Decode
    | Builtin::TypeOfPrincipal
    | Builtin::DefineKeysetData
    | Builtin::Namespace => fun(vec![STR], STR),
    Builtin::ReadKeyset
    | Builtin::KeysetRefGuard
    | Builtin::CreateModuleGuard
    | Builtin::CreateDefPactGuard
    | Builtin::DescribeKeyset => fun(vec![STR], GUARD),
    Builtin::StrToList => fun(vec![STR], list(STR)),
    Builtin::RequireCapability | Builtin::ComposeCapability | Builtin::EmitEvent => fun(vec![Ty::Cap], BOOL),
    Builtin::InstallCapability => fun(vec![Ty::Cap], STR),
    Builtin::CreateCapabilityGuard | Builtin::CreateCapabilityPactGuard => fun(vec![Ty::Cap], GUARD),
    Builtin::DefineKeySet => fun(vec![STR, GUARD], STR),
    Builtin::TxHash | Builtin::PactId => fun(vec![], STR),
    Builtin::ParseTime => fun(vec![STR, STR], TIME),
    Builtin::FormatTime => fun(vec![STR, TIME], STR),
    Builtin::Time => fun(vec![STR], TIME),
    Builtin::DiffTime => fun(vec![TIME, TIME], DEC),
    Builtin::CreatePrincipal => fun(vec![GUARD], STR),
    Builtin::IsPrincipal | Builtin::EnforceVerifier => fun(vec![STR], BOOL),
    Builtin::ValidatePrincipal => fun(vec![GUARD, STR], BOOL),
    Builtin::StaticRedeploy => fun(vec![STR], Ty::UNIT),
    Builtin::DefineNamespace => fun(vec![STR, GUARD, GUARD], STR),
    Builtin::IsCharset => fun(vec![INT, STR], BOOL),
    Builtin::PoseidonHashHackachain | Builtin::HashPoseidon => fun(vec![list(INT)], INT),
    Builtin::Dec => fun(vec![INT], DEC),
    Builtin::ListModules => fun(vec![], list(STR)),
    Builtin::DescribeModule => fun(
      vec![STR],
      at_least(&[
        ("hash", STR),
        ("interfaces", list(STR)),
        ("name", STR),
        ("code", STR),
        ("tx-hash", STR),
      ]),
    ),
    Builtin::DescribeNamespace => fun(
      vec![STR],
      at_least(&[("admin-guard", GUARD), ("namespace-name", STR), ("user-guard", GUARD)]),
    ),
    Builtin::ChainData => fun(
      vec![],
      closed(&[
        ("chain-id", STR),
        ("block-height", INT),
        ("block-time", TIME),
        ("prev-block-hash", STR),
        ("sender", STR),
        ("gas-limit", INT),
        ("gas-price", DEC),
      ]),
    ),
    Builtin::ZkPairingCheck => fun(
      vec![
        list(closed(&[("x", INT), ("y", INT)])),
        list(closed(&[("x", list(INT)), ("y", list(INT))])),
      ],
      BOOL,
    ),
    Builtin::HyperlaneMessageId => fun(vec![at_least(&[])], STR),
    Builtin::HyperlaneDecodeMessage => fun(
      vec![STR],
      at_least(&[("recipient", GUARD), ("amount", DEC), ("chainId", STR)]),
    ),
    Builtin::HyperlaneEncodeMessage => fun(
      vec![at_least(&[("recipient", STR), ("amount", DEC), ("chainId", STR)])],
      STR,
    ),
    _ => return None,
  })
}

impl Checker<'_> {
  /// The type of native `b` applied to `args` (none when it is used as a
  /// value), with fresh variables and its constraints charged to `span`.
  /// Every native has a type; one missing from every group is `*`, and a
  /// test checks there is none.
  pub(crate) fn native(&mut self, cx: &Cx<'_>, b: Builtin, args: &[ExprId], span: &Span) -> Ty {
    monomorphic(b)
      .or_else(|| self.numeric(b, span))
      .or_else(|| self.collection(b, span))
      .or_else(|| self.object(cx, b, args, span))
      .or_else(|| self.database(cx, b, args, span))
      .or_else(|| self.other(cx, b, args))
      .unwrap_or(Ty::Dyn)
  }

  fn fresh3(&mut self) -> (Ty, Ty, Ty) {
    (self.vars.fresh(), self.vars.fresh(), self.vars.fresh())
  }

  fn constrained(&mut self, native: &'static str, class: Class, span: &Span) -> Ty {
    let a = self.vars.fresh();
    self.require(native, Constraint::Class(class, a.clone()), span);
    a
  }

  fn numeric(&mut self, b: Builtin, span: &Span) -> Option<Ty> {
    let name = b.name();
    Some(match b {
      Builtin::Add => {
        let (a, x, c) = self.fresh3();
        self.require(name, Constraint::Plus(a.clone(), x.clone(), c.clone()), span);
        fun(vec![a, x], c)
      },
      Builtin::Sub | Builtin::Multiply | Builtin::Divide | Builtin::Pow | Builtin::LogBase => {
        let (a, x, c) = self.fresh3();
        self.require(name, Constraint::Arith(a.clone(), x.clone(), c.clone()), span);
        fun(vec![a, x], c)
      },
      Builtin::Negate | Builtin::Abs => {
        let a = self.constrained(name, Class::Num, span);
        fun(vec![a.clone()], a)
      },
      Builtin::Exp | Builtin::Ln | Builtin::Sqrt | Builtin::Hours | Builtin::Minutes | Builtin::Days => {
        let a = self.constrained(name, Class::Num, span);
        fun(vec![a], DEC)
      },
      Builtin::AddTime => {
        let a = self.constrained(name, Class::Num, span);
        fun(vec![TIME, a], TIME)
      },
      Builtin::Eq | Builtin::Neq => {
        let a = self.constrained(name, Class::Value, span);
        let x = self.constrained(name, Class::Value, span);
        self.require(name, Constraint::Same(a.clone(), x.clone()), span);
        fun(vec![a, x], BOOL)
      },
      Builtin::Gt | Builtin::Geq | Builtin::Lt | Builtin::Leq => {
        let a = self.constrained(name, Class::Ord, span);
        fun(vec![a.clone(), a], BOOL)
      },
      _ => return None,
    })
  }

  fn collection(&mut self, b: Builtin, span: &Span) -> Option<Ty> {
    let name = b.name();
    Some(match b {
      Builtin::Length => {
        let a = self.constrained(name, Class::Sized, span);
        fun(vec![a], INT)
      },
      Builtin::Take | Builtin::Drop => {
        let (k, c, r) = self.fresh3();
        self.require(name, Constraint::Take(k.clone(), c.clone(), r.clone()), span);
        fun(vec![k, c], r)
      },
      Builtin::Reverse => {
        let a = self.constrained(name, Class::ListLike, span);
        fun(vec![a.clone()], a)
      },
      Builtin::Contains => {
        let (a, c) = (self.vars.fresh(), self.vars.fresh());
        self.require(name, Constraint::Contains(a.clone(), c.clone()), span);
        fun(vec![a, c], BOOL)
      },
      // Sorting compares literals and times and treats any other pair of
      // values as equal, so any values sort.
      Builtin::Sort | Builtin::Distinct => {
        let a = self.constrained(name, Class::Value, span);
        fun(vec![list(a.clone())], list(a))
      },
      Builtin::Map => {
        let (a, r) = (self.vars.fresh(), self.vars.fresh());
        fun(vec![fun(vec![a.clone()], r.clone()), list(a)], list(r))
      },
      Builtin::Filter => {
        let a = self.vars.fresh();
        fun(vec![fun(vec![a.clone()], BOOL), list(a.clone())], list(a))
      },
      Builtin::Zip => {
        let (a, x, c) = self.fresh3();
        fun(
          vec![fun(vec![a.clone(), x.clone()], c.clone()), list(a), list(x)],
          list(c),
        )
      },
      Builtin::Fold => {
        let (acc, init, a) = self.fresh3();
        self.require(name, Constraint::Widen(init.clone(), acc.clone()), span);
        fun(vec![fun(vec![acc.clone(), a.clone()], acc.clone()), init, list(a)], acc)
      },
      Builtin::MakeList => {
        let a = self.vars.fresh();
        fun(vec![INT, a.clone()], list(a))
      },
      Builtin::Show | Builtin::Hash | Builtin::TypeOf => {
        let a = self.constrained(name, Class::Value, span);
        fun(vec![a], STR)
      },
      Builtin::ReadMsg => {
        let a = self.constrained(name, Class::Value, span);
        fun(vec![STR], a)
      },
      Builtin::EnforceGuard | Builtin::EnforceKeyset => {
        let a = self.constrained(name, Class::EnforceRead, span);
        fun(vec![a], BOOL)
      },
      _ => return None,
    })
  }

  fn object(&mut self, cx: &Cx<'_>, b: Builtin, args: &[ExprId], span: &Span) -> Option<Ty> {
    let field = args.first().and_then(|&a| cx.string_literal(a)).map(Field);
    Some(match (b, field) {
      (Builtin::At, Some(f)) => {
        let t = self.vars.fresh();
        let row = self.object_with(&[f], std::slice::from_ref(&t));
        fun(vec![STR, Ty::Object(row)], t)
      },
      (Builtin::At, None) => {
        let (k, c, r) = self.fresh3();
        self.require(b.name(), Constraint::At(k.clone(), c.clone(), r.clone()), span);
        fun(vec![k, c], r)
      },
      (Builtin::Remove, Some(f)) => {
        let t = self.vars.fresh();
        let rest = self.vars.fresh_var(Kind::Row);
        let input = Row::open(BTreeMap::from([(f, t)]), rest);
        fun(
          vec![STR, Ty::Object(input)],
          Ty::Object(Row::open(BTreeMap::new(), rest)),
        )
      },
      (Builtin::Remove, None) => {
        let input = self.vars.open_row();
        fun(vec![STR, Ty::Object(input)], at_least(&[]))
      },
      (Builtin::Where, Some(f)) => {
        let t = self.vars.fresh();
        let row = self.object_with(&[f], std::slice::from_ref(&t));
        fun(vec![STR, fun(vec![t], BOOL), Ty::Object(row)], BOOL)
      },
      (Builtin::Where, None) => {
        let row = self.vars.open_row();
        fun(vec![STR, fun(vec![Ty::Dyn], BOOL), Ty::Object(row)], BOOL)
      },
      (Builtin::SortObject, _) => {
        let row = match Self::field_literals(cx, args.first()) {
          Some(fs) => {
            let types: Vec<Ty> = fs.iter().map(|_| self.vars.fresh()).collect();
            self.object_with(&fs, &types)
          },
          None => self.vars.open_row(),
        };
        let objs = list(Ty::Object(row));
        fun(vec![list(STR), objs.clone()], objs)
      },
      (Builtin::Bind, _) => {
        let (row, r) = (self.vars.open_row(), self.vars.fresh());
        fun(vec![Ty::Object(row.clone()), fun(vec![Ty::Object(row)], r.clone())], r)
      },
      (Builtin::AndQ | Builtin::OrQ, _) => {
        let a = self.vars.fresh();
        let p = fun(vec![a.clone()], BOOL);
        fun(vec![p.clone(), p, a], BOOL)
      },
      (Builtin::NotQ, _) => {
        let a = self.vars.fresh();
        fun(vec![fun(vec![a.clone()], BOOL), a], BOOL)
      },
      _ => return None,
    })
  }

  fn database(&mut self, cx: &Cx<'_>, b: Builtin, args: &[ExprId], span: &Span) -> Option<Ty> {
    let row = self.vars.open_row();
    let table = Ty::Table(row.clone());
    let o = Ty::Object(row.clone());
    Some(match b {
      Builtin::CreateTable => fun(vec![table], STR),
      Builtin::DescribeTable => fun(vec![table], at_least(&[("type", STR), ("module", STR), ("name", STR)])),
      Builtin::Keys => fun(vec![table], list(STR)),
      Builtin::Read => fun(vec![table, STR], o),
      Builtin::Insert | Builtin::Write => fun(vec![table, STR, o], STR),
      Builtin::Select => fun(vec![table, fun(vec![o.clone()], BOOL)], list(o)),
      Builtin::FoldDb => {
        let r = self.vars.fresh();
        fun(
          vec![table, fun(vec![STR, o.clone()], BOOL), fun(vec![STR, o], r.clone())],
          list(r),
        )
      },
      Builtin::ReadWithFields => {
        let out = self.projection(&row, Self::field_literals(cx, args.get(2)));
        fun(vec![table, STR, list(STR)], out)
      },
      Builtin::SelectWithFields => {
        let out = self.projection(&row, Self::field_literals(cx, args.get(1)));
        fun(vec![table, list(STR), fun(vec![o], BOOL)], list(out))
      },
      Builtin::Update => {
        let part = self.vars.open_row();
        self.require(b.name(), Constraint::SubRow(part.clone(), row), span);
        fun(vec![table, STR, Ty::Object(part)], STR)
      },
      // The default is returned as it is when the row is missing, and
      // defaults are commonly sentinels of other types (`""` for a guard),
      // so only the binding is checked against the schema.
      Builtin::WithDefaultRead => {
        let (default, r) = (self.vars.open_row(), self.vars.fresh());
        fun(vec![table, STR, Ty::Object(default), fun(vec![o], r.clone())], r)
      },
      Builtin::WithRead => {
        let r = self.vars.fresh();
        fun(vec![table, STR, fun(vec![o], r.clone())], r)
      },
      _ => return None,
    })
  }

  /// Defpacts, zero-knowledge points and the natives left.
  fn other(&mut self, cx: &Cx<'_>, b: Builtin, args: &[ExprId]) -> Option<Ty> {
    Some(match b {
      Builtin::Yield => {
        let row = self.yield_row(cx);
        fun(vec![Ty::Object(row.clone())], Ty::Object(row))
      },
      Builtin::YieldToChain => {
        let row = self.yield_row(cx);
        fun(vec![Ty::Object(row.clone()), STR], Ty::Object(row))
      },
      Builtin::Resume => {
        let row = match &cx.pact {
          Some(p) if p.step > 0 => Row::open(BTreeMap::new(), p.yields[p.step - 1]),
          _ => Row::dynamic(BTreeMap::new()),
        };
        let r = self.vars.fresh();
        fun(vec![fun(vec![Ty::Object(row)], r.clone())], r)
      },
      Builtin::ZkScalarMult => {
        let point = self.zk_point(cx, args.first());
        fun(vec![STR, point.clone(), INT], point)
      },
      Builtin::ZkPointAdd => {
        let point = self.zk_point(cx, args.first());
        fun(vec![STR, point.clone(), point.clone()], point)
      },
      Builtin::VerifySPV => {
        let row = self.vars.open_row();
        fun(vec![STR, Ty::Object(row)], at_least(&[]))
      },
      Builtin::AcquireModuleAdmin => {
        let m = Ty::ModRef(ModRef::Var(self.vars.fresh_var(Kind::ModRef)));
        fun(vec![m], STR)
      },
      Builtin::Cond => {
        let a = self.vars.fresh();
        fun(vec![fun(vec![], a.clone())], a)
      },
      Builtin::Continue | Builtin::Identity => {
        let a = self.vars.fresh();
        fun(vec![a.clone()], a)
      },
      Builtin::Compose => {
        let (a, x, c) = self.fresh3();
        fun(vec![fun(vec![a.clone()], x.clone()), fun(vec![x], c.clone()), a], c)
      },
      _ => return None,
    })
  }

  fn object_with(&mut self, fields: &[Field], types: &[Ty]) -> Row {
    let row = fields.iter().cloned().zip(types.iter().cloned()).collect();
    Row::open(row, self.vars.fresh_var(Kind::Row))
  }

  /// The field names of a list literal of strings.
  fn field_literals(cx: &Cx<'_>, id: Option<&ExprId>) -> Option<Vec<Field>> {
    let Expr::List(items) = cx.body.expr(*id?) else {
      return None;
    };
    items.iter().map(|&i| cx.string_literal(i).map(Field)).collect()
  }

  /// A point of the group a literal `"g1"` or `"g2"` names.
  fn zk_point(&mut self, cx: &Cx<'_>, id: Option<&ExprId>) -> Ty {
    let group = id.and_then(|&i| cx.string_literal(i));
    match group.as_deref() {
      Some("g1") => closed(&[("x", INT), ("y", INT)]),
      Some("g2") => closed(&[("x", list(INT)), ("y", list(INT))]),
      _ => Ty::Object(self.vars.open_row()),
    }
  }

  /// The objects of the literal `fields` drawn from a table's `row`, or
  /// objects of unknown fields.
  fn projection(&mut self, row: &Row, fields: Option<Vec<Field>>) -> Ty {
    let Some(fields) = fields else { return at_least(&[]) };
    let types: Vec<Ty> = fields.iter().map(|_| self.vars.fresh()).collect();
    let has = self.object_with(&fields, &types);
    // Both rows are fresh and open, so this cannot clash: a field the
    // table lacks is reported where the table argument is checked.
    let _ = self.vars.unify_row(&has, row);
    Ty::Object(Row::closed(fields.into_iter().zip(types).collect()))
  }

  /// The row a `yield` in the current step produces.
  fn yield_row(&mut self, cx: &Cx<'_>) -> Row {
    match &cx.pact {
      Some(p) => Row::open(BTreeMap::new(), p.yields[p.step]),
      None => self.vars.open_row(),
    }
  }
}

pub(crate) fn interface_names(ifs: &[ModuleName]) -> String {
  let names: Vec<String> = ifs.iter().map(ToString::to_string).collect();
  names.join(", ")
}

#[cfg(test)]
mod tests {
  use kda_pact_ir::{Body, Builtin, Expr, Literal, Span};

  use crate::expr::Cx;
  use crate::ty::Ty;
  use crate::{Checker, ModuleSource};

  struct Nothing;

  impl ModuleSource for Nothing {
    fn module(&self, _: &kda_pact_value::ModuleName) -> Option<kda_pact_ir::ModuleData> {
      None
    }
  }

  #[test]
  fn every_native_has_a_type() {
    let mut body = Body::default();
    let unit = body.alloc(Expr::Const(Literal::Unit), Span::default());
    body.set_root(unit);
    let cx = Cx {
      body: &body,
      locals: Vec::new(),
      pact: None,
    };
    let mut checker = Checker::new(&Nothing);
    for b in Builtin::ALL {
      assert_ne!(checker.native(&cx, b, &[], &Span::default()), Ty::Dyn, "{}", b.name());
    }
  }
}
