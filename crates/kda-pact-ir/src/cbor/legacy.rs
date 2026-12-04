//! Modules and interfaces Pact 4 stored, in its JSON, read as the reference
//! reads them (`Serialise/LegacyPact.hs`, `LegacyPact/Types.hs`).
//!
//! The row is first parsed in full with Pact 4's JSON instances; any part
//! that does not parse fails the row, even where the translation would not
//! look. The terms are then translated into this IR as the reference does,
//! quirks included: the de Bruijn indices it computes, the lambdas it wraps
//! partial applications of special forms in, the eta-expansion of `map`,
//! `filter`, `fold` and `zip` operators, and the definitions it makes up,
//! under hashes derived from the referring module's, for Pact 4 definitions
//! stored inline. Pact 4 values become inline values (`Expr::Value`), and a
//! Pact 4 entity step becomes a legacy step that fails when run.
//!
//! What the reference cannot translate fails the row: unevaluated
//! constants, function types, schema bindings with a non-string field,
//! module definitions and `use` forms in code, and natives Pact 5 lacks.
//! Pact 4's decoders for defpact and module guards read keys that Pact 4
//! never wrote, so such guards never decode: as values they read as
//! objects, as terms they fail the row.
//!
//! Members and dependencies are translated in name order. The reference
//! goes in its hash map's order, which shows only in the hash a made-up
//! definition takes when two definitions reach it through different
//! inline chains.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_crypto::{blake2b_256, decode_base64url};
use kda_pact_num::{Decimal, Integer};
use kda_pact_syntax::chars::{is_letter, is_space};
use kda_pact_value::cbor::{Encoder, encode_module_name};
use kda_pact_value::json::{Json, decimal_from_number, integer_from_number};
use kda_pact_value::time::ISO_FORMAT;
use kda_pact_value::{
  CapabilityGuard, DefPactId, Field, FullyQualifiedName, Guard, Hash, KeySet, KeySetName, KeySetPredicate, ModRef,
  ModuleHash, ModuleName, NamespaceName, Object, PactValue, PrimType, QualifiedName, Schema, Text, Time, Type,
  UserGuard,
};

use crate::builtin::Builtin;
use crate::def::{
  CapMeta, Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, Governance, IfCapMeta, IfDef, IfDefCap,
  IfDefPact, IfDefun, IfManaged, Import, Interface, ManagedMeta, Module, Step,
};
use crate::env::ModuleData;
use crate::model::Models;
use crate::term::{Arg, Body, ConstValue, Expr, ExprId, Form, Literal, Name, NameKind, Span};

/// A `SYS:Modules` row Pact 4 wrote, with the definitions it depends on
/// from other modules; `None` for anything else, as for a row the
/// reference cannot translate. Natives are read as Chainweb reads them
/// from its `chainweb228Pact` fork on.
#[must_use]
pub fn decode_legacy_module_data(stored: &[u8]) -> Option<(ModuleData, BTreeMap<FullyQualifiedName, Def>)> {
  decode_legacy_module_data_with(stored, LegacyNatives::All)
}

/// [`decode_legacy_module_data`] with the natives a stored module may name.
#[must_use]
pub fn decode_legacy_module_data_with(
  stored: &[u8],
  natives: LegacyNatives,
) -> Option<(ModuleData, BTreeMap<FullyQualifiedName, Def>)> {
  let json = Json::parse(std::str::from_utf8(stored).ok()?)?;
  let parsed = module_data(&json)?;
  Translator {
    natives,
    ..Translator::default()
  }
  .module_data(&parsed)
}

/// Which natives a module Pact 4 stored may name when Pact 5 reads it
/// (`IsLegacyPactKeccakPatchEnabled`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LegacyNatives {
  /// Every native: Chainweb from its `chainweb228Pact` fork on.
  #[default]
  All,
  /// Every native but `hash-poseidon` and `hash-keccak256`, so a module
  /// naming either does not decode: Chainweb's Pact 5 serialiser before
  /// `chainweb228Pact` (`serialisePact_lineinfo_pact50`).
  WithoutKeccakAndPoseidon,
}

// Pact 4's JSON instances.

/// `.:`: the member, which must be present.
fn req<'a>(j: &'a Json, key: &str) -> Option<&'a Json> {
  match j {
    Json::Object(m) => m.get(key),
    _ => None,
  }
}

/// A `Maybe` member that is present but does not parse.
struct Malformed;

/// `.:` of a `Maybe`: the member must be present, `null` for nothing.
fn nullable<T>(j: &Json, key: &str, parse: impl FnOnce(&Json) -> Option<T>) -> Result<Option<T>, Malformed> {
  match req(j, key).ok_or(Malformed)? {
    Json::Null => Ok(None),
    v => parse(v).map(Some).ok_or(Malformed),
  }
}

/// `.:?`: absent or `null` is nothing; anything else must parse.
fn optional<T>(j: &Json, key: &str, parse: impl FnOnce(&Json) -> Option<T>) -> Result<Option<T>, Malformed> {
  match j.get_opt(key) {
    None => Ok(None),
    Some(v) => parse(v).map(Some).ok_or(Malformed),
  }
}

fn text(j: &Json) -> Option<Text> {
  j.as_str().map(Text::from)
}

fn list<T>(j: &Json, item: impl FnMut(&Json) -> Option<T>) -> Option<Vec<T>> {
  j.as_array()?.iter().map(item).collect()
}

/// aeson's `Int`: an integral number in range.
fn int(j: &Json) -> Option<i64> {
  let Json::Number(n) = j else { return None };
  let d = decimal_from_number(n)?;
  if d.places() != 0 {
    return None;
  }
  d.mantissa().to_i64()
}

fn module_name(j: &Json) -> Option<ModuleName> {
  let name = text(req(j, "name")?)?;
  let namespace = nullable(j, "namespace", |n| text(n).map(NamespaceName)).ok()?;
  Some(ModuleName::new(name, namespace))
}

fn hash(j: &Json) -> Option<Hash> {
  Some(Hash(decode_base64url(j.as_str()?.as_bytes()).ok()?.into()))
}

fn module_hash(j: &Json) -> Option<ModuleHash> {
  hash(j).map(ModuleHash)
}

fn keyset_name(j: &Json) -> Option<KeySetName> {
  match j {
    Json::Object(_) => Some(KeySetName {
      name: text(req(j, "ksn")?)?,
      namespace: optional(j, "ns", |n| text(n).map(NamespaceName)).ok()?,
    }),
    _ => Some(KeySetName {
      name: text(j)?,
      namespace: None,
    }),
  }
}

fn qualified_name(j: &Json) -> Option<QualifiedName> {
  QualifiedName::parse(j.as_str()?)
}

/// Pact 4's `Name`: a qualified name, or a bare identifier, which the
/// token parser lets trailing whitespace follow.
#[derive(Debug)]
enum LName {
  Qualified(QualifiedName),
  Bare(Text),
}

fn name(j: &Json) -> Option<LName> {
  let s = j.as_str()?;
  if let Some(q) = QualifiedName::parse(s) {
    return Some(LName::Qualified(q));
  }
  let bare = s.trim_end_matches(is_space);
  let symbol = |c: char| "%#+-_&$@<>=^?*!|/~".contains(c);
  let mut chars = bare.chars();
  let starts = chars.next().is_some_and(|c| is_letter(c) || symbol(c));
  let ident = starts && chars.all(|c| is_letter(c) || c.is_ascii_digit() || symbol(c));
  (ident && bare != "true" && bare != "false").then(|| LName::Bare(bare.into()))
}

#[derive(Debug)]
enum Lit {
  String(Text),
  Integer(Integer),
  Decimal(Decimal),
  Bool(bool),
  Time(Time),
}

fn literal(j: &Json) -> Option<Lit> {
  match j {
    Json::Number(n) => decimal_from_number(n).map(Lit::Decimal),
    Json::String(s) => Some(Lit::String(s.as_str().into())),
    Json::Bool(b) => Some(Lit::Bool(*b)),
    Json::Object(_) => {
      let integer = req(j, "int").and_then(|i| match i {
        Json::Number(n) => integer_from_number(n),
        Json::String(s) => Integer::read_haskell(s),
        _ => None,
      });
      let time = || {
        req(j, "time")
          .and_then(Json::as_str)
          .and_then(|t| Time::parse(ISO_FORMAT, t))
          .or_else(|| Time::parse("%Y-%m-%dT%H:%M:%S.%vZ", req(j, "timep")?.as_str()?))
      };
      let decimal = || Decimal::read_haskell(req(j, "decimal")?.as_str()?);
      integer
        .map(Lit::Integer)
        .or_else(|| time().map(Lit::Time))
        .or_else(|| decimal().map(Lit::Decimal))
    },
    Json::Null | Json::Array(_) => None,
  }
}

#[derive(Debug)]
enum LGuard<A> {
  KeySet {
    keys: BTreeSet<Text>,
    pred: LName,
  },
  KeySetRef(KeySetName),
  User {
    fun: LName,
    args: Vec<A>,
  },
  Capability {
    name: QualifiedName,
    args: Vec<A>,
    pact_id: Option<Text>,
  },
}

/// Chosen by the exact set of keys. Defpact and module guards are read
/// from `PactId`/`Name` and `ModuleName`/`Name`, keys their key sets
/// exclude, so they never parse.
fn guard<A>(j: &Json, mut arg: impl FnMut(&Json) -> Option<A>) -> Option<LGuard<A>> {
  let Json::Object(m) = j else { return None };
  let keys: Vec<&str> = m.keys().map(String::as_str).collect();
  match keys.as_slice() {
    ["keys", "pred"] => Some(LGuard::KeySet {
      keys: list(req(j, "keys")?, text)?.into_iter().collect(),
      pred: optional(j, "pred", name)
        .ok()?
        .unwrap_or_else(|| LName::Bare("keys-all".into())),
    }),
    ["keysetref"] => keyset_name(req(j, "keysetref")?).map(LGuard::KeySetRef),
    ["args", "fun"] => Some(LGuard::User {
      fun: name(req(j, "fun")?)?,
      args: list(req(j, "args")?, &mut arg)?,
    }),
    ["cgArgs", "cgName", "cgPactId"] => Some(LGuard::Capability {
      name: qualified_name(req(j, "cgName")?)?,
      args: list(req(j, "cgArgs")?, &mut arg)?,
      pact_id: optional(j, "cgPactId", text).ok()?,
    }),
    _ => None,
  }
}

#[derive(Debug)]
enum LValue {
  Lit(Lit),
  List(Vec<LValue>),
  Guard(Box<LGuard<LValue>>),
  ModRef(ModuleName, Option<Vec<ModuleName>>),
  Object(Vec<(Text, LValue)>),
}

fn mod_ref(j: &Json) -> Option<(ModuleName, Option<Vec<ModuleName>>)> {
  Some((
    module_name(req(j, "refName")?)?,
    nullable(j, "refSpec", |s| list(s, module_name)).ok()?,
  ))
}

fn value(j: &Json) -> Option<LValue> {
  kda_pact_syntax::stack::grow(|| {
    if let Some(l) = literal(j) {
      return Some(LValue::Lit(l));
    }
    if let Json::Array(items) = j {
      return items.iter().map(value).collect::<Option<_>>().map(LValue::List);
    }
    if let Some(g) = guard(j, value) {
      return Some(LValue::Guard(Box::new(g)));
    }
    if let Some((m, spec)) = mod_ref(j) {
      return Some(LValue::ModRef(m, spec));
    }
    let Json::Object(m) = j else { return None };
    m.iter()
      .map(|(k, v)| Some((Text::from(k.as_str()), value(v)?)))
      .collect::<Option<_>>()
      .map(LValue::Object)
  })
}

#[derive(Debug)]
enum Direct {
  Value(LValue),
  Native(Text),
  FreeVar(FullyQualifiedName),
}

fn direct(j: &Json) -> Option<Direct> {
  let free = || FullyQualifiedName::parse(req(j, "pdfv")?.as_str()?).map(Direct::FreeVar);
  let val = || value(req(j, "pdval")?).map(Direct::Value);
  let native = || text(req(j, "pdnat")?).map(Direct::Native);
  free().or_else(val).or_else(native)
}

#[derive(Clone, Copy, Debug)]
enum SchemaKind {
  Table,
  Object,
  Binding,
}

#[derive(Debug)]
enum LType {
  Any,
  Var,
  Prim(PrimType),
  List(Box<LType>),
  Schema { kind: SchemaKind, ty: Box<LType> },
  Fun,
  User(Box<LTerm>),
  Module(Option<Vec<LTerm>>),
}

#[derive(Debug)]
struct LArg {
  name: Text,
  ty: LType,
}

#[derive(Debug)]
struct FunType {
  args: Vec<LArg>,
  ret: LType,
}

fn arg(j: &Json, level: u32) -> Option<LArg> {
  Some(LArg {
    name: text(req(j, "name")?)?,
    ty: ty(req(j, "type")?, level)?,
  })
}

fn fun_type(j: &Json, level: u32) -> Option<FunType> {
  Some(FunType {
    args: list(req(j, "args")?, |a| arg(a, level))?,
    ret: ty(req(j, "return")?, level)?,
  })
}

fn type_var(j: &Json, level: u32) -> Option<LType> {
  match req(j, "tag")?.as_str()? {
    "TypeVar" => {
      text(req(j, "name")?)?;
      list(req(j, "constraint")?, |c| ty(c, level))?;
      Some(LType::Var)
    },
    "SchemaVar" => text(req(j, "name")?).map(|_| LType::Var),
    _ => None,
  }
}

fn prim(j: &Json) -> Option<PrimType> {
  match j {
    Json::String(s) => Some(match s.as_str() {
      "integer" => PrimType::Integer,
      "decimal" => PrimType::Decimal,
      "time" => PrimType::Time,
      "bool" => PrimType::Bool,
      "string" => PrimType::String,
      _ => return None,
    }),
    Json::Object(_) => {
      nullable(j, "guard", |g| {
        matches!(
          g.as_str()?,
          "keyset" | "keysetref" | "pact" | "user" | "module" | "capability"
        )
        .then_some(())
      })
      .ok()?;
      Some(PrimType::Guard)
    },
    _ => None,
  }
}

fn ty(j: &Json, level: u32) -> Option<LType> {
  kda_pact_syntax::stack::grow(|| {
    if j.as_str() == Some("*") {
      return Some(LType::Any);
    }
    if let Some(v) = type_var(j, level) {
      return Some(v);
    }
    if let Some(p) = prim(j) {
      return Some(LType::Prim(p));
    }
    if fun_type(j, level).is_some() {
      return Some(LType::Fun);
    }
    if let Some(t) = req(j, "list").and_then(|t| ty(t, level)) {
      return Some(LType::List(Box::new(t)));
    }
    if let Some(s) = schema_type(j, level) {
      return Some(s);
    }
    if let Ok(spec) = nullable(j, "modspec", |m| list(m, |t| term(t, level))) {
      return Some(LType::Module(spec));
    }
    term(j, level).map(|t| LType::User(Box::new(t)))
  })
}

fn schema_type(j: &Json, level: u32) -> Option<LType> {
  let kind = match req(j, "schema")?.as_str()? {
    "table" => SchemaKind::Table,
    "object" => SchemaKind::Object,
    "binding" => SchemaKind::Binding,
    _ => return None,
  };
  let t = ty(req(j, "type")?, level)?;
  match req(j, "partial")? {
    Json::String(s) if s == "full" || s == "any" => {},
    p => {
      list(p, text)?;
    },
  }
  Some(LType::Schema { kind, ty: Box::new(t) })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DefType {
  Defun,
  Defpact,
  Defcap,
}

#[derive(Debug)]
enum LMeta {
  Auto,
  Managed(Text, LTerm),
  Event,
}

#[derive(Debug)]
struct LDef {
  name: Text,
  module: ModuleName,
  kind: DefType,
  fun: FunType,
  body: LScope,
  meta: Option<LMeta>,
}

/// A body binding the variables `{"b": i}` refer to at its level.
#[derive(Debug)]
struct LScope {
  level: u32,
  body: Box<LTerm>,
}

fn scope(j: &Json, level: u32) -> Option<LScope> {
  Some(LScope {
    level: level + 1,
    body: Box::new(term(req(j, "scope")?, level + 1)?),
  })
}

fn def(j: &Json, level: u32) -> Option<LDef> {
  let kind = match req(j, "defType")?.as_str()? {
    "Defun" => DefType::Defun,
    "Defpact" => DefType::Defpact,
    "Defcap" => DefType::Defcap,
    _ => return None,
  };
  Some(LDef {
    name: text(req(j, "defName")?)?,
    module: module_name(req(j, "module")?)?,
    kind,
    fun: fun_type(req(j, "funType")?, level)?,
    body: scope(req(j, "defBody")?, level)?,
    meta: nullable(j, "defMeta", |m| meta(m, level)).ok()?,
  })
}

fn meta(j: &Json, level: u32) -> Option<LMeta> {
  let user = || {
    Some(LMeta::Managed(
      text(req(j, "managedParam")?)?,
      term(req(j, "managerFun")?, level)?,
    ))
  };
  let auto = || matches!(req(j, "managerAuto")?, Json::Bool(true)).then_some(LMeta::Auto);
  let event = || (j.as_str()? == "event").then_some(LMeta::Event);
  user().or_else(auto).or_else(event)
}

#[derive(Debug)]
struct LStep {
  entity: Option<LTerm>,
  exec: LTerm,
  rollback: Option<LTerm>,
}

/// A Pact 4 term. Variables are resolved as parsed: `{"f": term}` is the
/// term of the enclosing level, and a bound `{"b": i}` names the scope at
/// its level.
#[derive(Debug)]
enum LTerm {
  List(Vec<LTerm>),
  Def(Box<LDef>),
  /// A constant with its evaluated term; `None` when only its raw term
  /// was stored.
  Const {
    arg: LArg,
    eval: Option<Box<LTerm>>,
  },
  App(Box<LTerm>, Vec<LTerm>),
  Bound {
    level: u32,
    index: i64,
  },
  Direct(Direct),
  Ref(Box<LTerm>),
  Binding {
    pairs: Vec<(LArg, LTerm)>,
    body: LScope,
    schema: bool,
  },
  Lam {
    args: Vec<LArg>,
    body: LScope,
  },
  Object(Vec<(Text, LTerm)>),
  Schema {
    name: Text,
    module: Option<ModuleName>,
    fields: Vec<LArg>,
  },
  Lit(Lit),
  Guard(Box<LGuard<LTerm>>),
  Use,
  Step(Box<LStep>),
  ModRef(ModuleName, Option<Vec<ModuleName>>),
  Table {
    name: Text,
    module: ModuleName,
    hash: ModuleHash,
    ty: LType,
  },
  Dynamic(Box<LTerm>, Box<LTerm>),
}

/// A variable at `level`: at the outermost level a stored value, native
/// or free variable (`direct`) or a referenced term (`ref`).
fn var(j: &Json, level: u32) -> Option<LTerm> {
  if level == 0 {
    let direct = || direct(req(j, "direct")?).map(LTerm::Direct);
    let reference = || term(req(j, "ref")?, 0).map(|t| LTerm::Ref(Box::new(t)));
    return direct().or_else(reference);
  }
  let bound = || {
    Some(LTerm::Bound {
      level,
      index: int(req(j, "b")?)?,
    })
  };
  bound().or_else(|| term(req(j, "f")?, level - 1))
}

fn import(j: &Json) -> Option<Import> {
  Some(Import {
    module: module_name(req(j, "module")?)?,
    hash: optional(j, "hash", module_hash).ok()?,
    imported: optional(j, "imports", |i| list(i, text)).ok()?,
  })
}

fn term(j: &Json, level: u32) -> Option<LTerm> {
  kda_pact_syntax::stack::grow(|| term_inner(j, level))
}

fn term_inner(j: &Json, level: u32) -> Option<LTerm> {
  let Json::Object(m) = j else { return None };
  let keys: Vec<&str> = m
    .keys()
    .map(String::as_str)
    .filter(|k| !matches!(*k, "i" | "info" | "keyorder"))
    .collect();
  let member = |k: &str| term(req(j, k)?, level);
  Some(match keys.as_slice() {
    ["list", "type"] => {
      ty(req(j, "type")?, level)?;
      LTerm::List(list(req(j, "list")?, |x| term(x, level))?)
    },
    ["defBody", "defMeta", "defName", "defType", "funType", "meta", "module"] => LTerm::Def(Box::new(def(j, level)?)),
    ["arg", "meta", "modname", "val"] => {
      let a = arg(req(j, "arg")?, level)?;
      nullable(j, "modname", module_name).ok()?;
      let val = req(j, "val")?;
      let evaluated = || {
        term(req(val, "raw")?, level)?;
        term(req(val, "eval")?, level)
      };
      let eval = if let Some(e) = evaluated() {
        Some(Box::new(e))
      } else {
        term(req(val, "raw")?, level)?;
        None
      };
      LTerm::Const { arg: a, eval }
    },
    ["args", "fun"] => LTerm::App(Box::new(member("fun")?), list(req(j, "args")?, |a| term(a, level))?),
    ["var"] => var(req(j, "var")?, level)?,
    ["body", "pairs", "type"] => {
      let pairs = list(req(j, "pairs")?, |p| {
        Some((arg(req(p, "arg")?, level)?, term(req(p, "val")?, level)?))
      })?;
      let body = scope(req(j, "body")?, level)?;
      let schema = match req(j, "type")? {
        Json::String(s) if s == "let" => false,
        b => {
          ty(req(b, "bind")?, level)?;
          true
        },
      };
      LTerm::Binding { pairs, body, schema }
    },
    ["obj", "type"] => {
      let Json::Object(fields) = req(j, "obj")? else {
        return None;
      };
      let fields = fields
        .iter()
        .map(|(k, v)| Some((Text::from(k.as_str()), term(v, level)?)))
        .collect::<Option<_>>()?;
      ty(req(j, "type")?, level)?;
      optional(j, "keyorder", |k| list(k, text)).ok()?;
      LTerm::Object(fields)
    },
    ["lit"] => LTerm::Lit(literal(req(j, "lit")?)?),
    ["guard"] => LTerm::Guard(Box::new(guard(req(j, "guard")?, |a| term(a, level))?)),
    ["hash", "imports", "module"] => {
      import(j)?;
      LTerm::Use
    },
    ["amArg", "amBindBody", "amInfo", "amTy"] => {
      text(req(j, "amArg")?)?;
      let fun = fun_type(req(j, "amTy")?, level)?;
      LTerm::Lam {
        args: fun.args,
        body: scope(req(j, "amBindBody")?, level)?,
      }
    },
    ["body", "meta"] => {
      let s = req(j, "body")?;
      let step = |k: &str| nullable(s, k, |x| term(x, level)).ok();
      LTerm::Step(Box::new(LStep {
        entity: step("entity")?,
        exec: term(req(s, "exec")?, level)?,
        rollback: step("rollback")?,
      }))
    },
    ["fields", "meta", "modname", "name"] => LTerm::Schema {
      name: text(req(j, "name")?)?,
      module: nullable(j, "modname", module_name).ok()?,
      fields: list(req(j, "fields")?, |f| arg(f, level))?,
    },
    ["hash", "meta", "modname", "name", "type"] => LTerm::Table {
      name: text(req(j, "name")?)?,
      module: module_name(req(j, "modname")?)?,
      hash: module_hash(req(j, "hash")?)?,
      ty: ty(req(j, "type")?, level)?,
    },
    ["dmem", "dref"] => LTerm::Dynamic(Box::new(member("dref")?), Box::new(member("dmem")?)),
    ["refInfo", "refName", "refSpec"] => {
      let (m, spec) = mod_ref(j)?;
      LTerm::ModRef(m, spec)
    },
    _ => return None,
  })
}

/// `Ref'` at the outermost level, as module members are stored.
#[derive(Debug)]
enum LRef {
  Direct,
  Ref(LTerm),
}

fn reference(j: &Json) -> Option<LRef> {
  if req(j, "direct").and_then(direct).is_some() {
    return Some(LRef::Direct);
  }
  term(req(j, "ref")?, 0).map(LRef::Ref)
}

#[derive(Debug)]
struct LModule {
  name: ModuleName,
  governance: Result<KeySetName, LDef>,
  hash: ModuleHash,
  code: Text,
  blessed: BTreeSet<ModuleHash>,
  interfaces: Vec<ModuleName>,
  imports: Vec<Import>,
}

#[derive(Debug)]
struct LInterface {
  name: ModuleName,
  code: Text,
  imports: Vec<Import>,
}

#[derive(Debug)]
struct LModuleData {
  module: Result<LModule, LInterface>,
  refs: BTreeMap<Text, LRef>,
  deps: BTreeMap<FullyQualifiedName, LRef>,
}

fn module(j: &Json) -> Option<LModule> {
  let g = req(j, "governance")?;
  let governance = match req(g, "keyset").and_then(keyset_name) {
    Some(k) => Ok(k),
    None => Err(def(req(g, "capability")?, 0)?),
  };
  Some(LModule {
    name: module_name(req(j, "name")?)?,
    governance,
    hash: module_hash(req(j, "hash")?)?,
    code: text(req(j, "code")?)?,
    blessed: list(req(j, "blessed")?, module_hash)?.into_iter().collect(),
    interfaces: list(req(j, "interfaces")?, module_name)?,
    imports: list(req(j, "imports")?, import)?,
  })
}

fn interface(j: &Json) -> Option<LInterface> {
  Some(LInterface {
    name: module_name(req(j, "name")?)?,
    code: text(req(j, "code")?)?,
    imports: list(req(j, "imports")?, import)?,
  })
}

fn module_data(j: &Json) -> Option<LModuleData> {
  let m = req(j, "module")?;
  let module = match module(m) {
    Some(m) => Ok(m),
    None => Err(interface(m)?),
  };
  let Json::Object(refs) = req(j, "refMap")? else {
    return None;
  };
  let refs = refs
    .iter()
    .map(|(k, v)| Some((Text::from(k.as_str()), reference(v)?)))
    .collect::<Option<_>>()?;
  // A later duplicate replaces an earlier one, as `HM.fromList` keeps it.
  let deps = optional(j, "dependencies", |d| {
    list(d, |pair| match pair.as_array()? {
      [k, v] => Some((FullyQualifiedName::parse(k.as_str()?)?, reference(v)?)),
      _ => None,
    })
  })
  .ok()?
  .unwrap_or_default()
  .into_iter()
  .collect();
  Some(LModuleData { module, refs, deps })
}

// Translation into the IR.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormKind {
  And,
  Or,
  If,
  EnforceOne,
  Enforce,
  WithCapability,
  Try,
  CreateUserGuard,
}

/// A term before its de Bruijn indices are fixed: each variable carries
/// the depth it was bound at.
#[derive(Clone, Debug)]
enum P {
  Var { text: Text, kind: NameKind, depth: u32 },
  Lam(Vec<Arg>, Box<P>),
  Nullary(Box<P>),
  Let(Arg, Box<P>, Box<P>),
  App(Box<P>, Vec<P>),
  Sequence(Box<P>, Box<P>),
  Form(FormKind, Vec<P>),
  Builtin(Builtin),
  Const(Literal),
  List(Vec<P>),
  Object(Vec<(Field, P)>),
  Value(PactValue),
}

fn plain(name: &str) -> Arg {
  Arg {
    name: name.into(),
    ty: None,
    span: Span::default(),
  }
}

fn bound(text: &str, index: u32, depth: u32) -> P {
  P::Var {
    text: text.into(),
    kind: NameKind::Bound(index),
    depth,
  }
}

/// A special form's placeholder arguments, the reference's unit values,
/// marking it unapplied.
fn is_placeholder(args: &[P]) -> bool {
  args.iter().all(|a| matches!(a, P::Value(PactValue::Unit)))
}

/// The hash of a definition stored inline in another, which the reference
/// derives from its module, its name and the referring definition's hash.
fn generated_hash(module: &ModuleName, name: &str, parent: &ModuleHash) -> ModuleHash {
  let mut e = Encoder::new();
  encode_module_name(&mut e, module);
  let mut preimage = e.into_bytes();
  preimage.extend_from_slice(name.as_bytes());
  preimage.extend_from_slice(&parent.0.0);
  ModuleHash(Hash(Arc::from(&blake2b_256(&preimage)[..])))
}

fn untvar(mut t: &LTerm) -> &LTerm {
  while let LTerm::Ref(inner) = t {
    t = inner;
  }
  t
}

fn value_of(v: &LValue) -> Option<PactValue> {
  kda_pact_syntax::stack::grow(|| {
    Some(match v {
      LValue::Lit(l) => match literal_value(l) {
        Ok(l) => PactValue::from(l),
        Err(t) => PactValue::Time(*t),
      },
      LValue::List(items) => PactValue::List(items.iter().map(value_of).collect::<Option<Vec<_>>>()?.into()),
      LValue::Object(fields) => PactValue::Object(Arc::new(Object::from_fields(
        fields
          .iter()
          .map(|(k, v)| Some((Field(k.clone()), value_of(v)?)))
          .collect::<Option<Vec<_>>>()?,
      ))),
      LValue::Guard(g) => PactValue::Guard(Arc::new(guard_of(g, value_of)?)),
      LValue::ModRef(m, spec) => mod_ref_value(m, spec.as_deref()),
    })
  })
}

fn mod_ref_value(m: &ModuleName, spec: Option<&[ModuleName]>) -> PactValue {
  PactValue::ModRef(Arc::new(ModRef {
    module: m.clone(),
    implements: spec.unwrap_or_default().iter().cloned().collect(),
  }))
}

/// A literal as a term literal, or a time, which only a value holds.
fn literal_value(l: &Lit) -> Result<Literal, Box<Time>> {
  Ok(match l {
    Lit::String(s) => Literal::String(s.clone()),
    Lit::Integer(i) => Literal::Integer(i.clone()),
    Lit::Decimal(d) => Literal::Decimal(d.clone()),
    Lit::Bool(b) => Literal::Bool(*b),
    Lit::Time(t) => return Err(Box::new(*t)),
  })
}

impl From<Literal> for PactValue {
  fn from(l: Literal) -> Self {
    match l {
      Literal::String(s) => Self::String(s),
      Literal::Integer(i) => Self::Integer(i),
      Literal::Decimal(d) => Self::Decimal(d),
      Literal::Unit => Self::Unit,
      Literal::Bool(b) => Self::Bool(b),
    }
  }
}

fn keyset(keys: &BTreeSet<Text>, pred: &LName) -> Option<KeySet> {
  let predicate = match pred {
    LName::Bare(b) => match &**b {
      "keys-all" => KeySetPredicate::KeysAll,
      "keys-2" => KeySetPredicate::Keys2,
      "keys-any" => KeySetPredicate::KeysAny,
      _ => return None,
    },
    LName::Qualified(q) => KeySetPredicate::Custom(q.clone()),
  };
  Some(KeySet {
    keys: keys.clone(),
    predicate,
  })
}

fn guard_of<A>(g: &LGuard<A>, mut arg: impl FnMut(&A) -> Option<PactValue>) -> Option<Guard> {
  Some(match g {
    LGuard::KeySet { keys, pred } => Guard::KeySet(keyset(keys, pred)?),
    LGuard::KeySetRef(k) => Guard::KeySetRef(k.clone()),
    LGuard::User { fun, args } => {
      let LName::Qualified(function) = fun else { return None };
      Guard::User(UserGuard {
        function: function.clone(),
        args: args.iter().map(&mut arg).collect::<Option<_>>()?,
      })
    },
    LGuard::Capability { name, args, pact_id } => Guard::Capability(CapabilityGuard {
      name: name.clone(),
      args: args.iter().map(&mut arg).collect::<Option<_>>()?,
      pact_id: pact_id.clone().map(DefPactId),
    }),
  })
}

fn arg_of(a: &LArg) -> Option<Arg> {
  Some(Arg {
    name: a.name.clone(),
    ty: Some(type_of(&a.ty)?),
    span: Span::default(),
  })
}

fn schema_of(t: &LTerm) -> Option<Schema> {
  let LTerm::Schema {
    name,
    module: Some(module),
    fields,
  } = untvar(t)
  else {
    return None;
  };
  Some(Schema {
    name: QualifiedName {
      name: name.clone(),
      module: module.clone(),
    },
    fields: fields
      .iter()
      .map(|f| Some((Field(f.name.clone()), type_of(&f.ty)?)))
      .collect::<Option<_>>()?,
  })
}

fn type_of(t: &LType) -> Option<Type> {
  kda_pact_syntax::stack::grow(|| {
    Some(match t {
      LType::Any | LType::User(_) | LType::Var => Type::Any,
      LType::List(inner) if matches!(**inner, LType::Any) => Type::AnyList,
      LType::List(inner) => Type::List(Box::new(type_of(inner)?)),
      LType::Prim(p) => Type::Prim(*p),
      LType::Schema { kind, ty } => match (kind, &**ty) {
        (SchemaKind::Table, LType::User(t)) => Type::Table(schema_of(t)?),
        (SchemaKind::Object, LType::User(t)) => Type::Object(schema_of(t)?),
        (SchemaKind::Object, LType::Any) => Type::AnyObject,
        _ => return None,
      },
      LType::Fun | LType::Module(None) => return None,
      LType::Module(Some(spec)) => {
        if spec.is_empty() {
          return None;
        }
        Type::ModRef(
          spec
            .iter()
            .map(|t| match untvar(t) {
              LTerm::ModRef(m, _) => Some(m.clone()),
              _ => None,
            })
            .collect::<Option<_>>()?,
        )
      },
    })
  })
}

fn table_def(name: &Text, ty: &LType) -> Option<Def> {
  let LType::User(t) = ty else { return None };
  Some(Def::Table(DefTable {
    name: name.clone(),
    schema: schema_of(t)?,
    span: Span::default(),
  }))
}

fn schema_def(name: &Text, owner: &ModuleName, fields: &[LArg]) -> Option<DefSchema> {
  let fields = fields
    .iter()
    .map(|f| Some((Field(f.name.clone()), arg_of(f)?.ty.unwrap_or(Type::Any))))
    .collect::<Option<_>>()?;
  Some(DefSchema {
    name: name.clone(),
    schema: Schema {
      name: QualifiedName {
        name: name.clone(),
        module: owner.clone(),
      },
      fields,
    },
    span: Span::default(),
  })
}

/// The reference's translation state: the definitions it made up for
/// inline Pact 4 definitions and tables, and the names they took.
#[derive(Default)]
struct Translator {
  natives: LegacyNatives,
  generated: BTreeMap<QualifiedName, FullyQualifiedName>,
  defns: BTreeMap<FullyQualifiedName, Def>,
  depth: u32,
  /// The variables each scope level binds and the depth they were bound
  /// at.
  scopes: Vec<Option<(Vec<Text>, u32)>>,
}

impl Translator {
  fn module_data(mut self, md: &LModuleData) -> Option<(ModuleData, BTreeMap<FullyQualifiedName, Def>)> {
    match &md.module {
      Ok(m) => {
        let mut deps = BTreeMap::new();
        for (fqn, r) in &md.deps {
          deps.insert(fqn.clone(), self.def_ref(&m.hash, r, &fqn.module)?);
        }
        let module = self.module(m, &md.refs)?;
        for (k, v) in std::mem::take(&mut self.defns) {
          deps.entry(k).or_insert(v);
        }
        Some((ModuleData::Module(Arc::new(module)), deps))
      },
      Err(i) => {
        let hash = ModuleHash(Hash(Arc::from(&blake2b_256(i.name.to_string().as_bytes())[..])));
        let defs = md
          .refs
          .values()
          .map(|r| self.interface_def(&hash, r, &i.name))
          .collect::<Option<_>>()?;
        let interface = Interface {
          name: i.name.clone(),
          defs,
          imports: i.imports.clone(),
          hash,
          tx_hash: Hash(Arc::from(&[][..])),
          code: i.code.clone(),
          models: Models::default(),
          extended: crate::extended::ModuleExtended::default(),
          span: Span::default(),
        };
        Some((ModuleData::Interface(Arc::new(interface)), BTreeMap::new()))
      },
    }
  }

  fn module(&mut self, m: &LModule, refs: &BTreeMap<Text, LRef>) -> Option<Module> {
    let governance = match &m.governance {
      Ok(k) => Governance::KeySet(k.clone()),
      Err(d) => Governance::Capability(FullyQualifiedName {
        module: d.module.clone(),
        name: d.name.clone(),
        hash: m.hash.clone(),
      }),
    };
    let own: Vec<QualifiedName> = refs
      .keys()
      .map(|k| QualifiedName {
        name: k.clone(),
        module: m.name.clone(),
      })
      .collect();
    for q in &own {
      let fqn = FullyQualifiedName {
        module: m.name.clone(),
        name: q.name.clone(),
        hash: m.hash.clone(),
      };
      self.generated.insert(q.clone(), fqn);
    }
    let defs = refs
      .values()
      .map(|r| self.def_ref(&m.hash, r, &m.name))
      .collect::<Option<_>>()?;
    for q in &own {
      self.generated.remove(q);
    }
    Some(Module {
      name: m.name.clone(),
      governance,
      defs,
      blessed: m.blessed.clone(),
      imports: m.imports.clone(),
      implements: m.interfaces.clone(),
      hash: m.hash.clone(),
      tx_hash: Hash(Arc::from(&[][..])),
      code: m.code.clone(),
      models: Models::default(),
      extended: crate::extended::ModuleExtended::default(),
      span: Span::default(),
    })
  }

  /// `fromLegacyDefRef`: a stored member, schemas named in `owner`.
  fn def_ref(&mut self, mh: &ModuleHash, r: &LRef, owner: &ModuleName) -> Option<Def> {
    let LRef::Ref(t) = r else { return None };
    match t {
      LTerm::Def(d) => self.def(mh, d),
      LTerm::Table { name, ty, .. } => table_def(name, ty),
      LTerm::Schema { name, fields, .. } => schema_def(name, owner, fields).map(Def::Schema),
      LTerm::Const { arg, eval } => self.constant(mh, arg, eval.as_deref()).map(Def::Const),
      _ => None,
    }
  }

  fn interface_def(&mut self, mh: &ModuleHash, r: &LRef, owner: &ModuleName) -> Option<IfDef> {
    let LRef::Ref(t) = r else { return None };
    match t {
      LTerm::Def(d) => {
        let spec = Arg {
          name: d.name.clone(),
          ty: Some(type_of(&d.fun.ret)?),
          span: Span::default(),
        };
        let args: Vec<Arg> = d.fun.args.iter().map(arg_of).collect::<Option<_>>()?;
        let span = Span::default();
        Some(match d.kind {
          DefType::Defun => IfDef::Defun(IfDefun { spec, args, span }),
          DefType::Defpact => IfDef::Pact(IfDefPact { spec, args, span }),
          DefType::Defcap => {
            let meta = match &d.meta {
              None => IfCapMeta::Unmanaged,
              Some(LMeta::Event) => IfCapMeta::Event,
              Some(LMeta::Auto) => IfCapMeta::Managed(None),
              Some(LMeta::Managed(param, f)) => {
                let index = args.iter().position(|a| a.name == *param)?;
                let LTerm::Def(manager) = untvar(f) else { return None };
                IfCapMeta::Managed(Some(IfManaged {
                  index: u32::try_from(index).ok()?,
                  param: param.clone(),
                  manager: manager.name.clone(),
                }))
              },
            };
            IfDef::Cap(IfDefCap { spec, args, meta, span })
          },
        })
      },
      LTerm::Schema { name, fields, .. } => schema_def(name, owner, fields).map(IfDef::Schema),
      LTerm::Const { arg, eval } => self.constant(mh, arg, eval.as_deref()).map(IfDef::Const),
      _ => None,
    }
  }

  /// `fromLegacyConstDef`: a constant's evaluated term, which must
  /// translate to a value.
  fn constant(&mut self, mh: &ModuleHash, a: &LArg, eval: Option<&LTerm>) -> Option<DefConst> {
    let spec = arg_of(a)?;
    let P::Value(v) = self.term(mh, eval?)? else {
      return None;
    };
    Some(DefConst {
      spec,
      value: ConstValue::Value(v),
      span: Span::default(),
    })
  }

  /// `fromLegacyDef`: a function, capability or defpact, whose code is
  /// fixed at the current depth.
  fn def(&mut self, mh: &ModuleHash, d: &LDef) -> Option<Def> {
    let spec = Arg {
      name: d.name.clone(),
      ty: Some(type_of(&d.fun.ret)?),
      span: Span::default(),
    };
    let args: Vec<Arg> = d.fun.args.iter().map(arg_of).collect::<Option<_>>()?;
    let base = self.depth;
    let inner = base + u32::try_from(args.len()).ok()?;
    let span = Span::default();
    Some(match d.kind {
      DefType::Defun => {
        let body = self.body_form(mh, &args, &d.body)?;
        let wrapped = if args.is_empty() {
          P::Nullary(Box::new(body))
        } else {
          P::Lam(args.clone(), Box::new(body))
        };
        Def::Defun(Defun {
          spec,
          args,
          body: emit_body(&wrapped, base),
          span,
        })
      },
      DefType::Defpact => {
        let steps = self
          .step_form(mh, &args, &d.body)?
          .into_iter()
          .map(|s| emit_step(s, inner))
          .collect();
        Def::Pact(DefPact {
          spec,
          args,
          steps,
          span,
        })
      },
      DefType::Defcap => {
        let body = self.body_form(mh, &args, &d.body)?;
        let meta = match &d.meta {
          None => CapMeta::Unmanaged,
          Some(m) => self.cap_meta(mh, &args, m)?,
        };
        Def::Cap(DefCap {
          spec,
          args,
          body: emit_body(&body, inner),
          meta,
          span,
        })
      },
    })
  }

  /// `fromLegacyDefMeta`. A manager stored inline becomes a made-up
  /// definition.
  fn cap_meta(&mut self, mh: &ModuleHash, args: &[Arg], m: &LMeta) -> Option<CapMeta> {
    Some(match m {
      LMeta::Event => CapMeta::Event,
      LMeta::Auto => CapMeta::Managed(ManagedMeta::Auto),
      LMeta::Managed(param, f) => {
        let index = u32::try_from(args.iter().position(|a| a.name == *param)?).ok()?;
        let manager = match untvar(f) {
          LTerm::Def(d) => self.inline_def(mh, d)?,
          LTerm::Direct(Direct::FreeVar(fqn)) => fqn.clone(),
          _ => return None,
        };
        CapMeta::Managed(ManagedMeta::User {
          index,
          param: param.clone(),
          manager,
        })
      },
    })
  }

  /// The name of a definition stored inline: the one already made for its
  /// qualified name, or a new one.
  fn inline_def(&mut self, mh: &ModuleHash, d: &LDef) -> Option<FullyQualifiedName> {
    let qn = QualifiedName {
      name: d.name.clone(),
      module: d.module.clone(),
    };
    if let Some(fqn) = self.generated.get(&qn) {
      return Some(fqn.clone());
    }
    let hash = generated_hash(&d.module, &d.name, mh);
    let fqn = FullyQualifiedName {
      module: d.module.clone(),
      name: d.name.clone(),
      hash: hash.clone(),
    };
    let defn = self.def(&hash, d)?;
    self.generated.insert(qn, fqn.clone());
    self.defns.insert(fqn.clone(), defn);
    Some(fqn)
  }

  /// Binds `args` for the scope at the depth after them and runs `f` there.
  fn in_scope<T>(&mut self, args: &[Arg], scope: &LScope, f: impl FnOnce(&mut Self, &LTerm) -> Option<T>) -> Option<T> {
    let len = u32::try_from(args.len()).ok()?;
    self.depth += len;
    let level = usize::try_from(scope.level).ok()?;
    if self.scopes.len() <= level {
      self.scopes.resize(level + 1, None);
    }
    let names = args.iter().map(|a| a.name.clone()).collect();
    let outer = self.scopes[level].replace((names, self.depth));
    let out = f(self, &scope.body);
    self.scopes[level] = outer;
    self.depth -= len;
    out
  }

  /// `fromLegacyBodyForm'`: a body list, translated last form first, as
  /// a right-nested sequence.
  fn body_form(&mut self, mh: &ModuleHash, args: &[Arg], scope: &LScope) -> Option<P> {
    self.in_scope(args, scope, |t, body| {
      let LTerm::List(items) = body else { return None };
      let mut translated = Vec::with_capacity(items.len());
      for item in items.iter().rev() {
        translated.push(t.term(mh, item)?);
      }
      let mut forms = translated.into_iter();
      let last = forms.next()?;
      Some(forms.fold(last, |rest, first| P::Sequence(Box::new(first), Box::new(rest))))
    })
  }

  /// `fromLegacyStepForm'`.
  fn step_form(&mut self, mh: &ModuleHash, args: &[Arg], scope: &LScope) -> Option<Vec<PStep>> {
    self.in_scope(args, scope, |t, body| {
      let LTerm::List(items) = body else { return None };
      let steps = items
        .iter()
        .map(|item| {
          let LTerm::Step(s) = item else { return None };
          let entity = match &s.entity {
            Some(e) => Some(t.term(mh, e)?),
            None => None,
          };
          let exec = t.term(mh, &s.exec)?;
          let rollback = match &s.rollback {
            Some(r) => Some(t.term(mh, r)?),
            None => None,
          };
          Some(PStep { entity, exec, rollback })
        })
        .collect::<Option<Vec<_>>>()?;
      (!steps.is_empty()).then_some(steps)
    })
  }

  fn terms(&mut self, mh: &ModuleHash, ts: &[LTerm]) -> Option<Vec<P>> {
    ts.iter().map(|t| self.term(mh, t)).collect()
  }

  /// `fromLegacyTerm`.
  fn term(&mut self, mh: &ModuleHash, t: &LTerm) -> Option<P> {
    kda_pact_syntax::stack::grow(|| self.term_inner(mh, t))
  }

  fn term_inner(&mut self, mh: &ModuleHash, t: &LTerm) -> Option<P> {
    Some(match t {
      LTerm::Bound { level, index } => {
        let (names, depth) = self.scopes.get(usize::try_from(*level).ok()?)?.as_ref()?;
        let i = usize::try_from(*index).ok()?;
        let name = names.get(i)?;
        bound(name, u32::try_from(names.len() - i - 1).ok()?, *depth)
      },
      LTerm::Direct(d) => self.direct(d)?,
      LTerm::Ref(inner) => self.term(mh, inner)?,
      LTerm::App(f, args) => self.app(mh, f, args)?,
      LTerm::Lam { args, body } => {
        let args: Vec<Arg> = args.iter().map(arg_of).collect::<Option<_>>()?;
        let body = self.body_form(mh, &args, body)?;
        if args.is_empty() {
          P::Nullary(Box::new(body))
        } else {
          P::Lam(args, Box::new(body))
        }
      },
      LTerm::List(items) => P::List(self.terms(mh, items)?),
      LTerm::Const { eval, .. } => self.term(mh, eval.as_deref()?)?,
      LTerm::Guard(g) => {
        let mut arg = |a: &LTerm| match self.term(mh, a)? {
          P::Value(v) => Some(v),
          _ => None,
        };
        P::Value(PactValue::Guard(Arc::new(guard_of(g, &mut arg)?)))
      },
      LTerm::Binding {
        pairs,
        body,
        schema: false,
      } => self.let_binding(mh, pairs, body)?,
      LTerm::Binding {
        pairs,
        body,
        schema: true,
      } => self.object_binding(mh, pairs, body)?,
      LTerm::Object(fields) => P::Object(
        fields
          .iter()
          .map(|(k, v)| Some((Field(k.clone()), self.term(mh, v)?)))
          .collect::<Option<_>>()?,
      ),
      LTerm::Lit(l) => match literal_value(l) {
        Ok(l) => P::Const(l),
        Err(time) => P::Value(PactValue::Time(*time)),
      },
      LTerm::Table { name, module, hash, ty } => self.table(name, module, hash, ty)?,
      LTerm::Def(d) => {
        let fqn = self.inline_def(mh, d)?;
        P::Var {
          text: d.name.clone(),
          kind: NameKind::TopLevel(d.module.clone(), fqn.hash),
          depth: self.depth,
        }
      },
      LTerm::Dynamic(r, member) => {
        let P::Var {
          text,
          kind: NameKind::Bound(index),
          depth,
        } = self.term(mh, r)?
        else {
          return None;
        };
        let LTerm::Def(d) = untvar(member) else { return None };
        P::Var {
          text,
          kind: NameKind::Dynamic {
            member: d.name.clone(),
            index,
          },
          depth,
        }
      },
      LTerm::Schema { name, .. } => P::Form(
        FormKind::Enforce,
        vec![
          P::Const(Literal::Bool(false)),
          P::Const(Literal::String(
            format!("Cannot use defschema {name} in term variable position").into(),
          )),
        ],
      ),
      LTerm::ModRef(m, spec) => P::Value(mod_ref_value(m, spec.as_deref())),
      LTerm::Use | LTerm::Step(_) => return None,
    })
  }

  /// `fromLegacyPersistDirect`: special forms become their placeholder
  /// application, which [`desugar_app`](Self::desugar_app) completes.
  fn direct(&self, d: &Direct) -> Option<P> {
    let unit = || P::Value(PactValue::Unit);
    let form = |kind: FormKind, n: usize| P::Form(kind, (0..n).map(|_| unit()).collect());
    Some(match d {
      Direct::Value(v) => P::Value(value_of(v)?),
      Direct::FreeVar(fqn) => P::Var {
        text: fqn.name.clone(),
        kind: NameKind::TopLevel(fqn.module.clone(), fqn.hash.clone()),
        depth: 0,
      },
      Direct::Native(n) => match &**n {
        "enforce" => form(FormKind::Enforce, 2),
        "enforce-one" => form(FormKind::EnforceOne, 2),
        "if" => form(FormKind::If, 3),
        "and" => form(FormKind::And, 2),
        "or" => form(FormKind::Or, 2),
        "with-capability" => form(FormKind::WithCapability, 2),
        "create-user-guard" => form(FormKind::CreateUserGuard, 1),
        "try" => form(FormKind::Try, 2),
        "CHARSET_ASCII" => P::Const(Literal::Integer(Integer::from(0))),
        "CHARSET_LATIN1" => P::Const(Literal::Integer(Integer::from(1))),
        "constantly" => P::Lam(
          vec![plain("#constantlyA1"), plain("#constantlyA2")],
          Box::new(bound("#constantlyA1", 1, self.depth + 2)),
        ),
        "hash-poseidon" | "hash-keccak256" if self.natives == LegacyNatives::WithoutKeccakAndPoseidon => {
          return None;
        },
        name => P::Builtin(Builtin::from_name(name)?),
      },
    })
  }

  /// An application. A `map` or `filter` (`fold` or `zip`) whose operator
  /// is itself an application is given a one (two) parameter lambda
  /// applying it to the operands and the lambda's parameters.
  fn app(&mut self, mh: &ModuleHash, f: &LTerm, args: &[LTerm]) -> Option<P> {
    let func = self.term(mh, f)?;
    let injected: &[&str] = match (&func, args.first()) {
      (P::Builtin(Builtin::Map | Builtin::Filter), Some(LTerm::App(..))) => &["iArg"],
      (P::Builtin(Builtin::Fold | Builtin::Zip), Some(LTerm::App(..))) => &["iArg1", "iArg2"],
      _ => {
        let args = self.terms(mh, args)?;
        return self.desugar_app(func, args);
      },
    };
    let Some(LTerm::App(op, operands)) = args.first() else {
      return None;
    };
    let d = self.depth;
    let n = u32::try_from(injected.len()).ok()?;
    self.depth += n;
    let translated = self.term(mh, op).and_then(|op| Some((op, self.terms(mh, operands)?)));
    self.depth -= n;
    let (op, mut operands) = translated?;
    let params: Vec<Arg> = if n == 1 {
      vec![plain("lArg")]
    } else {
      injected.iter().map(|a| plain(a)).collect()
    };
    for (i, name) in (0..n).rev().zip(injected) {
      operands.push(bound(name, i, d + n));
    }
    let body = P::Lam(params, Box::new(self.desugar_app(op, operands)?));
    let mut all = vec![body];
    all.extend(self.terms(mh, &args[1..])?);
    Some(P::App(Box::new(func), all))
  }

  /// `desugarApp`: a native's overload by argument count, and a special
  /// form's application, or the lambda that takes its missing arguments.
  fn desugar_app(&self, func: P, args: Vec<P>) -> Option<P> {
    Some(match func {
      P::Builtin(b) => {
        let b = b.for_arity(args.len());
        let args = if b.takes_arguments_as_list() {
          vec![P::List(args)]
        } else {
          args
        };
        P::App(Box::new(P::Builtin(b)), args)
      },
      P::Form(kind, placeholder) if is_placeholder(&placeholder) => self.apply_form(kind, args)?,
      func => P::App(Box::new(func), args),
    })
  }

  /// A special form applied to `args`, wrapped in a lambda over the
  /// arguments it lacks, or a lambda over all of them applied to `args`.
  fn apply_form(&self, kind: FormKind, args: Vec<P>) -> Option<P> {
    let d = self.depth;
    let one = |f: &dyn Fn(P) -> P| P::Lam(vec![plain("`lamArg1")], Box::new(f(bound("`lamArg1", 1, d + 1))));
    let two = |f: &dyn Fn(P, P) -> P| {
      P::Lam(
        vec![plain("`lamArg1"), plain("`lamArg2")],
        Box::new(f(bound("`lamArg1", 1, d + 2), bound("`lamArg2", 0, d + 2))),
      )
    };
    let three = |f: &dyn Fn(P, P, P) -> P| {
      P::Lam(
        vec![plain("`lamArg1"), plain("`lamArg2"), plain("`lamArg3")],
        Box::new(f(
          bound("`lamArg1", 2, d + 3),
          bound("`lamArg2", 1, d + 3),
          bound("`lamArg3", 0, d + 3),
        )),
      )
    };
    let form = |args: Vec<P>| P::Form(kind, args);
    let applied = |lam: P, args: Vec<P>| P::App(Box::new(lam), args);
    Some(match (kind, args.as_slice()) {
      (FormKind::Enforce | FormKind::EnforceOne | FormKind::And | FormKind::Or | FormKind::Try, [_, _])
      | (FormKind::If, [_, _, _])
      | (FormKind::CreateUserGuard, [_]) => form(args),
      (FormKind::Enforce | FormKind::And | FormKind::Or, [first]) => one(&|x| form(vec![first.clone(), x])),
      (FormKind::If, [cond, then]) => one(&|x| form(vec![cond.clone(), then.clone(), x])),
      (FormKind::If, [cond]) => two(&|x, y| form(vec![cond.clone(), x, y])),
      (FormKind::If, _) => applied(three(&|x, y, z| form(vec![x, y, z])), args),
      (FormKind::Enforce | FormKind::EnforceOne | FormKind::And | FormKind::Or | FormKind::Try, _) => {
        applied(two(&|x, y| form(vec![x, y])), args)
      },
      (FormKind::CreateUserGuard, _) => applied(one(&|x| form(vec![x])), args),
      (FormKind::WithCapability, [cap, P::List(body)]) => {
        let mut forms = body.iter().rev().cloned();
        let last = forms.next()?;
        let body = forms.fold(last, |rest, first| P::Sequence(Box::new(first), Box::new(rest)));
        form(vec![cap.clone(), body])
      },
      (FormKind::WithCapability, _) => return None,
    })
  }

  /// `TLet` bindings: each value at the depth of the bindings before it,
  /// translated last first.
  fn let_binding(&mut self, mh: &ModuleHash, pairs: &[(LArg, LTerm)], body: &LScope) -> Option<P> {
    let args: Vec<Arg> = pairs.iter().map(|(a, _)| arg_of(a)).collect::<Option<_>>()?;
    let mut rest = self.body_form(mh, &args, body)?;
    for (i, (a, v)) in pairs.iter().enumerate().rev() {
      let arg = arg_of(a)?;
      let offset = u32::try_from(i).ok()?;
      self.depth += offset;
      let value = self.term(mh, v);
      self.depth -= offset;
      rest = P::Let(arg, Box::new(value?), Box::new(rest));
    }
    Some(rest)
  }

  /// `objBindingToLet`: a lambda over the object, binding each field with
  /// `at`.
  fn object_binding(&mut self, mh: &ModuleHash, pairs: &[(LArg, LTerm)], body: &LScope) -> Option<P> {
    let base = self.depth;
    let args: Vec<Arg> = pairs.iter().map(|(a, _)| arg_of(a)).collect::<Option<_>>()?;
    self.depth += 1;
    let inner = self.body_form(mh, &args, body);
    self.depth -= 1;
    let mut rest = inner?;
    for (i, (a, v)) in pairs.iter().enumerate().rev() {
      let field @ P::Const(Literal::String(_)) = self.term(mh, v)? else {
        return None;
      };
      let index = u32::try_from(i).ok()?;
      let object = bound("`objBind", index, base + 1 + index);
      let access = P::App(Box::new(P::Builtin(Builtin::At)), vec![field, object]);
      rest = P::Let(plain(&a.name), Box::new(access), Box::new(rest));
    }
    Some(P::Lam(vec![plain("`objBind")], Box::new(rest)))
  }

  /// A table reference, which makes up the table's definition unless the
  /// module's own of that hash is known.
  fn table(&mut self, name: &Text, module: &ModuleName, hash: &ModuleHash, ty: &LType) -> Option<P> {
    let qn = QualifiedName {
      name: name.clone(),
      module: module.clone(),
    };
    let fqn = FullyQualifiedName {
      module: module.clone(),
      name: name.clone(),
      hash: hash.clone(),
    };
    let known = if let Some(f) = self.generated.get(&qn) {
      f.hash == *hash
    } else {
      self.generated.insert(qn, fqn.clone());
      false
    };
    if !known && !self.defns.contains_key(&fqn) {
      let def = table_def(name, ty)?;
      self.defns.insert(fqn, def);
    }
    Some(P::Var {
      text: name.clone(),
      kind: NameKind::TopLevel(module.clone(), hash.clone()),
      depth: 0,
    })
  }
}

/// A step's bodies before their indices are fixed.
struct PStep {
  entity: Option<P>,
  exec: P,
  rollback: Option<P>,
}

fn emit_step(s: PStep, depth: u32) -> Step {
  let body = |p: &P| emit_body(p, depth);
  match (s.entity, s.rollback) {
    (None, None) => Step::Plain(body(&s.exec)),
    (None, Some(r)) => Step::WithRollback(body(&s.exec), body(&r)),
    (Some(e), None) => Step::LegacyEntity {
      entity: body(&e),
      body: body(&s.exec),
    },
    (Some(e), Some(r)) => Step::LegacyEntityWithRollback {
      entity: body(&e),
      body: body(&s.exec),
      rollback: body(&r),
    },
  }
}

/// `fixTreeIndices` into an arena: a variable bound at a depth below the
/// one it is used at has its index raised by the difference.
fn emit_body(p: &P, depth: u32) -> Body {
  let mut b = Body::default();
  let root = emit(&mut b, p, depth);
  b.set_root(root);
  b
}

fn emit(b: &mut Body, p: &P, depth: u32) -> ExprId {
  kda_pact_syntax::stack::grow(|| emit_inner(b, p, depth))
}

fn emit_inner(b: &mut Body, p: &P, depth: u32) -> ExprId {
  let fix = |i: u32, at: u32| if at < depth { depth - at + i } else { i };
  let e = match p {
    P::Var { text, kind, depth: at } => Expr::Var(Name {
      text: text.clone(),
      kind: match kind {
        NameKind::Bound(i) => NameKind::Bound(fix(*i, *at)),
        NameKind::Dynamic { member, index } => NameKind::Dynamic {
          member: member.clone(),
          index: fix(*index, *at),
        },
        other => other.clone(),
      },
    }),
    P::Lam(args, body) => {
      let n = u32::try_from(args.len()).unwrap_or(u32::MAX);
      Expr::Lam {
        args: args.clone(),
        body: emit(b, body, depth.saturating_add(n)),
      }
    },
    P::Nullary(body) => Expr::Nullary(emit(b, body, depth)),
    P::Let(arg, value, body) => {
      let value = emit(b, value, depth);
      let body = emit(b, body, depth + 1);
      Expr::Let {
        arg: arg.clone(),
        value,
        body,
      }
    },
    P::App(func, args) => {
      let func = emit(b, func, depth);
      let args = args.iter().map(|a| emit(b, a, depth)).collect();
      Expr::App { func, args }
    },
    P::Sequence(first, second) => {
      let first = emit(b, first, depth);
      Expr::Sequence(first, emit(b, second, depth))
    },
    P::Form(kind, args) => {
      let ids: Vec<ExprId> = args.iter().map(|a| emit(b, a, depth)).collect();
      Expr::Form(match (kind, ids.as_slice()) {
        (FormKind::And, &[x, y]) => Form::And(x, y),
        (FormKind::Or, &[x, y]) => Form::Or(x, y),
        (FormKind::If, &[cond, then, other]) => Form::If(cond, then, other),
        (FormKind::EnforceOne, &[x, y]) => Form::EnforceOne(x, y),
        (FormKind::Enforce, &[x, y]) => Form::Enforce(x, y),
        (FormKind::WithCapability, &[x, y]) => Form::WithCapability(x, y),
        (FormKind::Try, &[x, y]) => Form::Try(x, y),
        (FormKind::CreateUserGuard, &[x]) => Form::CreateUserGuard(x),
        _ => unreachable!("a special form always has its arity"),
      })
    },
    P::Builtin(n) => Expr::Builtin(*n),
    P::Const(l) => Expr::Const(l.clone()),
    P::List(items) => Expr::List(items.iter().map(|x| emit(b, x, depth)).collect()),
    P::Object(fields) => Expr::Object(fields.iter().map(|(k, v)| (k.clone(), emit(b, v, depth))).collect()),
    P::Value(v) => Expr::Value(v.clone()),
  };
  b.alloc(e, Span::default())
}

#[cfg(test)]
mod tests {
  use super::decode_legacy_module_data;
  use crate::def::Def;
  use crate::env::ModuleData;
  use crate::term::{ConstValue, Expr, Form, NameKind};

  const HASH: &str = "rE7DU8jlQL9x_MPYuniZJf5ICBTAEHAIFQCB4blofP4";

  fn module(refs: &str) -> String {
    format!(
      r#"{{"module":{{"name":{{"namespace":null,"name":"m"}},"governance":{{"keyset":"k"}},"hash":"{HASH}","code":"(module m 'k)","blessed":[],"interfaces":[],"imports":[]}},"refMap":{{{refs}}}}}"#
    )
  }

  fn defun(name: &str, args: &str, body: &str) -> String {
    format!(
      r#""{name}":{{"ref":{{"defName":"{name}","module":{{"namespace":null,"name":"m"}},"defType":"Defun","funType":{{"args":[{args}],"return":"*"}},"defBody":{{"scope":{{"list":[{body}],"type":"*"}}}},"defMeta":null,"meta":{{}}}}}}"#
    )
  }

  fn constant(name: &str, value: &str) -> String {
    format!(
      r#""{name}":{{"ref":{{"arg":{{"name":"{name}","type":"*"}},"modname":{{"namespace":null,"name":"m"}},"val":{{"raw":{{"lit":0}},"eval":{{"var":{{"direct":{{"pdval":{value}}}}}}}}},"meta":{{}}}}}}"#
    )
  }

  fn decode(json: &str) -> Option<ModuleData> {
    decode_legacy_module_data(json.as_bytes()).map(|(m, _)| m)
  }

  #[test]
  fn reads_constants_and_drops_unreadable_guards() {
    let refs = [
      constant("a", r#"{"int":3}"#),
      constant("g", r#"{"pactId":"p","name":"n"}"#),
    ]
    .join(",");
    let Some(ModuleData::Module(m)) = decode(&module(&refs)) else {
      panic!("not decoded");
    };
    assert_eq!(&*m.code, "(module m 'k)");
    let values: Vec<String> = m
      .defs
      .iter()
      .map(|d| match d {
        Def::Const(c) => match &c.value {
          ConstValue::Value(v) => v.to_string(),
          ConstValue::Term(_) => "term".into(),
        },
        _ => "other".into(),
      })
      .collect();
    assert_eq!(values, ["3", r#"{"name": "n","pactId": "p"}"#]);
  }

  #[test]
  fn unevaluated_constants_fail() {
    let raw_only = r#""a":{"ref":{"arg":{"name":"a","type":"*"},"modname":null,"val":{"raw":{"lit":0}},"meta":{}}}"#;
    assert!(decode(&module(raw_only)).is_none());
  }

  /// `(if x 1)` becomes a lambda over the missing branch whose parameter
  /// the reference indexes as 1, past the lambda's only binder.
  #[test]
  fn partial_special_forms_take_the_references_indices() {
    let body = r#"{"fun":{"var":{"f":{"var":{"direct":{"pdnat":"if"}}}}},"args":[{"var":{"b":0}},{"lit":1}]}"#;
    let Some(ModuleData::Module(module)) = decode(&module(&defun("f", r#"{"name":"x","type":"*"}"#, body))) else {
      panic!("not decoded");
    };
    let Def::Defun(f) = &module.defs[0] else {
      panic!("a defun")
    };
    let body = &f.body;
    let Expr::Lam { body: outer, .. } = body.expr(body.root()) else {
      panic!("the defun's lambda")
    };
    let Expr::Lam { body: inner, .. } = body.expr(*outer) else {
      panic!("the partial if")
    };
    let Expr::Form(Form::If(cond, _, other)) = body.expr(*inner) else {
      panic!("an if")
    };
    let index = |id| match body.expr(id) {
      Expr::Var(n) => match n.kind {
        NameKind::Bound(i) => (n.text.to_string(), i),
        _ => panic!("bound"),
      },
      _ => panic!("a variable"),
    };
    assert_eq!(index(*cond), ("x".into(), 1));
    assert_eq!(index(*other), ("`lamArg1".into(), 1));
  }

  /// Before Chainweb's `chainweb228Pact` fork a stored reference to
  /// `hash-keccak256` or `hash-poseidon` fails the module.
  #[test]
  fn keccak_and_poseidon_are_hidden_before_chainweb_2_28() {
    use super::{LegacyNatives, decode_legacy_module_data_with};
    for native in ["hash-keccak256", "hash-poseidon"] {
      let body = format!(r#"{{"var":{{"f":{{"var":{{"direct":{{"pdnat":"{native}"}}}}}}}}}}"#);
      let json = module(&defun("f", r#"{"name":"x","type":"*"}"#, &body));
      assert!(decode_legacy_module_data_with(json.as_bytes(), LegacyNatives::All).is_some());
      assert!(decode_legacy_module_data_with(json.as_bytes(), LegacyNatives::WithoutKeccakAndPoseidon).is_none());
    }
  }

  #[test]
  fn interfaces_are_hashed_by_name() {
    let json = r#"{"module":{"name":{"namespace":"ns","name":"i"},"code":"","imports":[]},"refMap":{}}"#;
    let Some(ModuleData::Interface(i)) = decode(json) else {
      panic!("not decoded");
    };
    assert_eq!(&i.hash.0.0[..], &kda_pact_crypto::blake2b_256(b"ns.i")[..]);
    assert!(i.defs.is_empty());
  }
}
