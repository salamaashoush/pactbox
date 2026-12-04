//! Random values shaped as the reference's generators make them
//! (`test-utils/Pact/Core/Gen.hs`): the same choices, the same ranges, and
//! Hedgehog's sizing, where a run's size grows from 0 to 99, a linear range
//! scales with it, and a recursive generator recurses only above size 1,
//! at 0.618 of its size.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_db::{DefPactContinuation, DefPactExec, DefPactState, Namespace, NestedDefPactExec, Provenance, Yield};
use kda_pact_ir::{
  Arg, Body, Builtin, CapMeta, ConstValue, Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, Expr, ExprId,
  Form, Governance, IfCapMeta, IfDef, IfDefCap, IfDefPact, IfDefun, IfManaged, Import, Interface, Literal, ManagedMeta,
  Models, Module, ModuleData, Name, NameKind, Span, Step,
};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::{
  CapToken, CapabilityGuard, DefPactGuard, DefPactId, Field, FullyQualifiedName, Guard, Hash, KeySet, KeySetName,
  KeySetPredicate, ModRef, ModuleGuard, ModuleHash, ModuleName, NamespaceName, Object, PactValue, PrimType,
  QualifiedName, Schema, TableName, TableValue, Text, Time, Type, UserGuard,
};

pub(crate) struct Gen {
  rng: fastrand::Rng,
  size: u64,
}

impl Gen {
  /// The generator for case `case` of a property run as Hedgehog runs 100
  /// cases, its size growing with the case.
  pub(crate) fn case(seed: u64, case: u64) -> Self {
    Self {
      rng: fastrand::Rng::with_seed(seed.wrapping_mul(1_000_003).wrapping_add(case)),
      size: case % 100,
    }
  }

  /// A count in `lo..=hi` scaled by the size, as `Range.linear`.
  pub(crate) fn linear(&mut self, lo: usize, hi: usize) -> usize {
    let top = lo + (hi - lo) * usize::try_from(self.size).unwrap_or(99) / 99;
    self.rng.usize(lo..=top)
  }

  pub(crate) fn bool(&mut self) -> bool {
    self.rng.bool()
  }

  pub(crate) fn below(&mut self, n: usize) -> usize {
    self.rng.usize(..n)
  }

  pub(crate) fn constant(&mut self, lo: usize, hi: usize) -> usize {
    self.rng.usize(lo..=hi)
  }

  pub(crate) fn u64(&mut self) -> u64 {
    self.rng.u64(..)
  }

  pub(crate) fn u64_in(&mut self, lo: u64, hi: u64) -> u64 {
    self.rng.u64(lo..=hi)
  }

  pub(crate) fn alphanumeric(&mut self) -> char {
    self.rng.alphanumeric()
  }

  pub(crate) fn maybe<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
    self.rng.bool().then(|| f(self))
  }

  pub(crate) fn list<T>(&mut self, lo: usize, hi: usize, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
    let n = self.linear(lo, hi);
    (0..n).map(|_| f(self)).collect()
  }

  /// `Gen.recursive Gen.choice`: one of `leaves` choices, or above size 1
  /// one of `leaves + nodes`, a node at a smaller size.
  fn recursive<T>(&mut self, leaves: usize, nodes: usize, mut f: impl FnMut(&mut Self, usize) -> T) -> T {
    if self.size <= 1 {
      let pick = self.rng.usize(..leaves);
      return f(self, pick);
    }
    let pick = self.rng.usize(..leaves + nodes);
    if pick < leaves {
      return f(self, pick);
    }
    let saved = self.size;
    self.size = self.size * 618 / 1000;
    let out = f(self, pick);
    self.size = saved;
    out
  }

  /// `Gen.scale (`div` 2)`.
  fn halved<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
    let saved = self.size;
    self.size /= 2;
    let out = f(self);
    self.size = saved;
    out
  }

  pub(crate) fn ident(&mut self) -> Text {
    let mut s = String::new();
    s.push(self.rng.alphabetic());
    for _ in 0..self.constant(0, 6) {
      s.push(if self.rng.usize(..37) == 0 {
        '-'
      } else {
        self.rng.alphanumeric()
      });
    }
    s.into()
  }

  /// `Gen.unicode`: any scalar value except the non-characters U+FFFE and
  /// U+FFFF.
  fn text(&mut self) -> Text {
    let n = self.linear(0, 100);
    (0..n)
      .map(|_| {
        loop {
          let c = self.rng.char(..);
          if c != '\u{fffe}' && c != '\u{ffff}' {
            break c;
          }
        }
      })
      .collect::<String>()
      .into()
  }

  fn latin1(&mut self) -> Text {
    let n = self.linear(0, 100);
    (0..n).map(|_| char::from(self.rng.u8(..))).collect::<String>().into()
  }

  pub(crate) fn namespace_name(&mut self) -> NamespaceName {
    NamespaceName(self.ident())
  }

  pub(crate) fn module_name(&mut self) -> ModuleName {
    let name = self.ident();
    ModuleName::new(name, self.maybe(Self::namespace_name))
  }

  pub(crate) fn keyset_name(&mut self) -> KeySetName {
    let name = self.ident();
    KeySetName {
      name,
      namespace: self.maybe(Self::namespace_name),
    }
  }

  pub(crate) fn qualified_name(&mut self) -> QualifiedName {
    let name = self.ident();
    QualifiedName {
      name,
      module: self.module_name(),
    }
  }

  pub(crate) fn hash(&mut self) -> Hash {
    let ident = self.ident();
    Hash(kda_pact_crypto::blake2b_256(ident.as_bytes()).to_vec().into())
  }

  pub(crate) fn module_hash(&mut self) -> ModuleHash {
    ModuleHash(self.hash())
  }

  pub(crate) fn fully_qualified_name(&mut self) -> FullyQualifiedName {
    let module = self.module_name();
    let name = self.ident();
    FullyQualifiedName {
      module,
      name,
      hash: self.module_hash(),
    }
  }

  pub(crate) fn table_name(&mut self) -> TableName {
    let name = self.ident();
    TableName {
      name,
      module: self.module_name(),
    }
  }

  pub(crate) fn defpact_id(&mut self) -> DefPactId {
    DefPactId(self.ident())
  }

  pub(crate) fn field(&mut self) -> Field {
    Field(self.ident())
  }

  pub(crate) fn integer(&mut self) -> Integer {
    Integer::from(self.rng.i64(-1000..=1000))
  }

  pub(crate) fn decimal(&mut self) -> Decimal {
    let places = u8::try_from(self.linear(0, 255)).unwrap_or(u8::MAX);
    Decimal::new(places, self.integer())
  }

  fn literal(&mut self) -> Literal {
    match self.rng.usize(..5) {
      0 => Literal::String(self.text()),
      1 => Literal::Integer(self.integer()),
      2 => Literal::Decimal(self.decimal()),
      3 => Literal::Unit,
      _ => Literal::Bool(self.bool()),
    }
  }

  /// A time from 1000-01-01 to 2100-12-31 that the JSON time codec keeps:
  /// not whole milliseconds unless whole seconds.
  pub(crate) fn time(&mut self) -> Time {
    loop {
      let micros = self.rng.i64(-30_610_224_000_000_000..=4_133_894_400_000_000);
      if micros % 1000 != 0 || micros % 1_000_000 == 0 {
        return Time::from_posix_micros(micros);
      }
    }
  }

  pub(crate) fn keyset(&mut self) -> KeySet {
    let keys: BTreeSet<Text> = self.list(1, 10, Self::ident).into_iter().collect();
    let predicate = match self.rng.usize(..4) {
      0 => KeySetPredicate::KeysAll,
      1 => KeySetPredicate::Keys2,
      2 => KeySetPredicate::KeysAny,
      _ if self.bool() => KeySetPredicate::Custom(self.qualified_name()),
      _ => KeySetPredicate::CustomBare(self.ident()),
    };
    KeySet { keys, predicate }
  }

  pub(crate) fn guard(&mut self) -> Guard {
    self.recursive(4, 2, |g, pick| match pick {
      0 => Guard::KeySet(g.keyset()),
      1 => Guard::KeySetRef(g.keyset_name()),
      2 => Guard::Module(ModuleGuard {
        module: g.module_name(),
        name: g.ident(),
      }),
      3 => Guard::DefPact(DefPactGuard {
        pact_id: g.defpact_id(),
        name: g.ident(),
      }),
      4 => Guard::User(UserGuard {
        function: g.qualified_name(),
        args: g.list(0, 10, Self::pact_value),
      }),
      _ => Guard::Capability(CapabilityGuard {
        name: g.qualified_name(),
        args: g.list(0, 10, Self::pact_value),
        pact_id: g.maybe(Self::defpact_id),
      }),
    })
  }

  fn prim_type(&mut self) -> PrimType {
    [
      PrimType::Integer,
      PrimType::Decimal,
      PrimType::Bool,
      PrimType::String,
      PrimType::Guard,
      PrimType::Time,
      PrimType::Unit,
    ][self.rng.usize(..7)]
  }

  pub(crate) fn schema(&mut self) -> Schema {
    let name = self.qualified_name();
    let fields: BTreeMap<Field, Type> = self.list(1, 10, |g| (g.field(), g.ty())).into_iter().collect();
    Schema { name, fields }
  }

  pub(crate) fn ty(&mut self) -> Type {
    self.recursive(6, 3, |g, pick| match pick {
      0 => Type::Prim(g.prim_type()),
      1 => Type::ModRef(g.list(0, 10, Self::module_name).into_iter().collect()),
      2 => Type::Any,
      3 => Type::CapToken,
      4 => Type::AnyList,
      5 => Type::AnyObject,
      6 => Type::List(Box::new(g.ty())),
      7 => Type::Object(g.schema()),
      _ => Type::Table(g.schema()),
    })
  }

  pub(crate) fn table_value(&mut self) -> TableValue {
    let name = self.table_name();
    let schema = self.schema();
    TableValue {
      name,
      hash: self.module_hash(),
      schema,
    }
  }

  pub(crate) fn cap_token(&mut self) -> CapToken {
    CapToken {
      name: self.fully_qualified_name(),
      args: self.list(0, 10, Self::pact_value),
    }
  }

  fn mod_ref(&mut self) -> ModRef {
    let module = self.module_name();
    let n = self.constant(0, 5);
    ModRef {
      module,
      implements: (0..n).map(|_| self.module_name()).collect(),
    }
  }

  pub(crate) fn object(&mut self, lo: usize, hi: usize) -> Object {
    Object::from_fields(self.list(lo, hi, |g| (g.field(), g.pact_value())))
  }

  pub(crate) fn pact_value(&mut self) -> PactValue {
    self.recursive(3, 5, |g, pick| match pick {
      0 => match g.literal() {
        Literal::String(s) => PactValue::String(s),
        Literal::Integer(i) => PactValue::Integer(i),
        Literal::Decimal(d) => PactValue::Decimal(d),
        Literal::Unit => PactValue::Unit,
        Literal::Bool(b) => PactValue::Bool(b),
      },
      1 => PactValue::Time(g.time()),
      2 => PactValue::Table(Arc::new(g.table_value())),
      3 => PactValue::List(g.list(1, 5, Self::pact_value).into()),
      4 => PactValue::Object(Arc::new(g.object(1, 5))),
      5 => PactValue::Guard(Arc::new(g.guard())),
      6 => PactValue::CapToken(Arc::new(g.cap_token())),
      _ => PactValue::ModRef(Arc::new(g.mod_ref())),
    })
  }

  pub(crate) fn namespace(&mut self) -> Namespace {
    let name = self.namespace_name();
    let user = self.guard();
    Namespace {
      name,
      user,
      admin: self.guard(),
    }
  }

  fn yield_(&mut self) -> Yield {
    let data = Arc::new(self.object(0, 16));
    let provenance = self.maybe(|g| Provenance {
      target_chain: g.ident(),
      module_hash: g.module_hash(),
    });
    Yield {
      data,
      provenance,
      source_chain: self.maybe(Self::ident),
    }
  }

  fn continuation(&mut self) -> DefPactContinuation {
    DefPactContinuation {
      name: self.qualified_name(),
      args: self.list(0, 8, Self::pact_value),
    }
  }

  fn nested_execs(&mut self) -> BTreeMap<DefPactId, NestedDefPactExec> {
    self.halved(|g| {
      g.list(0, 3, |g| (g.defpact_id(), g.nested_exec()))
        .into_iter()
        .collect()
    })
  }

  fn nested_exec(&mut self) -> NestedDefPactExec {
    let step_count = self.linear(1, 16);
    let yield_ = self.maybe(Self::yield_);
    let step = self.linear(1, step_count);
    NestedDefPactExec {
      step_count: u32::try_from(step_count).unwrap_or(u32::MAX),
      yield_,
      step: u32::try_from(step).unwrap_or(u32::MAX),
      id: self.defpact_id(),
      continuation: self.continuation(),
      nested: self.nested_execs(),
    }
  }

  pub(crate) fn defpact_exec(&mut self) -> DefPactExec {
    let step_count = self.linear(1, 16);
    let yield_ = self.maybe(Self::yield_);
    let step = self.linear(1, step_count);
    let id = self.defpact_id();
    let continuation = self.continuation();
    let nested = self.nested_execs();
    DefPactExec {
      step_count: u32::try_from(step_count).unwrap_or(u32::MAX),
      yield_,
      step: u32::try_from(step).unwrap_or(u32::MAX),
      id,
      continuation,
      step_has_rollback: self.bool(),
      nested,
    }
  }

  pub(crate) fn defpact_state(&mut self) -> DefPactState {
    match self.maybe(Self::defpact_exec) {
      Some(e) => DefPactState::Active(e),
      None => DefPactState::Completed,
    }
  }

  fn arg(&mut self) -> Arg {
    let name = self.ident();
    Arg {
      name,
      ty: self.maybe(Self::ty),
      span: Span::default(),
    }
  }

  fn name(&mut self) -> Name {
    let text = self.ident();
    let kind = match self.rng.usize(..4) {
      0 => NameKind::Bound(self.rng.u32(..)),
      1 => NameKind::TopLevel(self.module_name(), self.module_hash()),
      2 => NameKind::ModRef(self.module_name(), self.list(0, 100, Self::module_name)),
      _ => NameKind::Dynamic {
        member: self.ident(),
        index: self.rng.u32(..),
      },
    };
    Name { text, kind }
  }

  /// A term as `termGen`, with the builtin forms of `builtinFormGen`.
  pub(crate) fn body(&mut self) -> Body {
    let mut b = Body::default();
    let root = self.term(&mut b);
    b.set_root(root);
    b
  }

  fn term(&mut self, b: &mut Body) -> ExprId {
    let expr = self.recursive(3, 8, |g, pick| match pick {
      0 => Expr::Var(g.name()),
      1 => Expr::Builtin(Builtin::ALL[g.rng.usize(..Builtin::ALL.len())]),
      2 => Expr::Const(g.literal()),
      3 => {
        let mut args = g.list(1, 16, Self::arg);
        if args.is_empty() {
          args.push(g.arg());
        }
        let body = g.term(b);
        Expr::Lam { args, body }
      },
      4 => {
        let arg = g.arg();
        let value = g.term(b);
        let body = g.term(b);
        Expr::Let { arg, value, body }
      },
      5 => {
        let func = g.term(b);
        let args = g.list(0, 16, |g| g.term(b));
        Expr::App { func, args }
      },
      6 => {
        let first = g.term(b);
        Expr::Sequence(first, g.term(b))
      },
      7 => Expr::Nullary(g.term(b)),
      8 => Expr::Form(g.form(b)),
      9 => Expr::List(g.list(0, 16, |g| g.term(b))),
      _ => {
        let fields = g.list(1, 16, |g| (g.field(), g.term(b)));
        if fields.is_empty() {
          Expr::Object(vec![(g.field(), g.term(b))])
        } else {
          Expr::Object(fields)
        }
      },
    });
    b.alloc(expr, Span::default())
  }

  fn form(&mut self, b: &mut Body) -> Form {
    let pick = self.rng.usize(..8);
    let x = self.term(b);
    if pick == 7 {
      return Form::CreateUserGuard(x);
    }
    if pick == 3 {
      let items = self.list(0, 16, |g| g.term(b));
      return Form::EnforceOne(x, b.alloc(Expr::List(items), Span::default()));
    }
    let y = self.term(b);
    match pick {
      0 => Form::And(x, y),
      1 => Form::Or(x, y),
      2 => Form::If(x, y, self.term(b)),
      4 => Form::Enforce(x, y),
      5 => Form::WithCapability(x, y),
      _ => Form::Try(x, y),
    }
  }

  fn defun(&mut self) -> Defun {
    let args = self.list(0, 100, Self::arg);
    let body = self.body();
    Defun {
      spec: self.arg(),
      args,
      body,
      span: Span::default(),
    }
  }

  fn defconst(&mut self) -> DefConst {
    let spec = self.arg();
    let value = if self.bool() {
      ConstValue::Term(self.body())
    } else {
      ConstValue::Value(self.pact_value())
    };
    DefConst {
      spec,
      value,
      span: Span::default(),
    }
  }

  fn managed_meta(&mut self) -> ManagedMeta {
    if self.bool() {
      let index = u32::try_from(self.linear(0, 100)).unwrap_or(u32::MAX);
      let param = self.latin1();
      ManagedMeta::User {
        index,
        param,
        manager: self.fully_qualified_name(),
      }
    } else {
      ManagedMeta::Auto
    }
  }

  fn defcap(&mut self) -> DefCap {
    let arity = self.linear(0, 16);
    let args = (0..arity).map(|_| self.arg()).collect();
    let body = self.body();
    let meta = match self.rng.usize(..3) {
      0 => CapMeta::Event,
      1 => CapMeta::Managed(self.managed_meta()),
      _ => CapMeta::Unmanaged,
    };
    DefCap {
      spec: self.arg(),
      args,
      body,
      meta,
      span: Span::default(),
    }
  }

  fn defschema(&mut self) -> DefSchema {
    let name = self.ident();
    DefSchema {
      name,
      schema: self.schema(),
      span: Span::default(),
    }
  }

  fn deftable(&mut self) -> DefTable {
    let name = self.ident();
    DefTable {
      name,
      schema: self.schema(),
      span: Span::default(),
    }
  }

  fn step(&mut self) -> Step {
    if self.bool() {
      Step::Plain(self.body())
    } else {
      let body = self.body();
      Step::WithRollback(body, self.body())
    }
  }

  fn defpact(&mut self) -> DefPact {
    let args = self.list(0, 16, Self::arg);
    let mut steps = self.list(0, 16, Self::step);
    if steps.is_empty() {
      steps.push(self.step());
    }
    DefPact {
      spec: self.arg(),
      args,
      steps,
      span: Span::default(),
    }
  }

  pub(crate) fn def(&mut self) -> Def {
    match self.rng.usize(..6) {
      0 => Def::Defun(self.defun()),
      1 => Def::Const(self.defconst()),
      2 => Def::Cap(self.defcap()),
      3 => Def::Schema(self.defschema()),
      4 => Def::Table(self.deftable()),
      _ => Def::Pact(self.defpact()),
    }
  }

  fn import(&mut self) -> Import {
    let module = self.module_name();
    let hash = self.maybe(Self::module_hash);
    Import {
      module,
      hash,
      imported: self.maybe(|g| g.list(0, 10, Self::ident)),
    }
  }

  fn module(&mut self) -> Module {
    let name = self.module_name();
    let governance = if self.bool() {
      Governance::KeySet(self.keyset_name())
    } else {
      Governance::Capability(self.fully_qualified_name())
    };
    let mut defs = self.list(1, 100, Self::def);
    if defs.is_empty() {
      defs.push(self.def());
    }
    let blessed = self.list(0, 100, Self::module_hash).into_iter().collect();
    let imports = self.list(0, 100, Self::import);
    let implements = self.list(0, 100, Self::module_name);
    Module {
      name,
      governance,
      defs,
      blessed,
      imports,
      implements,
      hash: self.module_hash(),
      tx_hash: Hash(Vec::new().into()),
      code: Text::from(""),
      models: Models::default(),
      extended: kda_pact_ir::ModuleExtended::default(),
      span: Span::default(),
    }
  }

  fn if_def(&mut self) -> IfDef {
    match self.rng.usize(..5) {
      0 => {
        let args = self.list(0, 100, Self::arg);
        IfDef::Defun(IfDefun {
          spec: self.arg(),
          args,
          span: Span::default(),
        })
      },
      1 => IfDef::Const(self.defconst()),
      2 => {
        let mut args = self.list(1, 8, Self::arg);
        if args.is_empty() {
          args.push(self.arg());
        }
        let meta = match self.rng.usize(..3) {
          0 => IfCapMeta::Event,
          1 => IfCapMeta::Managed(self.maybe(|g| IfManaged {
            index: u32::try_from(g.linear(0, 100)).unwrap_or(u32::MAX),
            param: g.latin1(),
            manager: g.ident(),
          })),
          _ => IfCapMeta::Unmanaged,
        };
        IfDef::Cap(IfDefCap {
          spec: self.arg(),
          args,
          meta,
          span: Span::default(),
        })
      },
      3 => IfDef::Schema(self.defschema()),
      _ => {
        let args = self.list(0, 16, Self::arg);
        IfDef::Pact(IfDefPact {
          spec: self.arg(),
          args,
          span: Span::default(),
        })
      },
    }
  }

  fn interface(&mut self) -> Interface {
    let name = self.module_name();
    let defs = self.list(0, 100, Self::if_def);
    let imports = self.list(0, 100, Self::import);
    Interface {
      name,
      defs,
      imports,
      hash: self.module_hash(),
      tx_hash: Hash(Vec::new().into()),
      code: Text::from(""),
      models: Models::default(),
      extended: kda_pact_ir::ModuleExtended::default(),
      span: Span::default(),
    }
  }

  /// `moduleDataGen`: a module or interface and up to eight definitions of
  /// other modules.
  pub(crate) fn module_data(&mut self) -> (ModuleData, BTreeMap<FullyQualifiedName, Def>) {
    let md = if self.bool() {
      ModuleData::Module(Arc::new(self.module()))
    } else {
      ModuleData::Interface(Arc::new(self.interface()))
    };
    let deps = self
      .list(0, 8, |g| (g.fully_qualified_name(), g.def()))
      .into_iter()
      .collect();
    (md, deps)
  }
}
