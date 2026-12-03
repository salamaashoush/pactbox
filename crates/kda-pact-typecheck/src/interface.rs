//! What a module or interface offers its callers, as one model every
//! reader of a module's surface shares: the breaking-change check of a
//! deploy, module pages, call forms and generated code. Declared types
//! come from the lowered module, inferred ones from the checker's
//! signatures, docs from the parsed source.

use std::collections::BTreeMap;

use kda_pact_ir::{
  Arg, CapMeta, ConstValue, Def, Expr, Governance, IfCapMeta, IfDef, Literal, ManagedMeta, ModuleData, Span, Step,
};
use kda_pact_syntax::ast::{Item, ModuleItem, SyntaxToken};
use kda_pact_value::{ModuleHash, ModuleName, PactValue, Schema, Text, Type};

use crate::Signature;

#[derive(Clone, Debug)]
pub struct ModuleInterface {
  pub name: ModuleName,
  pub hash: ModuleHash,
  /// `None` for an interface.
  pub governance: Option<Governance>,
  pub docs: Option<String>,
  pub implements: Vec<ModuleName>,
  pub imports: Vec<ModuleName>,
  /// In source order.
  pub members: Vec<Member>,
}

#[derive(Clone, Debug)]
pub struct Member {
  pub name: Text,
  pub docs: Option<String>,
  pub kind: MemberKind,
}

#[derive(Clone, Debug)]
pub enum MemberKind {
  Function(Callable),
  Capability {
    callable: Callable,
    meta: CapabilityMeta,
  },
  Pact {
    callable: Callable,
    /// Whether each step has a rollback; `None` in an interface, which
    /// declares no steps.
    steps: Option<Vec<bool>>,
  },
  Schema(Schema),
  Table(Schema),
  Constant {
    ty: Typed,
    /// The value when the definition is a literal.
    value: Option<PactValue>,
  },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Callable {
  pub params: Vec<Param>,
  pub result: Typed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
  pub name: Text,
  pub ty: Typed,
}

/// A type as declared, and as inference fixed it where the declaration is
/// missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typed {
  pub declared: Option<Type>,
  pub inferred: Option<Type>,
}

impl Typed {
  /// The declared type, else the inferred one.
  #[must_use]
  pub fn get(&self) -> Option<&Type> {
    self.declared.as_ref().or(self.inferred.as_ref())
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityMeta {
  Plain,
  Event,
  /// `@managed` alone.
  ManagedAuto,
  /// `@managed param manager`; the manager as resolved in a module, as
  /// written in an interface.
  Managed {
    index: u32,
    param: Text,
    manager: Option<Text>,
  },
}

impl CapabilityMeta {
  /// Whether acquiring the capability emits an event, as `@event` and
  /// `@managed` capabilities do.
  #[must_use]
  pub fn emits(&self) -> bool {
    !matches!(self, Self::Plain)
  }
}

impl Member {
  #[must_use]
  pub fn keyword(&self) -> &'static str {
    match self.kind {
      MemberKind::Function(_) => "defun",
      MemberKind::Capability { .. } => "defcap",
      MemberKind::Pact { .. } => "defpact",
      MemberKind::Schema(_) => "defschema",
      MemberKind::Table(_) => "deftable",
      MemberKind::Constant { .. } => "defconst",
    }
  }

  /// The parameters of a function, capability or defpact.
  #[must_use]
  pub fn callable(&self) -> Option<&Callable> {
    match &self.kind {
      MemberKind::Function(c) | MemberKind::Capability { callable: c, .. } | MemberKind::Pact { callable: c, .. } => {
        Some(c)
      },
      _ => None,
    }
  }
}

impl ModuleInterface {
  /// The interface of `data`, with the checker's `signatures` of it
  /// (empty when it was not checked) and its source form, which holds the
  /// docs, where there is one.
  #[must_use]
  pub fn new(data: &ModuleData, signatures: &[Signature], source: Option<Item<'_>>) -> Self {
    let docs = Docs::read(source);
    let inferred = |name: &str| signatures.iter().find(|s| *s.name == *name);
    let mut spans: Vec<(Span, Member)> = Vec::new();
    match data {
      ModuleData::Module(m) => {
        for def in &m.defs {
          let name = def.name();
          let sig = inferred(name);
          let (span, kind) = match def {
            Def::Defun(f) => (&f.span, MemberKind::Function(callable(&f.args, &f.spec, sig))),
            Def::Cap(c) => (
              &c.span,
              MemberKind::Capability {
                callable: callable(&c.args, &c.spec, sig),
                meta: match &c.meta {
                  CapMeta::Event => CapabilityMeta::Event,
                  CapMeta::Unmanaged => CapabilityMeta::Plain,
                  CapMeta::Managed(ManagedMeta::Auto) => CapabilityMeta::ManagedAuto,
                  CapMeta::Managed(ManagedMeta::User { index, param, manager }) => CapabilityMeta::Managed {
                    index: *index,
                    param: param.clone(),
                    manager: Some(Text::from(format!("{}.{}", manager.module, manager.name))),
                  },
                },
              },
            ),
            Def::Pact(p) => (
              &p.span,
              MemberKind::Pact {
                callable: callable(&p.args, &p.spec, sig),
                steps: Some(
                  p.steps
                    .iter()
                    .map(|s| matches!(s, Step::WithRollback(..) | Step::LegacyEntityWithRollback { .. }))
                    .collect(),
                ),
              },
            ),
            Def::Schema(s) => (&s.span, MemberKind::Schema(s.schema.clone())),
            Def::Table(t) => (&t.span, MemberKind::Table(t.schema.clone())),
            Def::Const(c) => (&c.span, constant(c, sig)),
          };
          spans.push((span.clone(), docs.member(name, kind)));
        }
      },
      ModuleData::Interface(i) => {
        for def in &i.defs {
          let name = def.name();
          let sig = inferred(name);
          let (span, kind) = match def {
            IfDef::Defun(f) => (&f.span, MemberKind::Function(callable(&f.args, &f.spec, sig))),
            IfDef::Cap(c) => (
              &c.span,
              MemberKind::Capability {
                callable: callable(&c.args, &c.spec, sig),
                meta: match &c.meta {
                  IfCapMeta::Event => CapabilityMeta::Event,
                  IfCapMeta::Unmanaged => CapabilityMeta::Plain,
                  IfCapMeta::Managed(None) => CapabilityMeta::ManagedAuto,
                  IfCapMeta::Managed(Some(m)) => CapabilityMeta::Managed {
                    index: m.index,
                    param: m.param.clone(),
                    manager: Some(m.manager.clone()),
                  },
                },
              },
            ),
            IfDef::Pact(p) => (
              &p.span,
              MemberKind::Pact {
                callable: callable(&p.args, &p.spec, sig),
                steps: None,
              },
            ),
            IfDef::Schema(s) => (&s.span, MemberKind::Schema(s.schema.clone())),
            IfDef::Const(c) => (&c.span, constant(c, sig)),
          };
          spans.push((span.clone(), docs.member(name, kind)));
        }
      },
    }
    spans.sort_by_key(|(span, _)| span.start);
    let (governance, implements, imports) = match data {
      ModuleData::Module(m) => (
        Some(m.governance.clone()),
        m.implements.clone(),
        m.imports.iter().map(|i| i.module.clone()).collect(),
      ),
      ModuleData::Interface(i) => (None, Vec::new(), i.imports.iter().map(|i| i.module.clone()).collect()),
    };
    Self {
      name: data.name().clone(),
      hash: data.hash().clone(),
      governance,
      docs: docs.module,
      implements,
      imports,
      members: spans.into_iter().map(|(_, m)| m).collect(),
    }
  }

  #[must_use]
  pub fn is_interface(&self) -> bool {
    self.governance.is_none()
  }

  #[must_use]
  pub fn member(&self, name: &str) -> Option<&Member> {
    self.members.iter().find(|m| *m.name == *name)
  }
}

fn callable(args: &[Arg], spec: &Arg, sig: Option<&Signature>) -> Callable {
  Callable {
    params: args
      .iter()
      .enumerate()
      .map(|(i, a)| Param {
        name: a.name.clone(),
        ty: typed(
          a.ty.as_ref(),
          sig.and_then(|s| s.params.get(i)).and_then(Option::as_ref),
        ),
      })
      .collect(),
    result: typed(spec.ty.as_ref(), sig.and_then(|s| s.result.as_ref())),
  }
}

fn typed(declared: Option<&Type>, inferred: Option<&Type>) -> Typed {
  Typed {
    declared: declared.cloned(),
    inferred: if declared.is_some() { None } else { inferred.cloned() },
  }
}

fn constant(c: &kda_pact_ir::DefConst, sig: Option<&Signature>) -> MemberKind {
  let value = match &c.value {
    ConstValue::Value(v) => Some(v.clone()),
    ConstValue::Term(body) => match body.expr(body.root()) {
      Expr::Const(literal) => Some(match literal {
        Literal::String(s) => PactValue::String(s.clone()),
        Literal::Integer(i) => PactValue::Integer(i.clone()),
        Literal::Decimal(d) => PactValue::Decimal(d.clone()),
        Literal::Unit => PactValue::Unit,
        Literal::Bool(b) => PactValue::Bool(*b),
      }),
      Expr::Value(v) => Some(v.clone()),
      _ => None,
    },
  };
  MemberKind::Constant {
    ty: typed(c.spec.ty.as_ref(), sig.and_then(|s| s.result.as_ref())),
    value,
  }
}

/// The docstrings of a module form and its members, by member name.
#[derive(Default)]
struct Docs {
  module: Option<String>,
  members: BTreeMap<String, String>,
}

impl Docs {
  fn read(source: Option<Item<'_>>) -> Self {
    let (docs, items) = match source {
      Some(Item::Module(m)) => (m.docs(), m.items().collect::<Vec<_>>()),
      Some(Item::Interface(i)) => (i.docs(), i.items().collect()),
      _ => return Self::default(),
    };
    let text = |t: Option<SyntaxToken<'_>>| t.and_then(SyntaxToken::string_value);
    let members = items
      .into_iter()
      .filter_map(|item| {
        let (name, docs) = match item {
          ModuleItem::Defun(d) => (d.name(), d.docs()),
          ModuleItem::Defcap(d) => (d.name(), d.docs()),
          ModuleItem::Defpact(d) => (d.name(), d.docs()),
          ModuleItem::Defconst(d) => (d.name(), d.docs()),
          ModuleItem::Defschema(d) => (d.name(), d.docs()),
          ModuleItem::Deftable(d) => (d.name(), d.docs()),
          ModuleItem::Defcircuit(d) => (d.name(), d.docs()),
          ModuleItem::Defledger(d) => (d.name(), d.docs()),
          ModuleItem::Defenum(d) => (d.name(), d.docs()),
          ModuleItem::Definit(_) | ModuleItem::Use(_) | ModuleItem::Implements(_) | ModuleItem::Bless(_) => {
            return None;
          },
        };
        Some((name?.text().to_owned(), text(docs)?))
      })
      .collect();
    Self {
      module: text(docs),
      members,
    }
  }

  fn member(&self, name: &str, kind: MemberKind) -> Member {
    Member {
      name: Text::from(name),
      docs: self.members.get(name).cloned(),
      kind,
    }
  }
}
