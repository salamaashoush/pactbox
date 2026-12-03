//! Hash-consed SMT terms. The symbolic evaluator builds terms here and
//! never SMT text; constructors fold constants and trivial forms, so most
//! arithmetic on literals and most branches on known conditions never reach
//! the solver.

use std::collections::HashMap;

use kda_pact_num::Integer;
use kda_pact_value::Text;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Sort {
  Bool,
  Int,
  /// Prime finite field `(_ FiniteField <p>)`.
  Field(Integer),
  Str,
  /// Guards are opaque: an uninterpreted sort, so no arithmetic relates
  /// unrelated guards.
  Guard,
  Seq(Box<Sort>),
  Array(Box<Sort>, Box<Sort>),
  /// A lambda's: an array indexed by its parameters.
  Fun(Vec<Sort>, Box<Sort>),
  /// An object as one value: a datatype with one constructor whose
  /// fields are the object's, in name order.
  Rec(Vec<(Text, Sort)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TermId(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FunId(u32);

impl TermId {
  pub(crate) fn index(self) -> usize {
    self.0 as usize
  }
}

impl FunId {
  pub(crate) fn index(self) -> usize {
    self.0 as usize
  }
}

/// A declared constant or uninterpreted function.
#[derive(Clone, Debug)]
pub(crate) struct FunDecl {
  pub(crate) name: String,
  pub(crate) params: Vec<Sort>,
  pub(crate) result: Sort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Op {
  Not,
  And,
  Or,
  Implies,
  Ite,
  Eq,
  Add,
  Sub,
  Neg,
  Mul,
  /// SMT-LIB `div` and `mod`: Euclidean, so floor division only for a
  /// positive divisor.
  Div,
  Mod,
  Abs,
  Lt,
  Le,
  StrConcat,
  StrLen,
  /// `str.substr s offset length`.
  StrSubstr,
  /// `str.contains haystack needle`.
  StrContains,
  StrPrefixOf,
  /// `str.suffixof suffix s`.
  StrSuffixOf,
  StrToInt,
  IntToStr,
  StrLt,
  StrLe,
  /// Every character of the string is at most this code point.
  StrMaxChar(u32),
  /// The string is a single-key principal: `k:` and 64 lower-case hex
  /// digits.
  KeyPrincipal,
  SeqUnit,
  SeqConcat,
  SeqLen,
  SeqNth,
  /// `seq.extract s offset length`.
  SeqExtract,
  SeqContains,
  Select,
  Store,
  /// An array mapping every index to its argument; the node's sort names
  /// the index sort.
  ConstArray,
  /// The record of the node's sort from its fields.
  Mk,
  /// A record's field, by position.
  Field(u32),
  /// `seq.map f s`.
  SeqMap,
  /// `seq.foldl f init s`.
  SeqFoldl,
  /// Finite-field addition `ff.add`.
  FfAdd,
  /// Finite-field multiplication `ff.mul`.
  FfMul,
  /// Finite-field negation `ff.neg`.
  FfNeg,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Node {
  Bool(bool),
  Int(Integer),
  /// Finite-field literal `#f<value>m<modulus>` normalized to `[0, modulus)`.
  Ff {
    value: Integer,
    modulus: Integer,
  },
  Str(Text),
  EmptySeq(Sort),
  /// A declared constant, or an uninterpreted function applied.
  App(FunId, Vec<TermId>),
  /// A quantified variable, numbered per arena.
  Bound(u32, Sort),
  Op(Op, Vec<TermId>),
  Quant {
    forall: bool,
    vars: Vec<(u32, Sort)>,
    body: TermId,
  },
  Lambda {
    vars: Vec<(u32, Sort)>,
    body: TermId,
  },
}

#[derive(Default)]
pub(crate) struct Terms {
  nodes: Vec<Node>,
  sorts: Vec<Sort>,
  /// Whether the term mentions a quantified variable.
  open: Vec<bool>,
  index: HashMap<Node, TermId>,
  funs: Vec<FunDecl>,
  fun_index: HashMap<String, FunId>,
  next_bound: u32,
  lambdas: bool,
}

impl Terms {
  pub(crate) fn node(&self, t: TermId) -> &Node {
    &self.nodes[t.0 as usize]
  }

  pub(crate) fn sort(&self, t: TermId) -> &Sort {
    &self.sorts[t.0 as usize]
  }

  pub(crate) fn is_open(&self, t: TermId) -> bool {
    self.open[t.0 as usize]
  }

  pub(crate) fn len(&self) -> usize {
    self.nodes.len()
  }

  pub(crate) fn fun(&self, f: FunId) -> &FunDecl {
    &self.funs[f.0 as usize]
  }

  pub(crate) fn fun_count(&self) -> usize {
    self.funs.len()
  }

  fn intern(&mut self, node: Node, sort: Sort) -> TermId {
    if let Some(&t) = self.index.get(&node) {
      return t;
    }
    let open = match &node {
      Node::Bound(..) => true,
      Node::App(_, args) | Node::Op(_, args) => args.iter().any(|a| self.is_open(*a)),
      Node::Quant { body, vars, .. } | Node::Lambda { body, vars } => self.mentions_other(*body, vars),
      Node::Bool(_) | Node::Int(_) | Node::Ff { .. } | Node::Str(_) | Node::EmptySeq(_) => false,
    };
    let id = TermId(u32::try_from(self.nodes.len()).unwrap_or(u32::MAX));
    self.nodes.push(node.clone());
    self.sorts.push(sort);
    self.open.push(open);
    self.index.insert(node, id);
    id
  }

  /// Whether `t` mentions a quantified variable other than `vars`.
  fn mentions_other(&self, t: TermId, vars: &[(u32, Sort)]) -> bool {
    if !self.is_open(t) {
      return false;
    }
    match self.node(t) {
      Node::Bound(v, _) => !vars.iter().any(|(w, _)| w == v),
      Node::App(_, args) | Node::Op(_, args) => args.iter().any(|a| self.mentions_other(*a, vars)),
      Node::Quant { body, vars: inner, .. } | Node::Lambda { body, vars: inner } => {
        let mut all = vars.to_vec();
        all.extend(inner.iter().cloned());
        self.mentions_other(*body, &all)
      },
      _ => false,
    }
  }

  /// Whether any term is a lambda (a sequence map or fold, a key set).
  pub(crate) fn has_lambdas(&self) -> bool {
    self.lambdas
  }

  /// Whether `t` mentions the bound variable `v`.
  pub(crate) fn mentions(&self, t: TermId, v: TermId) -> bool {
    let Node::Bound(n, _) = self.node(v) else { return false };
    let n = *n;
    let mut stack = vec![t];
    while let Some(t) = stack.pop() {
      if !self.is_open(t) {
        continue;
      }
      match self.node(t) {
        Node::Bound(m, _) if *m == n => return true,
        Node::App(_, args) | Node::Op(_, args) => stack.extend(args.iter().copied()),
        Node::Quant { body, .. } | Node::Lambda { body, .. } => stack.push(*body),
        _ => {},
      }
    }
    false
  }

  /// Declares (once) a function by name.
  pub(crate) fn declare(&mut self, name: &str, params: Vec<Sort>, result: Sort) -> FunId {
    if let Some(&f) = self.fun_index.get(name) {
      return f;
    }
    let f = FunId(u32::try_from(self.funs.len()).unwrap_or(u32::MAX));
    self.funs.push(FunDecl {
      name: name.to_owned(),
      params,
      result,
    });
    self.fun_index.insert(name.to_owned(), f);
    f
  }

  /// A fresh constant whose name starts with `hint`.
  pub(crate) fn fresh(&mut self, hint: &str, sort: Sort) -> TermId {
    let name = format!("{}_{}", sanitize(hint), self.funs.len());
    let f = self.declare(&name, Vec::new(), sort);
    self.app(f, Vec::new())
  }

  pub(crate) fn app(&mut self, f: FunId, args: Vec<TermId>) -> TermId {
    let sort = self.funs[f.0 as usize].result.clone();
    self.intern(Node::App(f, args), sort)
  }

  pub(crate) fn bound(&mut self, sort: Sort) -> TermId {
    let v = self.next_bound;
    self.next_bound += 1;
    self.intern(Node::Bound(v, sort.clone()), sort)
  }

  pub(crate) fn quant(&mut self, forall: bool, vars: &[TermId], body: TermId) -> TermId {
    if vars.is_empty() {
      return body;
    }
    let vars: Vec<(u32, Sort)> = vars
      .iter()
      .filter_map(|v| match self.node(*v) {
        Node::Bound(n, s) => Some((*n, s.clone())),
        _ => None,
      })
      .collect();
    if let Some(b) = self.as_bool(body) {
      return self.bool(b);
    }
    self.intern(Node::Quant { forall, vars, body }, Sort::Bool)
  }

  /// The record of sort `sort` (a `Sort::Rec`) with these fields.
  pub(crate) fn mk(&mut self, sort: Sort, fields: Vec<TermId>) -> TermId {
    self.intern(Node::Op(Op::Mk, fields), sort)
  }

  /// Field `i` of a record.
  pub(crate) fn field(&mut self, r: TermId, i: usize) -> TermId {
    if let Node::Op(Op::Mk, args) = self.node(r)
      && let Some(a) = args.get(i)
    {
      return *a;
    }
    let Sort::Rec(fields) = self.sort(r).clone() else {
      return r;
    };
    let sort = fields.get(i).map_or(Sort::Bool, |(_, s)| s.clone());
    self.intern(Node::Op(Op::Field(u32::try_from(i).unwrap_or(u32::MAX)), vec![r]), sort)
  }

  /// `(lambda (vars) body)`.
  pub(crate) fn lambda(&mut self, vars: &[TermId], body: TermId) -> TermId {
    let vars: Vec<(u32, Sort)> = vars
      .iter()
      .filter_map(|v| match self.node(*v) {
        Node::Bound(n, s) => Some((*n, s.clone())),
        _ => None,
      })
      .collect();
    let sort = Sort::Fun(
      vars.iter().map(|(_, s)| s.clone()).collect(),
      Box::new(self.sort(body).clone()),
    );
    self.lambdas = true;
    self.intern(Node::Lambda { vars, body }, sort)
  }

  /// `f` applied to each element of `s`, for a one-parameter lambda `f`.
  pub(crate) fn seq_map(&mut self, f: TermId, s: TermId) -> TermId {
    let Sort::Fun(_, r) = self.sort(f).clone() else {
      return s;
    };
    self.intern(Node::Op(Op::SeqMap, vec![f, s]), Sort::Seq(r))
  }

  /// `f` folded from the left over `s` from `init`, for a two-parameter
  /// lambda `f`.
  pub(crate) fn seq_foldl(&mut self, f: TermId, init: TermId, s: TermId) -> TermId {
    let sort = self.sort(init).clone();
    self.intern(Node::Op(Op::SeqFoldl, vec![f, init, s]), sort)
  }

  pub(crate) fn bool(&mut self, b: bool) -> TermId {
    self.intern(Node::Bool(b), Sort::Bool)
  }

  pub(crate) fn tru(&mut self) -> TermId {
    self.bool(true)
  }

  pub(crate) fn fls(&mut self) -> TermId {
    self.bool(false)
  }

  pub(crate) fn int(&mut self, i: Integer) -> TermId {
    self.intern(Node::Int(i), Sort::Int)
  }

  pub(crate) fn small(&mut self, i: i64) -> TermId {
    self.int(Integer::from(i))
  }

  /// A finite-field literal normalized into `[0, modulus)`.
  pub(crate) fn ff(&mut self, value: Integer, modulus: Integer) -> TermId {
    let normalized = if modulus.signum() > 0 {
      value.mod_floor(&modulus).unwrap_or(value)
    } else {
      value
    };
    self.intern(
      Node::Ff {
        value: normalized,
        modulus: modulus.clone(),
      },
      Sort::Field(modulus),
    )
  }

  pub(crate) fn str(&mut self, s: &str) -> TermId {
    self.intern(Node::Str(Text::from(s)), Sort::Str)
  }

  pub(crate) fn empty_seq(&mut self, elem: Sort) -> TermId {
    self.intern(Node::EmptySeq(elem.clone()), Sort::Seq(Box::new(elem)))
  }

  pub(crate) fn as_bool(&self, t: TermId) -> Option<bool> {
    match self.node(t) {
      Node::Bool(b) => Some(*b),
      _ => None,
    }
  }

  pub(crate) fn as_int(&self, t: TermId) -> Option<&Integer> {
    match self.node(t) {
      Node::Int(i) => Some(i),
      _ => None,
    }
  }

  pub(crate) fn as_ff(&self, t: TermId) -> Option<(&Integer, &Integer)> {
    match self.node(t) {
      Node::Ff { value, modulus } => Some((value, modulus)),
      _ => None,
    }
  }

  pub(crate) fn as_str(&self, t: TermId) -> Option<&str> {
    match self.node(t) {
      Node::Str(s) => Some(s),
      _ => None,
    }
  }

  fn op(&mut self, op: Op, args: Vec<TermId>, sort: Sort) -> TermId {
    self.intern(Node::Op(op, args), sort)
  }

  // Booleans.

  pub(crate) fn not(&mut self, a: TermId) -> TermId {
    if let Some(b) = self.as_bool(a) {
      return self.bool(!b);
    }
    if let Node::Op(Op::Not, args) = self.node(a) {
      return args[0];
    }
    self.op(Op::Not, vec![a], Sort::Bool)
  }

  pub(crate) fn and(&mut self, a: TermId, b: TermId) -> TermId {
    self.and_all(&[a, b])
  }

  pub(crate) fn or(&mut self, a: TermId, b: TermId) -> TermId {
    self.or_all(&[a, b])
  }

  pub(crate) fn and_all(&mut self, items: &[TermId]) -> TermId {
    self.junction(Op::And, items)
  }

  pub(crate) fn or_all(&mut self, items: &[TermId]) -> TermId {
    self.junction(Op::Or, items)
  }

  fn junction(&mut self, op: Op, items: &[TermId]) -> TermId {
    let unit = op == Op::And;
    let mut flat: Vec<TermId> = Vec::with_capacity(items.len());
    let mut stack: Vec<TermId> = items.iter().rev().copied().collect();
    while let Some(t) = stack.pop() {
      match self.as_bool(t) {
        Some(b) if b == unit => continue,
        Some(_) => return self.bool(!unit),
        None => {},
      }
      if let Node::Op(o, args) = self.node(t)
        && *o == op
      {
        stack.extend(args.iter().rev().copied());
        continue;
      }
      if !flat.contains(&t) {
        flat.push(t);
      }
    }
    match flat.len() {
      0 => self.bool(unit),
      1 => flat[0],
      _ => self.op(op, flat, Sort::Bool),
    }
  }

  pub(crate) fn implies(&mut self, a: TermId, b: TermId) -> TermId {
    match (self.as_bool(a), self.as_bool(b)) {
      (Some(false), _) | (_, Some(true)) => self.tru(),
      (Some(true), _) => b,
      (_, Some(false)) => self.not(a),
      _ if a == b => self.tru(),
      _ => self.op(Op::Implies, vec![a, b], Sort::Bool),
    }
  }

  pub(crate) fn ite(&mut self, c: TermId, a: TermId, b: TermId) -> TermId {
    if let Some(v) = self.as_bool(c) {
      return if v { a } else { b };
    }
    if a == b {
      return a;
    }
    if *self.sort(a) == Sort::Bool {
      match (self.as_bool(a), self.as_bool(b)) {
        (Some(true), Some(false)) => return c,
        (Some(false), Some(true)) => return self.not(c),
        (Some(true), None) => return self.or(c, b),
        (Some(false), None) => {
          let n = self.not(c);
          return self.and(n, b);
        },
        (None, Some(false)) => return self.and(c, a),
        (None, Some(true)) => {
          let n = self.not(c);
          return self.or(n, a);
        },
        _ => {},
      }
    }
    let sort = self.sort(a).clone();
    self.op(Op::Ite, vec![c, a, b], sort)
  }

  pub(crate) fn eq(&mut self, a: TermId, b: TermId) -> TermId {
    if a == b {
      return self.tru();
    }
    let literal = |n: &Node| {
      matches!(
        n,
        Node::Bool(_) | Node::Int(_) | Node::Ff { .. } | Node::Str(_) | Node::EmptySeq(_)
      )
    };
    if literal(self.node(a)) && literal(self.node(b)) {
      return self.fls();
    }
    if *self.sort(a) == Sort::Bool {
      match (self.as_bool(a), self.as_bool(b)) {
        (Some(true), _) => return b,
        (_, Some(true)) => return a,
        (Some(false), _) => return self.not(b),
        (_, Some(false)) => return self.not(a),
        _ => {},
      }
    }
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    self.op(Op::Eq, vec![a, b], Sort::Bool)
  }

  // Integers.

  pub(crate) fn add(&mut self, a: TermId, b: TermId) -> TermId {
    match (self.as_int(a), self.as_int(b)) {
      (Some(x), Some(y)) => {
        let sum = x + y;
        self.int(sum)
      },
      (Some(x), _) if x.is_zero() => b,
      (_, Some(y)) if y.is_zero() => a,
      _ => self.op(Op::Add, vec![a, b], Sort::Int),
    }
  }

  pub(crate) fn sub(&mut self, a: TermId, b: TermId) -> TermId {
    match (self.as_int(a), self.as_int(b)) {
      (Some(x), Some(y)) => {
        let difference = x - y;
        self.int(difference)
      },
      (_, Some(y)) if y.is_zero() => a,
      _ if a == b => self.small(0),
      _ => self.op(Op::Sub, vec![a, b], Sort::Int),
    }
  }

  pub(crate) fn neg(&mut self, a: TermId) -> TermId {
    if let Some(x) = self.as_int(a) {
      let r = -x;
      return self.int(r);
    }
    self.op(Op::Neg, vec![a], Sort::Int)
  }

  pub(crate) fn mul(&mut self, a: TermId, b: TermId) -> TermId {
    match (self.as_int(a), self.as_int(b)) {
      (Some(x), Some(y)) => {
        let product = x * y;
        self.int(product)
      },
      (Some(x), _) | (_, Some(x)) if x.is_zero() => self.small(0),
      (Some(x), _) if *x == Integer::ONE => b,
      (_, Some(y)) if *y == Integer::ONE => a,
      _ => self.op(Op::Mul, vec![a, b], Sort::Int),
    }
  }

  /// Euclidean division; the caller guarantees a non-zero divisor where it
  /// matters.
  pub(crate) fn div(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_int(a), self.as_int(b))
      && y.signum() > 0
      && let Some(r) = x.div_floor(y)
    {
      return self.int(r);
    }
    if let Some(y) = self.as_int(b)
      && *y == Integer::ONE
    {
      return a;
    }
    self.op(Op::Div, vec![a, b], Sort::Int)
  }

  /// Euclidean remainder.
  pub(crate) fn rem(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_int(a), self.as_int(b))
      && y.signum() > 0
      && let Some(r) = x.mod_floor(y)
    {
      return self.int(r);
    }
    self.op(Op::Mod, vec![a, b], Sort::Int)
  }

  pub(crate) fn abs(&mut self, a: TermId) -> TermId {
    if let Some(x) = self.as_int(a) {
      let r = x.abs();
      return self.int(r);
    }
    self.op(Op::Abs, vec![a], Sort::Int)
  }

  pub(crate) fn lt(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_int(a), self.as_int(b)) {
      let r = x < y;
      return self.bool(r);
    }
    if a == b {
      return self.fls();
    }
    self.op(Op::Lt, vec![a, b], Sort::Bool)
  }

  pub(crate) fn le(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_int(a), self.as_int(b)) {
      let r = x <= y;
      return self.bool(r);
    }
    if a == b {
      return self.tru();
    }
    self.op(Op::Le, vec![a, b], Sort::Bool)
  }

  pub(crate) fn gt(&mut self, a: TermId, b: TermId) -> TermId {
    self.lt(b, a)
  }

  pub(crate) fn ge(&mut self, a: TermId, b: TermId) -> TermId {
    self.le(b, a)
  }

  pub(crate) fn min(&mut self, a: TermId, b: TermId) -> TermId {
    let c = self.le(a, b);
    self.ite(c, a, b)
  }

  /// Floor division, as Haskell's `div`: SMT-LIB's is Euclidean, which
  /// agrees for positive divisors.
  pub(crate) fn floor_div(&mut self, a: TermId, b: TermId) -> TermId {
    if let Some(y) = self.as_int(b)
      && y.signum() > 0
    {
      return self.div(a, b);
    }
    let zero = self.small(0);
    let pos = self.gt(b, zero);
    let q = self.div(a, b);
    let na = self.neg(a);
    let nb = self.neg(b);
    let q2 = self.div(na, nb);
    self.ite(pos, q, q2)
  }

  /// Haskell's `mod`, with the divisor's sign.
  pub(crate) fn floor_mod(&mut self, a: TermId, b: TermId) -> TermId {
    let q = self.floor_div(a, b);
    let p = self.mul(b, q);
    self.sub(a, p)
  }

  // Finite fields.

  pub(crate) fn ff_add(&mut self, lhs: TermId, rhs: TermId) -> TermId {
    let sort = self.sort(lhs).clone();
    match (self.as_ff(lhs), self.as_ff(rhs)) {
      (Some((x, px)), Some((y, py))) if px == py => {
        let sum = x + y;
        let modulus = px.clone();
        self.ff(sum, modulus)
      },
      (Some((x, _)), _) if x.is_zero() => rhs,
      (_, Some((y, _))) if y.is_zero() => lhs,
      _ => self.op(Op::FfAdd, vec![lhs, rhs], sort),
    }
  }

  pub(crate) fn ff_mul(&mut self, lhs: TermId, rhs: TermId) -> TermId {
    let sort = self.sort(lhs).clone();
    match (self.as_ff(lhs), self.as_ff(rhs)) {
      (Some((x, px)), Some((y, py))) if px == py => {
        let prod = x * y;
        let modulus = px.clone();
        self.ff(prod, modulus)
      },
      (Some((x, px)), _) | (_, Some((x, px))) if x.is_zero() => {
        let modulus = px.clone();
        self.ff(Integer::ZERO, modulus)
      },
      (Some((x, _)), _) if *x == Integer::ONE => rhs,
      (_, Some((y, _))) if *y == Integer::ONE => lhs,
      _ => self.op(Op::FfMul, vec![lhs, rhs], sort),
    }
  }

  pub(crate) fn ff_neg(&mut self, a: TermId) -> TermId {
    if let Some((x, p)) = self.as_ff(a) {
      let neg = -x;
      let p = p.clone();
      return self.ff(neg, p);
    }
    if let Node::Op(Op::FfNeg, args) = self.node(a) {
      return args[0];
    }
    let sort = self.sort(a).clone();
    self.op(Op::FfNeg, vec![a], sort)
  }

  pub(crate) fn ff_sub(&mut self, a: TermId, b: TermId) -> TermId {
    if a == b
      && let Sort::Field(p) = self.sort(a).clone()
    {
      return self.ff(Integer::ZERO, p);
    }
    let nb = self.ff_neg(b);
    self.ff_add(a, nb)
  }

  // Strings.

  pub(crate) fn str_concat(&mut self, a: TermId, b: TermId) -> TermId {
    match (self.as_str(a), self.as_str(b)) {
      (Some(x), Some(y)) => {
        let joined = format!("{x}{y}");
        self.str(&joined)
      },
      (Some(""), _) => b,
      (_, Some("")) => a,
      _ => self.op(Op::StrConcat, vec![a, b], Sort::Str),
    }
  }

  pub(crate) fn str_len(&mut self, a: TermId) -> TermId {
    if let Some(s) = self.as_str(a) {
      let n = i64::try_from(s.chars().count()).unwrap_or(i64::MAX);
      return self.small(n);
    }
    self.op(Op::StrLen, vec![a], Sort::Int)
  }

  pub(crate) fn str_substr(&mut self, s: TermId, offset: TermId, len: TermId) -> TermId {
    if let (Some(text), Some(from), Some(count)) = (self.as_str(s), self.as_int(offset), self.as_int(len))
      && let (Some(from), Some(count)) = (from.to_i64(), count.to_i64())
    {
      let total = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
      let part: String = if from < 0 || from >= total || count <= 0 {
        String::new()
      } else {
        let skip = usize::try_from(from).unwrap_or(usize::MAX);
        let take = usize::try_from(count).unwrap_or(usize::MAX);
        text.chars().skip(skip).take(take).collect()
      };
      return self.str(&part);
    }
    self.op(Op::StrSubstr, vec![s, offset, len], Sort::Str)
  }

  pub(crate) fn str_contains(&mut self, haystack: TermId, needle: TermId) -> TermId {
    if let (Some(h), Some(n)) = (self.as_str(haystack), self.as_str(needle)) {
      let r = h.contains(n);
      return self.bool(r);
    }
    self.op(Op::StrContains, vec![haystack, needle], Sort::Bool)
  }

  /// Whether `prefix` starts `s`.
  pub(crate) fn str_prefixof(&mut self, prefix: TermId, s: TermId) -> TermId {
    if let (Some(p), Some(x)) = (self.as_str(prefix), self.as_str(s)) {
      let r = x.starts_with(p);
      return self.bool(r);
    }
    self.op(Op::StrPrefixOf, vec![prefix, s], Sort::Bool)
  }

  /// Whether `suffix` ends `s`.
  pub(crate) fn str_suffixof(&mut self, suffix: TermId, s: TermId) -> TermId {
    if let (Some(p), Some(x)) = (self.as_str(suffix), self.as_str(s)) {
      let r = x.ends_with(p);
      return self.bool(r);
    }
    self.op(Op::StrSuffixOf, vec![suffix, s], Sort::Bool)
  }

  pub(crate) fn str_lt(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_str(a), self.as_str(b)) {
      let r = x.chars().lt(y.chars());
      return self.bool(r);
    }
    self.op(Op::StrLt, vec![a, b], Sort::Bool)
  }

  pub(crate) fn str_le(&mut self, a: TermId, b: TermId) -> TermId {
    if let (Some(x), Some(y)) = (self.as_str(a), self.as_str(b)) {
      let r = x.chars().le(y.chars());
      return self.bool(r);
    }
    self.op(Op::StrLe, vec![a, b], Sort::Bool)
  }

  pub(crate) fn str_max_char(&mut self, s: TermId, max: u32) -> TermId {
    if let Some(text) = self.as_str(s) {
      let r = text.chars().all(|c| u32::from(c) <= max);
      return self.bool(r);
    }
    self.op(Op::StrMaxChar(max), vec![s], Sort::Bool)
  }

  /// SMT-LIB's `str.to_int`: the number a non-empty string of digits
  /// spells, -1 for any other string.
  pub(crate) fn key_principal(&mut self, s: TermId) -> TermId {
    if let Some(text) = self.as_str(s) {
      let r = text
        .strip_prefix("k:")
        .is_some_and(|k| k.len() == 64 && k.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
      return self.bool(r);
    }
    self.op(Op::KeyPrincipal, vec![s], Sort::Bool)
  }

  pub(crate) fn str_to_int(&mut self, s: TermId) -> TermId {
    if let Some(text) = self.as_str(s) {
      let n = if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        Integer::parse(text).unwrap_or_default()
      } else {
        Integer::from(-1)
      };
      return self.int(n);
    }
    self.op(Op::StrToInt, vec![s], Sort::Int)
  }

  pub(crate) fn int_to_str(&mut self, i: TermId) -> TermId {
    if let Some(x) = self.as_int(i)
      && x.signum() >= 0
    {
      let s = x.to_string();
      return self.str(&s);
    }
    self.op(Op::IntToStr, vec![i], Sort::Str)
  }

  // Sequences.

  pub(crate) fn seq_unit(&mut self, a: TermId) -> TermId {
    let sort = Sort::Seq(Box::new(self.sort(a).clone()));
    self.op(Op::SeqUnit, vec![a], sort)
  }

  pub(crate) fn seq_concat(&mut self, a: TermId, b: TermId) -> TermId {
    if matches!(self.node(a), Node::EmptySeq(_)) {
      return b;
    }
    if matches!(self.node(b), Node::EmptySeq(_)) {
      return a;
    }
    let sort = self.sort(a).clone();
    self.op(Op::SeqConcat, vec![a, b], sort)
  }

  /// The elements of a sequence built from units, when it is one.
  pub(crate) fn seq_elems(&self, s: TermId) -> Option<Vec<TermId>> {
    match self.node(s) {
      Node::EmptySeq(_) => Some(Vec::new()),
      Node::Op(Op::SeqUnit, args) => Some(vec![args[0]]),
      Node::Op(Op::SeqConcat, args) => {
        let mut a = self.seq_elems(args[0])?;
        a.extend(self.seq_elems(args[1])?);
        Some(a)
      },
      _ => None,
    }
  }

  pub(crate) fn seq_len(&mut self, s: TermId) -> TermId {
    if let Some(e) = self.seq_elems(s) {
      return self.small(i64::try_from(e.len()).unwrap_or(i64::MAX));
    }
    self.op(Op::SeqLen, vec![s], Sort::Int)
  }

  pub(crate) fn seq_nth(&mut self, s: TermId, i: TermId) -> TermId {
    if let (Some(e), Some(i)) = (self.seq_elems(s), self.as_int(i).and_then(Integer::to_i64))
      && let Ok(i) = usize::try_from(i)
      && i < e.len()
    {
      return e[i];
    }
    let Sort::Seq(elem) = self.sort(s).clone() else {
      unreachable!("seq.nth of a non-sequence");
    };
    self.op(Op::SeqNth, vec![s, i], *elem)
  }

  pub(crate) fn seq_extract(&mut self, s: TermId, offset: TermId, len: TermId) -> TermId {
    if let (Some(e), Some(o), Some(l)) = (
      self.seq_elems(s),
      self.as_int(offset).and_then(Integer::to_i64),
      self.as_int(len).and_then(Integer::to_i64),
    ) {
      let n = i64::try_from(e.len()).unwrap_or(i64::MAX);
      let Sort::Seq(elem) = self.sort(s).clone() else {
        unreachable!("seq.extract of a non-sequence");
      };
      let mut acc = self.empty_seq(*elem);
      if o >= 0 && o < n && l > 0 {
        let end = o.saturating_add(l).min(n);
        for &x in &e[usize::try_from(o).unwrap_or(0)..usize::try_from(end).unwrap_or(0)] {
          let u = self.seq_unit(x);
          acc = self.seq_concat(acc, u);
        }
      }
      return acc;
    }
    let sort = self.sort(s).clone();
    self.op(Op::SeqExtract, vec![s, offset, len], sort)
  }

  pub(crate) fn seq_contains(&mut self, s: TermId, x: TermId) -> TermId {
    if let Some(e) = self.seq_elems(s) {
      let eqs: Vec<TermId> = e.into_iter().map(|y| self.eq(y, x)).collect();
      return self.or_all(&eqs);
    }
    let u = self.seq_unit(x);
    self.op(Op::SeqContains, vec![s, u], Sort::Bool)
  }

  pub(crate) fn seq_of(&mut self, elem: Sort, items: &[TermId]) -> TermId {
    let mut acc = self.empty_seq(elem);
    for &x in items {
      let u = self.seq_unit(x);
      acc = self.seq_concat(acc, u);
    }
    acc
  }

  // Arrays.

  pub(crate) fn select(&mut self, a: TermId, k: TermId) -> TermId {
    if let Node::Op(Op::ConstArray, args) = self.node(a) {
      return args[0];
    }
    if let Node::Op(Op::Store, args) = self.node(a) {
      let (inner, key, value) = (args[0], args[1], args[2]);
      let same = self.eq(key, k);
      match self.as_bool(same) {
        Some(true) => return value,
        Some(false) => return self.select(inner, k),
        None => {},
      }
    }
    let Sort::Array(_, v) = self.sort(a).clone() else {
      unreachable!("select from a non-array");
    };
    self.op(Op::Select, vec![a, k], *v)
  }

  pub(crate) fn const_array(&mut self, index: Sort, v: TermId) -> TermId {
    let sort = Sort::Array(Box::new(index), Box::new(self.sort(v).clone()));
    self.op(Op::ConstArray, vec![v], sort)
  }

  pub(crate) fn store(&mut self, a: TermId, k: TermId, v: TermId) -> TermId {
    let sort = self.sort(a).clone();
    self.op(Op::Store, vec![a, k, v], sort)
  }
}

/// A name SMT-LIB accepts as a simple symbol.
pub(crate) fn sanitize(s: &str) -> String {
  s.chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || "_.-".contains(c) {
        c
      } else {
        '_'
      }
    })
    .collect()
}
