//! Stored modules and interfaces read back, as the reference's decoder
//! reads them: every failure is `None`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_syntax::LineCol;
use kda_pact_value::cbor::decode::{
  Decoder, ListLen, decode_decimal, decode_fully_qualified_name, decode_keyset_name, decode_module_hash,
  decode_module_name, decode_pact_value, decode_schema, decode_type, document,
};
use kda_pact_value::{Field, FullyQualifiedName, Hash, ModuleName, QualifiedName, Schema, Text};

use super::Locations;
use crate::builtin::Builtin;
use crate::def::{
  CapMeta, Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, Governance, IfCapMeta, IfDef, IfDefCap,
  IfDefPact, IfDefun, IfManaged, Import, Interface, ManagedMeta, Module, Step,
};
use crate::env::ModuleData;
use crate::model::Models;
use crate::term::{Arg, Body, ConstValue, Expr, ExprId, Form, HostNativeId, Literal, Name, NameKind, SourceName, Span};

/// A stored module or interface row, written with `locations`, and the
/// definitions of other modules it depends on. Spans read from the chain's
/// encoding keep only their start lines.
#[must_use]
pub fn decode_module_data(
  stored: &[u8],
  locations: Locations,
) -> Option<(ModuleData, BTreeMap<FullyQualifiedName, Def>)> {
  let mut r = Reader {
    d: Decoder::new(document(stored)?),
    locations,
    source: SourceName::default(),
  };
  r.d.array_of(2)?;
  let md = match r.d.uint()? {
    0 => ModuleData::Module(Arc::new(r.module()?)),
    1 => ModuleData::Interface(Arc::new(r.interface()?)),
    _ => return None,
  };
  let n = r.d.map_len()?;
  let mut deps = BTreeMap::new();
  for _ in 0..n {
    let fqn = decode_fully_qualified_name(&mut r.d)?;
    let def = r.def(&fqn.module)?;
    deps.insert(fqn, def);
  }
  Some((md, deps))
}

struct Reader<'a> {
  d: Decoder<'a>,
  locations: Locations,
  /// The last source name read, shared by the spans that repeat it.
  source: SourceName,
}

impl Reader<'_> {
  fn info(&mut self) -> Option<Span> {
    let pos = |d: &mut Decoder<'_>| {
      let line = u32::try_from(d.uint()?).ok()?;
      let col = u32::try_from(d.uint()?).ok()?;
      Some(LineCol { line, col })
    };
    match self.locations {
      Locations::Erased => None,
      Locations::Line => {
        let line = u32::try_from(self.d.uint()?).ok()?;
        let at = LineCol { line, col: 0 };
        Some(Span {
          source: SourceName::default(),
          start: at,
          end: at,
        })
      },
      Locations::Span => {
        self.d.array_of(2)?;
        let name = self.d.text()?;
        if name != self.source.as_str() {
          self.source = SourceName::new(name);
        }
        self.d.array_of(4)?;
        let start = pos(&mut self.d)?;
        let end = pos(&mut self.d)?;
        Some(Span {
          source: self.source.clone(),
          start,
          end,
        })
      },
    }
  }

  /// A Haskell list whose items need the reader, not just the decoder.
  fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
    match self.d.list_header()? {
      ListLen::Definite(n) => (0..n).map(|_| item(self)).collect(),
      ListLen::Indefinite => {
        let mut items = Vec::new();
        while !self.d.end_of_list()? {
          items.push(item(self)?);
        }
        Some(items)
      },
    }
  }

  fn module(&mut self) -> Option<Module> {
    self.d.array_of(9)?;
    let name = decode_module_name(&mut self.d)?;
    let governance = match self.d.constructor_of(2)? {
      0 => Governance::KeySet(decode_keyset_name(&mut self.d)?),
      1 => Governance::Capability(decode_fully_qualified_name(&mut self.d)?),
      _ => return None,
    };
    let defs = self.list(|r| r.def(&name))?;
    let blessed = self.d.set(decode_module_hash)?;
    let imports = self.d.list(import)?;
    let implements = self.d.list(decode_module_name)?;
    let hash = decode_module_hash(&mut self.d)?;
    let tx_hash = Hash(self.d.bytes()?.into());
    let span = self.info()?;
    Some(Module {
      name,
      governance,
      defs,
      blessed,
      imports,
      implements,
      hash,
      tx_hash,
      code: Text::default(),
      models: Models::default(),
      extended: crate::extended::ModuleExtended::default(),
      span,
    })
  }

  fn interface(&mut self) -> Option<Interface> {
    self.d.array_of(6)?;
    let name = decode_module_name(&mut self.d)?;
    let defs = self.list(|r| r.if_def(&name))?;
    let imports = self.d.list(import)?;
    let hash = decode_module_hash(&mut self.d)?;
    let tx_hash = Hash(self.d.bytes()?.into());
    let span = self.info()?;
    Some(Interface {
      name,
      defs,
      imports,
      hash,
      tx_hash,
      code: Text::default(),
      models: Models::default(),
      extended: crate::extended::ModuleExtended::default(),
      span,
    })
  }

  fn arg(&mut self) -> Option<Arg> {
    self.d.array_of(3)?;
    let name = self.d.shared_text()?;
    let ty = if self.d.maybe_present()? {
      Some(decode_type(&mut self.d)?)
    } else {
      None
    };
    let span = self.info()?;
    Some(Arg { name, ty, span })
  }

  fn args(&mut self) -> Option<Vec<Arg>> {
    self.list(Self::arg)
  }

  /// `[name, fields, info]`; the schema is named in `module`.
  fn schema(&mut self, module: &ModuleName) -> Option<DefSchema> {
    self.d.array_of(3)?;
    let name = self.d.shared_text()?;
    let n = self.d.map_len()?;
    let mut fields = BTreeMap::new();
    for _ in 0..n {
      let field = Field(self.d.shared_text()?);
      fields.insert(field, decode_type(&mut self.d)?);
    }
    let span = self.info()?;
    let schema = Schema {
      name: QualifiedName {
        name: name.clone(),
        module: module.clone(),
      },
      fields,
    };
    Some(DefSchema { name, schema, span })
  }

  fn constant(&mut self) -> Option<DefConst> {
    self.d.array_of(3)?;
    let spec = self.arg()?;
    let value = match self.d.constructor_of(2)? {
      0 => ConstValue::Term(self.body()?),
      1 => ConstValue::Value(decode_pact_value(&mut self.d)?),
      _ => return None,
    };
    let span = self.info()?;
    Some(DefConst { spec, value, span })
  }

  fn def(&mut self, module: &ModuleName) -> Option<Def> {
    Some(match self.d.constructor_of(2)? {
      0 => {
        self.d.array_of(4)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let body = self.body()?;
        let span = self.info()?;
        Def::Defun(Defun { spec, args, body, span })
      },
      1 => Def::Const(self.constant()?),
      2 => {
        self.d.array_of(5)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let body = self.body()?;
        let meta = match self.d.constructor()? {
          0 => CapMeta::Event,
          1 => CapMeta::Managed(match self.d.constructor()? {
            0 => {
              let (index, param) = managed_param(&mut self.d)?;
              let manager = decode_fully_qualified_name(&mut self.d)?;
              ManagedMeta::User { index, param, manager }
            },
            1 => ManagedMeta::Auto,
            _ => return None,
          }),
          2 => CapMeta::Unmanaged,
          _ => return None,
        };
        let span = self.info()?;
        Def::Cap(DefCap {
          spec,
          args,
          body,
          meta,
          span,
        })
      },
      3 => Def::Schema(self.schema(module)?),
      4 => {
        self.d.array_of(3)?;
        let name = self.d.shared_text()?;
        let schema = decode_schema(&mut self.d)?;
        let span = self.info()?;
        Def::Table(DefTable { name, schema, span })
      },
      5 => {
        self.d.array_of(4)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let steps = self.list(|r| match r.d.constructor()? {
          0 => Some(Step::Plain(r.body()?)),
          1 => Some(Step::WithRollback(r.body()?, r.body()?)),
          2 => Some(Step::LegacyEntity {
            entity: r.body()?,
            body: r.body()?,
          }),
          3 => Some(Step::LegacyEntityWithRollback {
            entity: r.body()?,
            body: r.body()?,
            rollback: r.body()?,
          }),
          _ => None,
        })?;
        let span = self.info()?;
        Def::Pact(DefPact {
          spec,
          args,
          steps,
          span,
        })
      },
      _ => return None,
    })
  }

  fn if_def(&mut self, module: &ModuleName) -> Option<IfDef> {
    Some(match self.d.constructor_of(2)? {
      0 => {
        self.d.array_of(3)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let span = self.info()?;
        IfDef::Defun(IfDefun { spec, args, span })
      },
      1 => IfDef::Const(self.constant()?),
      2 => {
        self.d.array_of(4)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let meta = match self.d.constructor()? {
          0 => IfCapMeta::Event,
          1 => IfCapMeta::Managed(match self.d.constructor()? {
            0 => {
              let (index, param) = managed_param(&mut self.d)?;
              let manager = self.d.shared_text()?;
              Some(IfManaged { index, param, manager })
            },
            1 => None,
            _ => return None,
          }),
          2 => IfCapMeta::Unmanaged,
          _ => return None,
        };
        let span = self.info()?;
        IfDef::Cap(IfDefCap { spec, args, meta, span })
      },
      3 => IfDef::Schema(self.schema(module)?),
      4 => {
        self.d.array_of(3)?;
        let spec = self.arg()?;
        let args = self.args()?;
        let span = self.info()?;
        IfDef::Pact(IfDefPact { spec, args, span })
      },
      _ => return None,
    })
  }

  fn body(&mut self) -> Option<Body> {
    let mut body = Body::default();
    let root = self.expr(&mut body)?;
    body.set_root(root);
    Some(body)
  }

  fn expr(&mut self, b: &mut Body) -> Option<ExprId> {
    kda_pact_syntax::stack::grow(|| self.expr_inner(b))
  }

  fn expr_inner(&mut self, b: &mut Body) -> Option<ExprId> {
    let e = match self.d.constructor()? {
      0 => Expr::Var(name(&mut self.d)?),
      1 => {
        let args = self.args()?;
        let body = self.expr(b)?;
        Expr::Lam { args, body }
      },
      2 => {
        let arg = self.arg()?;
        let value = self.expr(b)?;
        let body = self.expr(b)?;
        Expr::Let { arg, value, body }
      },
      3 => {
        let func = self.expr(b)?;
        let args = self.list(|r| r.expr(b))?;
        Expr::App { func, args }
      },
      4 => {
        let first = self.expr(b)?;
        let second = self.expr(b)?;
        Expr::Sequence(first, second)
      },
      5 => Expr::Nullary(self.expr(b)?),
      6 => Expr::Form(self.form(b)?),
      7 => {
        let ordinal = self.d.uint()?;
        match u8::try_from(ordinal).ok().and_then(Builtin::from_ordinal) {
          Some(builtin) => Expr::Builtin(builtin),
          None if self.locations == Locations::Span => {
            let native = ordinal.checked_sub(Builtin::ALL.len() as u64)?;
            Expr::HostNative(HostNativeId(u16::try_from(native).ok()?))
          },
          None => return None,
        }
      },
      8 => Expr::Const(literal(&mut self.d)?),
      9 => Expr::List(self.list(|r| r.expr(b))?),
      10 => Expr::Object(self.list(|r| {
        r.d.array_of(2)?;
        let field = Field(r.d.shared_text()?);
        Some((field, r.expr(b)?))
      })?),
      11 => Expr::Value(decode_pact_value(&mut self.d)?),
      _ => return None,
    };
    let span = self.info()?;
    Some(b.alloc(e, span))
  }

  fn form(&mut self, b: &mut Body) -> Option<Form> {
    let tag = self.d.constructor()?;
    let mut next = || self.expr(b);
    Some(match tag {
      0 => Form::And(next()?, next()?),
      1 => Form::Or(next()?, next()?),
      2 => Form::If(next()?, next()?, next()?),
      3 => Form::EnforceOne(next()?, next()?),
      4 => Form::Enforce(next()?, next()?),
      5 => Form::WithCapability(next()?, next()?),
      6 => Form::Try(next()?, next()?),
      7 => Form::CreateUserGuard(next()?),
      8 => Form::Error(next()?),
      9 => Form::Pure(next()?),
      _ => return None,
    })
  }
}

fn import(d: &mut Decoder<'_>) -> Option<Import> {
  d.array_of(3)?;
  let module = decode_module_name(d)?;
  let hash = if d.maybe_present()? {
    Some(decode_module_hash(d)?)
  } else {
    None
  };
  let imported = if d.maybe_present()? {
    Some(d.list(Decoder::shared_text)?)
  } else {
    None
  };
  Some(Import { module, hash, imported })
}

fn managed_param(d: &mut Decoder<'_>) -> Option<(u32, Text)> {
  d.array_of(2)?;
  let index = u32::try_from(d.uint()?).ok()?;
  Some((index, d.shared_text()?))
}

fn name(d: &mut Decoder<'_>) -> Option<Name> {
  d.array_of(2)?;
  let text = d.shared_text()?;
  let index = |d: &mut Decoder<'_>| u32::try_from(d.uint()?).ok();
  let kind = match d.constructor()? {
    0 => NameKind::Bound(index(d)?),
    1 => NameKind::TopLevel(decode_module_name(d)?, decode_module_hash(d)?),
    2 => NameKind::ModRef(decode_module_name(d)?, d.list(decode_module_name)?),
    3 => {
      d.array_of(2)?;
      let member = d.shared_text()?;
      NameKind::Dynamic {
        member,
        index: index(d)?,
      }
    },
    _ => return None,
  };
  Some(Name { text, kind })
}

fn literal(d: &mut Decoder<'_>) -> Option<Literal> {
  Some(match d.constructor()? {
    0 => Literal::String(d.shared_text()?),
    1 => Literal::Integer(d.integer()?),
    2 => Literal::Decimal(decode_decimal(d)?),
    3 => Literal::Unit,
    4 => Literal::Bool(d.bool()?),
    _ => return None,
  })
}
