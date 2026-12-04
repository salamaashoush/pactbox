//! Opt-in desugaring for extended types (`LowerOptions::extended_types`) and
//! Pact syntax sugars (`LowerOptions::syntax_sugars`).

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_num::Integer;
use kda_pact_syntax::ast::{self, Expr as AstExpr, ModuleItem, NameParts, SyntaxToken, Type as AstType, TypeArg};
use kda_pact_value::{Field, PrimType, Text};

use super::desugar::{
  ArgSrc, Desugarer, FormKind, Node, PName, Result, SArg, SDef, SDefKind, SType, Signature, Term, apply_builtin, err,
  group, node, seq, text,
};
use crate::builtin::Builtin;
use crate::error::LowerErrorKind as K;
use crate::extended::{CircuitDecl, ExtType, FnExtTypes, LedgerKind};
use crate::term::{Literal, Span};

const BIND_OBJECT: &str = "#bindObject";

pub(super) struct ExtSignature {
  pub sig: Signature,
  pub ext: FnExtTypes,
}

struct LedgerSpec {
  kind: LedgerKind,
  value_stype: Option<SType>,
  schema_ref: Option<PName>,
}

pub(super) fn none_expr(span: Span) -> Node {
  node(
    Term::Object(vec![
      (
        Field(Text::from("is-some")),
        node(Term::Const(Literal::Bool(false)), span.clone()),
      ),
      (
        Field(Text::from("value")),
        node(Term::Const(Literal::Integer(Integer::ZERO)), span.clone()),
      ),
    ]),
    span,
  )
}

impl Desugarer<'_> {
  pub(super) fn is_local(&self, name: &str) -> bool {
    self.ctx.borrow().locals.contains_key(name)
  }

  pub(super) fn with_locals<T>(
    &self,
    names: impl IntoIterator<Item = Text>,
    f: impl FnOnce() -> Result<T>,
  ) -> Result<T> {
    if !self.options.syntax_sugars {
      return f();
    }
    let entered: Vec<Text> = names.into_iter().collect();
    if entered.is_empty() {
      return f();
    }
    {
      let mut ctx = self.ctx.borrow_mut();
      for name in &entered {
        let count = ctx.locals.entry(name.clone()).or_insert(0);
        *count = count.saturating_add(1);
      }
    }
    let res = f();
    {
      let mut ctx = self.ctx.borrow_mut();
      for name in entered {
        if let Some(count) = ctx.locals.get_mut(&name) {
          *count = count.saturating_sub(1);
          if *count == 0 {
            ctx.locals.remove(&name);
          }
        }
      }
    }
    res
  }

  fn fresh_name(&self, prefix: &str) -> Text {
    let mut ctx = self.ctx.borrow_mut();
    let n = ctx.fresh_counter;
    ctx.fresh_counter = n.saturating_add(1);
    Text::from(format!("{prefix}_{n}"))
  }

  /// Resolves an AST type annotation under the current `LowerOptions`,
  /// returning the core Pact [`SType`] and (when extended types or sugars are
  /// enabled) the full [`ExtType`].
  pub(super) fn ty_checked(&self, t: AstType<'_>) -> Result<(SType, Option<ExtType>)> {
    if !self.options.extended_types && !self.options.syntax_sugars {
      return Ok((self.ty(t), None));
    }
    let (st, et) = self.ty_ext(t)?;
    Ok((st, Some(et)))
  }

  /// [`Self::ty_checked`] for an annotation with no other record, keeping
  /// its extended type in [`crate::ModuleExtended::binder_types`].
  pub(super) fn binder_ty(&self, name: &Text, t: AstType<'_>, span: Span) -> Result<SType> {
    let (st, et) = self.ty_checked(t)?;
    if let Some(et) = et {
      self
        .ctx
        .borrow_mut()
        .extended
        .binder_types
        .push((name.clone(), et, span));
    }
    Ok(st)
  }

  pub(super) fn ty_ext(&self, t: AstType<'_>) -> Result<(SType, ExtType)> {
    match t {
      AstType::Named(tok) => self.named_ext_type(tok),
      AstType::List(_) => match t.element() {
        Some(el) => {
          let (st, et) = self.ty_ext(el)?;
          Ok((SType::List(Box::new(st)), ExtType::List(Box::new(et))))
        },
        None => Ok((SType::List(Box::new(SType::Any)), ExtType::List(Box::new(ExtType::Any)))),
      },
      AstType::ModRef(_) => {
        let ifaces: Vec<_> = t.interfaces().map(|r| self.module_ref(Some(r))).collect();
        Ok((SType::ModRef(ifaces.clone()), ExtType::ModRef(ifaces)))
      },
      AstType::Schema { head, schema } => {
        let st = self.ty(t);
        let schema_name = match schema.parts() {
          Some(NameParts::Bare(n) | NameParts::Dynamic { reference: n, .. }) => Text::from(n.text()),
          Some(NameParts::Qualified { name, .. }) => Text::from(name.text()),
          None => Text::from(""),
        };
        let _ = head;
        Ok((st, ExtType::Object(schema_name)))
      },
      AstType::App(app) => self.app_ext_type(app),
    }
  }

  fn named_ext_type(&self, tok: SyntaxToken<'_>) -> Result<(SType, ExtType)> {
    let name = tok.text();
    let span = self.token_span(Some(tok));
    let standard = match name {
      "integer" => Some((SType::Prim(PrimType::Integer), ExtType::Prim(PrimType::Integer))),
      "bool" => Some((SType::Prim(PrimType::Bool), ExtType::Prim(PrimType::Bool))),
      "unit" => Some((SType::Prim(PrimType::Unit), ExtType::Prim(PrimType::Unit))),
      "guard" | "keyset" => Some((SType::Prim(PrimType::Guard), ExtType::Prim(PrimType::Guard))),
      "decimal" => Some((SType::Prim(PrimType::Decimal), ExtType::Prim(PrimType::Decimal))),
      "time" => Some((SType::Prim(PrimType::Time), ExtType::Prim(PrimType::Time))),
      "string" => Some((SType::Prim(PrimType::String), ExtType::Prim(PrimType::String))),
      "list" => Some((SType::AnyList, ExtType::List(Box::new(ExtType::Any)))),
      "object" => Some((SType::AnyObject, ExtType::AnyObject)),
      _ => None,
    };
    if let Some(pair) = standard {
      return Ok(pair);
    }
    if self.options.extended_types {
      let ext = match name {
        "u8" => Some((SType::Prim(PrimType::Integer), ExtType::U8)),
        "u16" => Some((SType::Prim(PrimType::Integer), ExtType::U16)),
        "u32" => Some((SType::Prim(PrimType::Integer), ExtType::U32)),
        "u64" => Some((SType::Prim(PrimType::Integer), ExtType::U64)),
        "u128" => Some((SType::Prim(PrimType::Integer), ExtType::U128)),
        "i64" => Some((SType::Prim(PrimType::Integer), ExtType::I64)),
        "i128" => Some((SType::Prim(PrimType::Integer), ExtType::I128)),
        "field" => Some((SType::Prim(PrimType::Integer), ExtType::Field)),
        "bytes16" => Some((SType::Prim(PrimType::String), ExtType::Bytes(16))),
        "bytes32" => Some((SType::Prim(PrimType::String), ExtType::Bytes(32))),
        "bytes64" => Some((SType::Prim(PrimType::String), ExtType::Bytes(64))),
        "pubkey" => Some((SType::Prim(PrimType::String), ExtType::PubKey)),
        "contract-addr" => Some((SType::Prim(PrimType::String), ExtType::ContractAddr)),
        "jubjub-point" => Some((SType::AnyObject, ExtType::JubjubPoint)),
        _ => None,
      };
      if let Some(pair) = ext {
        return Ok(pair);
      }
    }
    if self.options.syntax_sugars && self.ctx.borrow().extended.enums.contains_key(name) {
      return Ok((SType::Prim(PrimType::String), ExtType::Enum(Text::from(name))));
    }
    err(K::UnboundTypeVariable(Text::from(name)), span)
  }

  fn app_ext_type(&self, app: ast::TypeApp<'_>) -> Result<(SType, ExtType)> {
    let span = self.span(app.0);
    if !self.options.extended_types {
      return err(K::InvalidSyntax("parameterized types require extended_types"), span);
    }
    let head = app.head().map_or("", SyntaxToken::text);
    let args: Vec<_> = app.args().collect();
    match (head, args.as_slice()) {
      ("bytes", [TypeArg::Int(n)]) => {
        let len = parse_positive_u32(*n, span)?;
        Ok((SType::Prim(PrimType::String), ExtType::Bytes(len)))
      },
      ("vec", [TypeArg::Int(n), TypeArg::Type(t)]) => {
        let len = parse_positive_u32(*n, span)?;
        let (st, et) = self.ty_ext(*t)?;
        Ok((SType::List(Box::new(st)), ExtType::Vec(len, Box::new(et))))
      },
      ("maybe", [TypeArg::Type(t)]) => {
        let (_, et) = self.ty_ext(*t)?;
        Ok((SType::AnyObject, ExtType::Maybe(Box::new(et))))
      },
      ("either", [TypeArg::Type(a), TypeArg::Type(b)]) => {
        let (_, ea) = self.ty_ext(*a)?;
        let (_, eb) = self.ty_ext(*b)?;
        Ok((SType::AnyObject, ExtType::Either(Box::new(ea), Box::new(eb))))
      },
      ("list", [TypeArg::Type(t)]) => {
        let (st, et) = self.ty_ext(*t)?;
        Ok((SType::List(Box::new(st)), ExtType::List(Box::new(et))))
      },
      ("cell" | "map" | "set" | "merkle-tree" | "historic-merkle-tree" | "private-tree" | "nullifier", _) => err(
        K::InvalidSyntax("ledger type constructors are only valid in defledger"),
        span,
      ),
      _ => err(K::InvalidSyntax("invalid parameterized type"), span),
    }
  }

  pub(super) fn prepass_module(&self, m: ast::Module<'_>) -> Result<()> {
    // First pass: collect all `defenum` declarations so ledgers, schemas, and
    // functions can reference enum types regardless of source order.
    for item in m.items() {
      if let ModuleItem::Defenum(e) = item {
        let span = self.span(e.0);
        let name = text(e.name());
        let mut variants = Vec::new();
        let mut seen = BTreeSet::new();
        for tok in e.variants() {
          let v = Text::from(tok.text());
          if !seen.insert(v.clone()) {
            return err(
              K::InvalidSyntax("duplicate variant in defenum"),
              self.token_span(Some(tok)),
            );
          }
          variants.push(v);
        }
        if variants.is_empty() {
          return err(K::InvalidSyntax("defenum must declare at least one variant"), span);
        }
        let mut ctx = self.ctx.borrow_mut();
        if ctx.extended.enums.contains_key(&name) {
          return err(K::InvalidSyntax("duplicate defenum in module"), span);
        }
        ctx.extended.enums.insert(name, variants);
      }
    }
    // Second pass: collect all `defledger` declarations so `ledger.*` calls can
    // inspect table kinds in any order.
    for item in m.items() {
      if let ModuleItem::Defledger(l) = item {
        let span = self.span(l.0);
        let name = text(l.name());
        let Some(ty) = l.ty() else {
          return err(K::InvalidSyntax("defledger requires a type specification"), span);
        };
        let spec = self.parse_ledger_spec(ty, span.clone())?;
        let mut ctx = self.ctx.borrow_mut();
        if ctx.extended.ledger_decls.contains_key(&name) {
          return err(K::InvalidSyntax("duplicate defledger in module"), span);
        }
        ctx.extended.ledger_decls.insert(name, spec.kind);
      }
    }
    Ok(())
  }

  /// Parses a `defledger` type specification into a [`LedgerSpec`].
  fn parse_ledger_spec(&self, ty: AstType<'_>, span: Span) -> Result<LedgerSpec> {
    let bare = |kind| LedgerSpec {
      kind,
      value_stype: None,
      schema_ref: None,
    };
    let with_val = |kind, st, schema_ref| LedgerSpec {
      kind,
      value_stype: Some(st),
      schema_ref,
    };
    match ty {
      AstType::Named(tok) if tok.text() == "counter" => Ok(bare(LedgerKind::Counter)),
      AstType::Named(tok) if tok.text() == "nullifier" => Ok(bare(LedgerKind::Nullifier(ExtType::Bytes(32)))),
      AstType::App(app) => {
        let head = app.head().map_or("", SyntaxToken::text);
        let args: Vec<_> = app.args().collect();
        match (head, args.as_slice()) {
          ("cell", [TypeArg::Type(t)]) => {
            let (st, et, schema_ref) = self.ledger_value_type(*t)?;
            Ok(with_val(LedgerKind::Cell(et), st, schema_ref))
          },
          ("map", [TypeArg::Type(k), TypeArg::Type(v)]) => {
            let (_, ek) = self.ty_ext(*k)?;
            let (sv, ev, schema_ref) = self.ledger_value_type(*v)?;
            Ok(with_val(LedgerKind::Map { key: ek, value: ev }, sv, schema_ref))
          },
          ("set", [TypeArg::Type(t)]) => {
            let (_, et) = self.ty_ext(*t)?;
            Ok(bare(LedgerKind::Set(et)))
          },
          ("nullifier", [TypeArg::Type(t)]) => {
            let (_, et) = self.ty_ext(*t)?;
            Ok(bare(LedgerKind::Nullifier(et)))
          },
          ("list", [TypeArg::Type(t)]) => {
            let (st, et, schema_ref) = self.ledger_value_type(*t)?;
            Ok(with_val(LedgerKind::List(et), st, schema_ref))
          },
          ("merkle-tree", [TypeArg::Int(d), TypeArg::Type(t)]) => {
            let depth = parse_depth_u8(*d, span)?;
            let (st, et, schema_ref) = self.ledger_value_type(*t)?;
            Ok(with_val(LedgerKind::MerkleTree { depth, value: et }, st, schema_ref))
          },
          ("historic-merkle-tree", [TypeArg::Int(d), TypeArg::Type(t)]) => {
            let depth = parse_depth_u8(*d, span)?;
            let (st, et, schema_ref) = self.ledger_value_type(*t)?;
            Ok(with_val(
              LedgerKind::HistoricMerkleTree { depth, value: et },
              st,
              schema_ref,
            ))
          },
          ("private-tree", [TypeArg::Int(d), TypeArg::Type(t)]) => {
            let depth = parse_depth_u8(*d, span)?;
            let (st, et, schema_ref) = self.ledger_value_type(*t)?;
            Ok(with_val(LedgerKind::PrivateTree { depth, value: et }, st, schema_ref))
          },
          _ => {
            // Parameterized value type like `(bytes 32)` or `(maybe u64)` is a cell shorthand.
            let (st, et, schema_ref) = self.ledger_value_type(ty)?;
            Ok(with_val(LedgerKind::Cell(et), st, schema_ref))
          },
        }
      },
      _ => {
        // Bare value type (e.g. `phase:vote-phase`, `admin:pubkey`, `cfg:object{config}`) is a cell shorthand.
        let (st, et, schema_ref) = self.ledger_value_type(ty)?;
        Ok(with_val(LedgerKind::Cell(et), st, schema_ref))
      },
    }
  }

  fn ledger_value_type(&self, ty: AstType<'_>) -> Result<(SType, ExtType, Option<PName>)> {
    let schema_ref = match ty {
      AstType::Schema { head, schema } if head.text() == "object" => Some(self.name(schema.parts())),
      _ => None,
    };
    let (st, et) = self.ty_ext(ty)?;
    Ok((st, et, schema_ref))
  }

  pub(super) fn record_fn_ext_types(&self, name: &Text, ext: FnExtTypes) {
    if !self.options.extended_types && !self.options.syntax_sugars {
      return;
    }
    let has_any = ext.ret.is_some() || ext.params.iter().any(|(_, t)| t.is_some());
    if has_any {
      self.ctx.borrow_mut().extended.fn_types.insert(name.clone(), ext);
    }
  }

  pub(super) fn record_schema_field_ext_type(&self, schema: &Text, field: &Text, ext_ty: ExtType) {
    if self.options.extended_types || self.options.syntax_sugars {
      self
        .ctx
        .borrow_mut()
        .extended
        .schema_field_types
        .insert((schema.clone(), field.clone()), ext_ty);
    }
  }

  pub(super) fn defcircuit(&self, c: ast::Defcircuit<'_>) -> Result<SDef> {
    let span = self.span(c.0);
    if !self.options.syntax_sugars {
      return err(K::InvalidSyntax("defcircuit requires syntax_sugars"), span);
    }
    let name = text(c.name());
    let public_params: Vec<Text> = c.public_params().map(|p| text(p.name())).collect();
    let witness_params: Vec<Text> = c.witness_params().map(|p| text(p.name())).collect();
    let all_params: Vec<ast::Param<'_>> = c.params().collect();
    let ext_sig = self.signature_ext(c.name(), c.return_type(), all_params.into_iter())?;
    let param_names: Vec<Text> = ext_sig.sig.args.iter().map(|a| a.name.clone()).collect();
    let returns_unit = matches!(ext_sig.sig.ret, Some(SType::Prim(PrimType::Unit)));
    let mut nodes = self.with_locals(param_names, || {
      c.body().map(|x| self.expr(x)).collect::<Result<Vec<_>>>()
    })?;
    if returns_unit {
      nodes.push(node(Term::Const(Literal::Unit), span.clone()));
    }
    let body = seq(nodes, span.clone());
    let body = if ext_sig.sig.args.is_empty() {
      node(Term::Nullary(Box::new(body)), span.clone())
    } else {
      node(Term::Lam(ext_sig.sig.args.clone(), Box::new(body)), span.clone())
    };
    self.record_fn_ext_types(&name, ext_sig.ext);
    self.ctx.borrow_mut().extended.circuits.insert(
      name.clone(),
      CircuitDecl {
        public_params,
        witness_params,
      },
    );
    Ok(SDef {
      name,
      span,
      kind: SDefKind::Defun(ext_sig.sig, body),
    })
  }

  pub(super) fn definit(&self, d: ast::Definit<'_>) -> Result<SDef> {
    let span = self.span(d.0);
    if !self.options.syntax_sugars {
      return err(K::InvalidSyntax("definit requires syntax_sugars"), span);
    }
    {
      let mut ctx = self.ctx.borrow_mut();
      if ctx.extended.constructor.is_some() {
        return err(K::InvalidSyntax("duplicate definit in module"), span);
      }
      ctx.extended.constructor = Some(Text::from("init"));
    }
    let init_name = Text::from("init");
    let explicit_ret = d.return_type();
    let mut ext_sig = self.signature_ext(None, explicit_ret, d.params())?;
    let returns_unit = match &ext_sig.sig.ret {
      None => {
        ext_sig.sig.ret = Some(SType::Prim(PrimType::Unit));
        true
      },
      Some(SType::Prim(PrimType::Unit)) => true,
      _ => false,
    };
    let param_names: Vec<Text> = ext_sig.sig.args.iter().map(|a| a.name.clone()).collect();
    let mut nodes = self.with_locals(param_names, || {
      d.body().map(|x| self.expr(x)).collect::<Result<Vec<_>>>()
    })?;
    if returns_unit {
      nodes.push(node(Term::Const(Literal::Unit), span.clone()));
    }
    let body = seq(nodes, span.clone());
    let body = if ext_sig.sig.args.is_empty() {
      node(Term::Nullary(Box::new(body)), span.clone())
    } else {
      node(Term::Lam(ext_sig.sig.args.clone(), Box::new(body)), span.clone())
    };
    if ext_sig.ext.ret.is_none() {
      ext_sig.ext.ret = Some(ExtType::Prim(PrimType::Unit));
    }
    self.record_fn_ext_types(&init_name, ext_sig.ext);
    Ok(SDef {
      name: init_name,
      span,
      kind: SDefKind::Defun(ext_sig.sig, body),
    })
  }

  pub(super) fn defledger(&self, l: ast::Defledger<'_>) -> Result<Vec<SDef>> {
    let span = self.span(l.0);
    if !self.options.syntax_sugars {
      return err(K::InvalidSyntax("defledger requires syntax_sugars"), span);
    }
    let name = text(l.name());
    let Some(ty) = l.ty() else {
      return err(K::InvalidSyntax("defledger requires a type specification"), span);
    };
    let spec = self.parse_ledger_spec(ty, span.clone())?;
    let synth_schema_name = Text::from(format!("__ledger_{name}"));
    let mut out = Vec::with_capacity(2);
    let table_schema = match &spec.kind {
      LedgerKind::Counter => {
        let mut fields = BTreeMap::new();
        fields.insert(Field(Text::from("count")), SType::Prim(PrimType::Integer));
        self.record_schema_field_ext_type(&synth_schema_name, &Text::from("count"), ExtType::U64);
        out.push(SDef {
          name: synth_schema_name.clone(),
          span: span.clone(),
          kind: SDefKind::Schema(fields),
        });
        PName::Bare(synth_schema_name)
      },
      LedgerKind::Nullifier(_) => {
        let mut fields = BTreeMap::new();
        fields.insert(Field(Text::from("spent")), SType::Prim(PrimType::Bool));
        out.push(SDef {
          name: synth_schema_name.clone(),
          span: span.clone(),
          kind: SDefKind::Schema(fields),
        });
        PName::Bare(synth_schema_name)
      },
      LedgerKind::Set(_) => {
        let mut fields = BTreeMap::new();
        fields.insert(Field(Text::from("present")), SType::Prim(PrimType::Bool));
        out.push(SDef {
          name: synth_schema_name.clone(),
          span: span.clone(),
          kind: SDefKind::Schema(fields),
        });
        PName::Bare(synth_schema_name)
      },
      LedgerKind::Cell(v)
      | LedgerKind::Map { value: v, .. }
      | LedgerKind::List(v)
      | LedgerKind::MerkleTree { value: v, .. }
      | LedgerKind::HistoricMerkleTree { value: v, .. }
      | LedgerKind::PrivateTree { value: v, .. } => {
        if let Some(schema_ref) = spec.schema_ref {
          schema_ref
        } else {
          let st = spec.value_stype.unwrap_or(SType::Any);
          let mut fields = BTreeMap::new();
          fields.insert(Field(Text::from("value")), st);
          self.record_schema_field_ext_type(&synth_schema_name, &Text::from("value"), v.clone());
          out.push(SDef {
            name: synth_schema_name.clone(),
            span: span.clone(),
            kind: SDefKind::Schema(fields),
          });
          PName::Bare(synth_schema_name)
        }
      },
    };
    out.push(SDef {
      name,
      span,
      kind: SDefKind::Table(table_schema),
    });
    Ok(out)
  }

  pub(super) fn enum_variant_expr(&self, enum_name: &str, variant: &str, span: Span) -> Result<Option<Node>> {
    let ctx = self.ctx.borrow();
    let Some(variants) = ctx.extended.enums.get(enum_name) else {
      return Ok(None);
    };
    if variants.iter().any(|v| &**v == variant) {
      Ok(Some(node(Term::Const(Literal::String(Text::from(variant))), span)))
    } else {
      err(K::InvalidSyntax("unknown enum variant"), span)
    }
  }

  #[expect(
    clippy::too_many_lines,
    reason = "single dispatch table over syntax-sugar special forms"
  )]
  pub(super) fn sugar_special(&self, name: &str, args: Vec<ArgSrc<'_>>, span: Span) -> Result<Option<Node>> {
    if !self.options.syntax_sugars || self.is_local(name) {
      return Ok(None);
    }
    match name {
      "when" => {
        if args.len() < 2 {
          return err(
            K::InvalidSyntax("when requires a condition and at least one body expression"),
            span,
          );
        }
        let mut nodes = self.args(args)?;
        let cond = nodes.remove(0);
        nodes.push(node(Term::Const(Literal::Unit), span.clone()));
        let then_branch = seq(nodes, span.clone());
        let else_branch = node(Term::Const(Literal::Unit), span.clone());
        Ok(Some(node(
          Term::Form(FormKind::If, vec![cond, then_branch, else_branch]),
          span,
        )))
      },
      "unless" => {
        if args.len() < 2 {
          return err(
            K::InvalidSyntax("unless requires a condition and at least one body expression"),
            span,
          );
        }
        let mut nodes = self.args(args)?;
        let cond = nodes.remove(0);
        nodes.push(node(Term::Const(Literal::Unit), span.clone()));
        let then_branch = node(Term::Const(Literal::Unit), span.clone());
        let else_branch = seq(nodes, span.clone());
        Ok(Some(node(
          Term::Form(FormKind::If, vec![cond, then_branch, else_branch]),
          span,
        )))
      },
      "->" => Ok(Some(self.thread_expr(args, true, span)?)),
      "->>" => Ok(Some(self.thread_expr(args, false, span)?)),
      "some" => {
        if args.len() != 1 {
          return err(K::InvalidSyntax("some takes exactly 1 argument"), span);
        }
        let val = self
          .args(args)?
          .pop()
          .unwrap_or_else(|| node(Term::Const(Literal::Unit), span.clone()));
        Ok(Some(node(
          Term::Object(vec![
            (
              Field(Text::from("is-some")),
              node(Term::Const(Literal::Bool(true)), span.clone()),
            ),
            (Field(Text::from("value")), val),
          ]),
          span,
        )))
      },
      "none" => {
        if !args.is_empty() {
          return err(K::InvalidSyntax("none takes 0 arguments"), span);
        }
        Ok(Some(none_expr(span)))
      },
      "left" => {
        if args.len() != 1 {
          return err(K::InvalidSyntax("left takes exactly 1 argument"), span);
        }
        let val = self
          .args(args)?
          .pop()
          .unwrap_or_else(|| node(Term::Const(Literal::Unit), span.clone()));
        Ok(Some(node(
          Term::Object(vec![
            (
              Field(Text::from("is-left")),
              node(Term::Const(Literal::Bool(true)), span.clone()),
            ),
            (Field(Text::from("left")), val),
            (
              Field(Text::from("right")),
              node(Term::Const(Literal::Integer(Integer::ZERO)), span.clone()),
            ),
          ]),
          span,
        )))
      },
      "right" => {
        if args.len() != 1 {
          return err(K::InvalidSyntax("right takes exactly 1 argument"), span);
        }
        let val = self
          .args(args)?
          .pop()
          .unwrap_or_else(|| node(Term::Const(Literal::Unit), span.clone()));
        Ok(Some(node(
          Term::Object(vec![
            (
              Field(Text::from("is-left")),
              node(Term::Const(Literal::Bool(false)), span.clone()),
            ),
            (
              Field(Text::from("left")),
              node(Term::Const(Literal::Integer(Integer::ZERO)), span.clone()),
            ),
            (Field(Text::from("right")), val),
          ]),
          span,
        )))
      },
      _ => Ok(None),
    }
  }

  fn thread_expr(&self, args: Vec<ArgSrc<'_>>, first: bool, span: Span) -> Result<Node> {
    let mut it = args.into_iter();
    let Some(init) = it.next() else {
      return err(K::InvalidSyntax("threading macro requires an initial expression"), span);
    };
    let mut acc = self.arg(init)?;
    for step in it {
      if let ArgSrc::Expr(AstExpr::App(step_app)) = step {
        let step_span = self.span(step_app.0);
        let mut step_args = group(step_app.args(), step_span.clone());
        if first {
          step_args.insert(0, ArgSrc::Lowered(acc));
        } else {
          step_args.push(ArgSrc::Lowered(acc));
        }
        acc = self.app(step_app.head(), step_args, step_span)?;
      } else {
        let step_fn = self.arg(step)?;
        acc = self.apply(step_fn, vec![acc], span.clone());
      }
    }
    Ok(acc)
  }

  pub(super) fn ledger_call(&self, op: &str, args: Vec<ArgSrc<'_>>, span: Span) -> Result<Node> {
    let Some(first) = args.first() else {
      return err(
        K::InvalidSyntax("ledger.* requires a defledger table as first argument"),
        span,
      );
    };
    let (tbl_name, tbl_span) = match first {
      ArgSrc::Expr(AstExpr::Var(v)) => match v.parts() {
        Some(NameParts::Bare(t)) => (Text::from(t.text()), self.span(v.0)),
        _ => {
          return err(
            K::InvalidSyntax("ledger.* first argument must be a defledger table"),
            span,
          );
        },
      },
      _ => {
        return err(
          K::InvalidSyntax("ledger.* first argument must be a defledger table"),
          span,
        );
      },
    };
    let kind = self.ctx.borrow().extended.ledger_decls.get(&tbl_name).cloned();
    let Some(kind) = kind else {
      return err(
        K::InvalidSyntax("ledger.* first argument must be a declared defledger"),
        span,
      );
    };
    let tbl_node = node(Term::Var(PName::Bare(tbl_name)), tbl_span);
    let rest: Vec<Node> = args.into_iter().skip(1).map(|a| self.arg(a)).collect::<Result<_>>()?;
    lower_ledger_op(op, &kind, tbl_node, rest, span)
  }

  pub(super) fn match_expr(&self, m: ast::MatchExpr<'_>, span: Span) -> Result<Node> {
    if !self.options.syntax_sugars {
      return err(K::InvalidSyntax("match requires syntax_sugars"), span);
    }
    let Some(scrut_ast) = m.scrutinee() else {
      return err(K::InvalidSyntax("match requires a scrutinee expression"), span);
    };
    let scrut = self.expr(scrut_ast)?;
    let scrut_var = self.fresh_name("__match_scrut");
    let raw_arms: Vec<ast::MatchArm<'_>> = m.arms().collect();
    if raw_arms.is_empty() {
      return err(K::InvalidSyntax("match requires at least one arm"), span);
    }

    let mut parsed_arms = Vec::with_capacity(raw_arms.len());
    for (idx, arm) in raw_arms.iter().enumerate() {
      let arm_span = self.span(arm.0);
      let Some(pat_expr) = arm.pattern() else {
        return err(K::InvalidSyntax("match arm requires a pattern"), arm_span);
      };
      let pat = parse_match_pattern(pat_expr, &arm_span)?;
      if matches!(pat, MatchPat::Wildcard) && idx + 1 != raw_arms.len() {
        return err(
          K::InvalidSyntax("wildcard arm `_` must be the last arm in match"),
          arm_span,
        );
      }
      parsed_arms.push((pat, *arm, arm_span));
    }

    let family = classify_match_arms(&parsed_arms, &span)?;
    let body = match family {
      MatchFamily::WildcardOnly => {
        let (_, arm, ref arm_span) = parsed_arms[0];
        self.block(arm.body(), arm_span.clone())?
      },
      MatchFamily::Enum(enum_name) => self.lower_enum_match(&enum_name, &scrut_var, &parsed_arms, &span)?,
      MatchFamily::Maybe => self.lower_maybe_match(&scrut_var, &parsed_arms, &span)?,
      MatchFamily::Either => self.lower_either_match(&scrut_var, &parsed_arms, &span)?,
    };

    let arg = SArg {
      name: scrut_var,
      ty: None,
      span: span.clone(),
    };
    Ok(node(Term::Let(arg, Box::new(scrut), Box::new(body)), span))
  }

  fn lower_enum_match(
    &self,
    enum_name: &Text,
    scrut_var: &Text,
    arms: &[(MatchPat, ast::MatchArm<'_>, Span)],
    span: &Span,
  ) -> Result<Node> {
    let variants = self.ctx.borrow().extended.enums.get(enum_name).cloned();
    let Some(variants) = variants else {
      return err(K::InvalidSyntax("unknown enum in match"), span.clone());
    };
    let mut covered = BTreeSet::new();
    let mut has_wildcard = false;
    let mut lowered = Vec::with_capacity(arms.len());
    for (pat, arm, arm_span) in arms {
      match pat {
        MatchPat::EnumVariant { enum_name: en, variant } => {
          if en != enum_name {
            return err(K::InvalidSyntax("mixed enum types in match"), arm_span.clone());
          }
          if !variants.iter().any(|v| v == variant) {
            return err(K::InvalidSyntax("unknown enum variant in match"), arm_span.clone());
          }
          if !covered.insert(variant.clone()) {
            return err(
              K::InvalidSyntax("duplicate enum variant arm in match"),
              arm_span.clone(),
            );
          }
          let body = self.block(arm.body(), arm_span.clone())?;
          lowered.push((Some(variant.clone()), body, arm_span.clone()));
        },
        MatchPat::Wildcard => {
          has_wildcard = true;
          let body = self.block(arm.body(), arm_span.clone())?;
          lowered.push((None, body, arm_span.clone()));
        },
        _ => return err(K::InvalidSyntax("incompatible pattern in enum match"), arm_span.clone()),
      }
    }
    if !has_wildcard && variants.iter().any(|v| !covered.contains(v)) {
      return err(K::InvalidSyntax("non-exhaustive match on enum"), span.clone());
    }
    let Some((_, mut acc, _)) = lowered.pop() else {
      return err(K::InvalidSyntax("empty match"), span.clone());
    };
    while let Some((variant, body, arm_span)) = lowered.pop() {
      let Some(variant) = variant else {
        acc = body;
        continue;
      };
      let cond = apply_builtin(
        Builtin::Eq,
        vec![
          node(Term::Var(PName::Bare(scrut_var.clone())), arm_span.clone()),
          node(Term::Const(Literal::String(variant)), arm_span.clone()),
        ],
        arm_span.clone(),
      );
      acc = node(Term::Form(FormKind::If, vec![cond, body, acc]), arm_span);
    }
    Ok(acc)
  }

  fn lower_maybe_match(
    &self,
    scrut_var: &Text,
    arms: &[(MatchPat, ast::MatchArm<'_>, Span)],
    span: &Span,
  ) -> Result<Node> {
    let mut some_arm: Option<(Text, ast::MatchArm<'_>, Span)> = None;
    let mut none_arm: Option<(ast::MatchArm<'_>, Span)> = None;
    let mut wild_arm: Option<(ast::MatchArm<'_>, Span)> = None;
    for (pat, arm, arm_span) in arms {
      match pat {
        MatchPat::Some(bind) => {
          if some_arm.is_some() {
            return err(K::InvalidSyntax("duplicate (some ...) arm in match"), arm_span.clone());
          }
          some_arm = Some((bind.clone(), *arm, arm_span.clone()));
        },
        MatchPat::None => {
          if none_arm.is_some() {
            return err(K::InvalidSyntax("duplicate none arm in match"), arm_span.clone());
          }
          none_arm = Some((*arm, arm_span.clone()));
        },
        MatchPat::Wildcard => wild_arm = Some((*arm, arm_span.clone())),
        _ => {
          return err(
            K::InvalidSyntax("incompatible pattern in maybe match"),
            arm_span.clone(),
          );
        },
      }
    }
    let then_branch = match (some_arm, wild_arm.as_ref()) {
      (Some((bind, arm, arm_span)), _) => {
        let inner = self.with_locals([bind.clone()], || self.block(arm.body(), arm_span.clone()))?;
        let val = apply_builtin(
          Builtin::At,
          vec![
            node(Term::Const(Literal::String(Text::from("value"))), arm_span.clone()),
            node(Term::Var(PName::Bare(scrut_var.clone())), arm_span.clone()),
          ],
          arm_span.clone(),
        );
        node(
          Term::Let(
            SArg {
              name: bind,
              ty: None,
              span: arm_span.clone(),
            },
            Box::new(val),
            Box::new(inner),
          ),
          arm_span,
        )
      },
      (None, Some((arm, arm_span))) => self.block(arm.body(), arm_span.clone())?,
      (None, None) => {
        return err(
          K::InvalidSyntax("non-exhaustive match on maybe: missing (some ...)"),
          span.clone(),
        );
      },
    };
    let else_branch = match (none_arm, wild_arm) {
      (Some((arm, arm_span)), _) | (None, Some((arm, arm_span))) => self.block(arm.body(), arm_span)?,
      (None, None) => {
        return err(
          K::InvalidSyntax("non-exhaustive match on maybe: missing none"),
          span.clone(),
        );
      },
    };
    let cond = apply_builtin(
      Builtin::At,
      vec![
        node(Term::Const(Literal::String(Text::from("is-some"))), span.clone()),
        node(Term::Var(PName::Bare(scrut_var.clone())), span.clone()),
      ],
      span.clone(),
    );
    Ok(node(
      Term::Form(FormKind::If, vec![cond, then_branch, else_branch]),
      span.clone(),
    ))
  }

  #[expect(
    clippy::too_many_lines,
    reason = "exhaustive Either arm validation and two-branch if lowering"
  )]
  fn lower_either_match(
    &self,
    scrut_var: &Text,
    arms: &[(MatchPat, ast::MatchArm<'_>, Span)],
    span: &Span,
  ) -> Result<Node> {
    let mut left_arm: Option<(Text, ast::MatchArm<'_>, Span)> = None;
    let mut right_arm: Option<(Text, ast::MatchArm<'_>, Span)> = None;
    let mut wild_arm: Option<(ast::MatchArm<'_>, Span)> = None;
    for (pat, arm, arm_span) in arms {
      match pat {
        MatchPat::Left(bind) => {
          if left_arm.is_some() {
            return err(K::InvalidSyntax("duplicate (left ...) arm in match"), arm_span.clone());
          }
          left_arm = Some((bind.clone(), *arm, arm_span.clone()));
        },
        MatchPat::Right(bind) => {
          if right_arm.is_some() {
            return err(K::InvalidSyntax("duplicate (right ...) arm in match"), arm_span.clone());
          }
          right_arm = Some((bind.clone(), *arm, arm_span.clone()));
        },
        MatchPat::Wildcard => wild_arm = Some((*arm, arm_span.clone())),
        _ => {
          return err(
            K::InvalidSyntax("incompatible pattern in either match"),
            arm_span.clone(),
          );
        },
      }
    }
    let then_branch = match (left_arm, wild_arm.as_ref()) {
      (Some((bind, arm, arm_span)), _) => {
        let inner = self.with_locals([bind.clone()], || self.block(arm.body(), arm_span.clone()))?;
        let val = apply_builtin(
          Builtin::At,
          vec![
            node(Term::Const(Literal::String(Text::from("left"))), arm_span.clone()),
            node(Term::Var(PName::Bare(scrut_var.clone())), arm_span.clone()),
          ],
          arm_span.clone(),
        );
        node(
          Term::Let(
            SArg {
              name: bind,
              ty: None,
              span: arm_span.clone(),
            },
            Box::new(val),
            Box::new(inner),
          ),
          arm_span,
        )
      },
      (None, Some((arm, arm_span))) => self.block(arm.body(), arm_span.clone())?,
      (None, None) => {
        return err(
          K::InvalidSyntax("non-exhaustive match on either: missing (left ...)"),
          span.clone(),
        );
      },
    };
    let else_branch = match (right_arm, wild_arm) {
      (Some((bind, arm, arm_span)), _) => {
        let inner = self.with_locals([bind.clone()], || self.block(arm.body(), arm_span.clone()))?;
        let val = apply_builtin(
          Builtin::At,
          vec![
            node(Term::Const(Literal::String(Text::from("right"))), arm_span.clone()),
            node(Term::Var(PName::Bare(scrut_var.clone())), arm_span.clone()),
          ],
          arm_span.clone(),
        );
        node(
          Term::Let(
            SArg {
              name: bind,
              ty: None,
              span: arm_span.clone(),
            },
            Box::new(val),
            Box::new(inner),
          ),
          arm_span,
        )
      },
      (None, Some((arm, arm_span))) => self.block(arm.body(), arm_span)?,
      (None, None) => {
        return err(
          K::InvalidSyntax("non-exhaustive match on either: missing (right ...)"),
          span.clone(),
        );
      },
    };
    let cond = apply_builtin(
      Builtin::At,
      vec![
        node(Term::Const(Literal::String(Text::from("is-left"))), span.clone()),
        node(Term::Var(PName::Bare(scrut_var.clone())), span.clone()),
      ],
      span.clone(),
    );
    Ok(node(
      Term::Form(FormKind::If, vec![cond, then_branch, else_branch]),
      span.clone(),
    ))
  }

  pub(super) fn signature_ext<'s>(
    &self,
    name: Option<SyntaxToken<'s>>,
    ret: Option<AstType<'s>>,
    params: impl Iterator<Item = ast::Param<'s>>,
  ) -> Result<ExtSignature> {
    let (ret_st, ret_ext) = match ret {
      Some(t) => {
        let (st, et) = self.ty_checked(t)?;
        (Some(st), et)
      },
      None => (None, None),
    };
    let mut args = Vec::new();
    let mut ext_params = Vec::new();
    for p in params {
      let pname = text(p.name());
      let (ty_st, ty_ext) = match p.ty() {
        Some(t) => {
          let (st, et) = self.ty_checked(t)?;
          (Some(st), et)
        },
        None => (None, None),
      };
      args.push(SArg {
        name: pname.clone(),
        ty: ty_st,
        span: self.token_span(p.name()),
      });
      ext_params.push((pname, ty_ext));
    }
    Ok(ExtSignature {
      sig: Signature {
        spec_span: self.token_span(name),
        ret: ret_st,
        args,
      },
      ext: FnExtTypes {
        params: ext_params,
        ret: ret_ext,
      },
    })
  }
}

fn ledger_uses_user_schema(kind: &LedgerKind) -> bool {
  matches!(
    kind,
    LedgerKind::Cell(ExtType::Object(_))
      | LedgerKind::Map {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::List(ExtType::Object(_))
      | LedgerKind::MerkleTree {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::HistoricMerkleTree {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::PrivateTree {
        value: ExtType::Object(_),
        ..
      }
  )
}

fn lower_ledger_op(op: &str, kind: &LedgerKind, tbl_node: Node, rest: Vec<Node>, span: Span) -> Result<Node> {
  let user_schema = ledger_uses_user_schema(kind);
  let str_lit = |s: &str| node(Term::Const(Literal::String(Text::from(s))), span.clone());
  let wrap_obj = |field: &str, v: Node| node(Term::Object(vec![(Field(Text::from(field)), v)]), span.clone());
  let at_field = |field: &str, obj: Node| apply_builtin(Builtin::At, vec![str_lit(field), obj], span.clone());
  let mut it = rest.into_iter();
  let next_arg = |it: &mut std::vec::IntoIter<Node>| {
    it.next()
      .unwrap_or_else(|| node(Term::Const(Literal::Unit), span.clone()))
  };
  match (op, it.len()) {
    ("read", 0) => match kind {
      LedgerKind::Counter => Ok(at_field(
        "count",
        apply_builtin(Builtin::Read, vec![tbl_node, str_lit("count")], span.clone()),
      )),
      LedgerKind::Cell(_)
      | LedgerKind::MerkleTree { .. }
      | LedgerKind::HistoricMerkleTree { .. }
      | LedgerKind::PrivateTree { .. }
      | LedgerKind::List(_) => {
        let read = apply_builtin(Builtin::Read, vec![tbl_node, str_lit("value")], span.clone());
        Ok(if user_schema { read } else { at_field("value", read) })
      },
      _ => err(K::InvalidSyntax("ledger.read is not valid for this ledger kind"), span),
    },
    ("set", 1) if matches!(kind, LedgerKind::Cell(_)) => {
      let val = next_arg(&mut it);
      let row = if user_schema { val } else { wrap_obj("value", val) };
      Ok(apply_builtin(
        Builtin::Write,
        vec![tbl_node, str_lit("value"), row],
        span,
      ))
    },
    ("inc", 1) if matches!(kind, LedgerKind::Counter) => {
      let delta = next_arg(&mut it);
      Ok(apply_builtin(
        Builtin::Write,
        vec![tbl_node, str_lit("count"), wrap_obj("count", delta)],
        span,
      ))
    },
    ("dec", 1) if matches!(kind, LedgerKind::Counter) => {
      let delta = next_arg(&mut it);
      Ok(apply_builtin(
        Builtin::Update,
        vec![tbl_node, str_lit("dec"), wrap_obj("count", delta)],
        span,
      ))
    },
    ("spend!", 1) if matches!(kind, LedgerKind::Nullifier(_)) => {
      let nul = next_arg(&mut it);
      let row = wrap_obj("spent", node(Term::Const(Literal::Bool(true)), span.clone()));
      Ok(apply_builtin(Builtin::Insert, vec![tbl_node, nul, row], span))
    },
    ("commit!", 1) => lower_ledger_commit(kind, tbl_node, next_arg(&mut it), user_schema, span),
    ("get", 1) if matches!(kind, LedgerKind::Map { .. }) => {
      let key = next_arg(&mut it);
      let read = apply_builtin(Builtin::Read, vec![tbl_node, key], span.clone());
      Ok(if user_schema { read } else { at_field("value", read) })
    },
    ("lookup", 1) if matches!(kind, LedgerKind::Map { .. }) => {
      let key = next_arg(&mut it);
      Ok(with_default_maybe_read(tbl_node, key, user_schema, span))
    },
    ("put", 2) if matches!(kind, LedgerKind::Map { .. }) => {
      let key = next_arg(&mut it);
      let val = next_arg(&mut it);
      let row = if user_schema { val } else { wrap_obj("value", val) };
      Ok(apply_builtin(Builtin::Write, vec![tbl_node, key, row], span))
    },
    ("remove!", 1) => {
      let key = next_arg(&mut it);
      match kind {
        LedgerKind::Map { .. } | LedgerKind::Set(_) => {
          let empty_obj = node(Term::Object(Vec::new()), span.clone());
          Ok(apply_builtin(Builtin::Update, vec![tbl_node, key, empty_obj], span))
        },
        _ => err(K::InvalidSyntax("ledger.remove! requires a map or set ledger"), span),
      }
    },
    ("has?", 1) => lower_ledger_has(kind, tbl_node, next_arg(&mut it), span),
    _ => err(K::InvalidSyntax("invalid ledger.* operation or arity"), span),
  }
}

fn lower_ledger_commit(kind: &LedgerKind, tbl_node: Node, val: Node, user_schema: bool, span: Span) -> Result<Node> {
  let str_lit = |s: &str| node(Term::Const(Literal::String(Text::from(s))), span.clone());
  let wrap_obj = |field: &str, v: Node| node(Term::Object(vec![(Field(Text::from(field)), v)]), span.clone());
  match kind {
    LedgerKind::MerkleTree { .. }
    | LedgerKind::HistoricMerkleTree { .. }
    | LedgerKind::PrivateTree { .. }
    | LedgerKind::List(_) => {
      let row = if user_schema { val } else { wrap_obj("value", val) };
      Ok(apply_builtin(
        Builtin::Insert,
        vec![tbl_node, str_lit("commit"), row],
        span,
      ))
    },
    LedgerKind::Set(_) => {
      let row = wrap_obj("present", node(Term::Const(Literal::Bool(true)), span.clone()));
      Ok(apply_builtin(Builtin::Insert, vec![tbl_node, val, row], span))
    },
    _ => err(
      K::InvalidSyntax("ledger.commit! requires a tree, list, or set ledger"),
      span,
    ),
  }
}

fn lower_ledger_has(kind: &LedgerKind, tbl_node: Node, key: Node, span: Span) -> Result<Node> {
  match kind {
    LedgerKind::Nullifier(_) => Ok(with_default_bool_read(tbl_node, key, "spent", span)),
    LedgerKind::Set(_) => Ok(with_default_bool_read(tbl_node, key, "present", span)),
    LedgerKind::Map { .. } => {
      let read = apply_builtin(Builtin::Read, vec![tbl_node, key], span.clone());
      let body = seq(
        vec![read, node(Term::Const(Literal::Bool(true)), span.clone())],
        span.clone(),
      );
      Ok(node(
        Term::Form(
          FormKind::Try,
          vec![node(Term::Const(Literal::Bool(false)), span.clone()), body],
        ),
        span,
      ))
    },
    _ => err(
      K::InvalidSyntax("ledger.has? requires a nullifier, set, or map ledger"),
      span,
    ),
  }
}

enum MatchPat {
  Wildcard,
  None,
  Some(Text),
  Left(Text),
  Right(Text),
  EnumVariant { enum_name: Text, variant: Text },
}

enum MatchFamily {
  WildcardOnly,
  Enum(Text),
  Maybe,
  Either,
}

fn parse_match_pattern(expr: AstExpr<'_>, span: &Span) -> Result<MatchPat> {
  match expr {
    AstExpr::Var(v) => match v.parts() {
      Some(NameParts::Bare(t)) if t.text() == "_" => Ok(MatchPat::Wildcard),
      Some(NameParts::Bare(t)) if t.text() == "none" => Ok(MatchPat::None),
      Some(NameParts::Qualified {
        namespace: None,
        module,
        name,
      }) => Ok(MatchPat::EnumVariant {
        enum_name: Text::from(module.text()),
        variant: Text::from(name.text()),
      }),
      _ => err(K::InvalidSyntax("invalid match pattern"), span.clone()),
    },
    AstExpr::App(a) => {
      let Some(AstExpr::Var(head)) = a.head() else {
        return err(K::InvalidSyntax("invalid constructor pattern in match"), span.clone());
      };
      let Some(NameParts::Bare(ctor)) = head.parts() else {
        return err(K::InvalidSyntax("invalid constructor pattern in match"), span.clone());
      };
      let args: Vec<_> = a.args().collect();
      let [AstExpr::Var(arg)] = args.as_slice() else {
        return err(
          K::InvalidSyntax("constructor pattern must bind a single variable"),
          span.clone(),
        );
      };
      let Some(NameParts::Bare(bind)) = arg.parts() else {
        return err(
          K::InvalidSyntax("constructor pattern must bind a bare variable"),
          span.clone(),
        );
      };
      match ctor.text() {
        "some" => Ok(MatchPat::Some(Text::from(bind.text()))),
        "left" => Ok(MatchPat::Left(Text::from(bind.text()))),
        "right" => Ok(MatchPat::Right(Text::from(bind.text()))),
        _ => err(K::InvalidSyntax("unknown constructor pattern in match"), span.clone()),
      }
    },
    _ => err(K::InvalidSyntax("invalid match pattern"), span.clone()),
  }
}

fn classify_match_arms(arms: &[(MatchPat, ast::MatchArm<'_>, Span)], span: &Span) -> Result<MatchFamily> {
  for (pat, _, _) in arms {
    match pat {
      MatchPat::Wildcard => {},
      MatchPat::EnumVariant { enum_name, .. } => return Ok(MatchFamily::Enum(enum_name.clone())),
      MatchPat::Some(_) | MatchPat::None => return Ok(MatchFamily::Maybe),
      MatchPat::Left(_) | MatchPat::Right(_) => return Ok(MatchFamily::Either),
    }
  }
  if arms.is_empty() {
    return err(K::InvalidSyntax("empty match"), span.clone());
  }
  Ok(MatchFamily::WildcardOnly)
}

fn with_default_bool_read(tbl_node: Node, key: Node, field: &str, span: Span) -> Node {
  let default_row = node(
    Term::Object(vec![(
      Field(Text::from(field)),
      node(Term::Const(Literal::Bool(false)), span.clone()),
    )]),
    span.clone(),
  );
  let bind_obj = node(Term::Var(PName::Bare(Text::from(BIND_OBJECT))), span.clone());
  let body = apply_builtin(
    Builtin::At,
    vec![
      node(Term::Const(Literal::String(Text::from(field))), span.clone()),
      bind_obj,
    ],
    span.clone(),
  );
  let handler = node(
    Term::Lam(
      vec![SArg {
        name: Text::from(BIND_OBJECT),
        ty: None,
        span: span.clone(),
      }],
      Box::new(body),
    ),
    span.clone(),
  );
  apply_builtin(
    Builtin::WithDefaultRead,
    vec![tbl_node, key, default_row, handler],
    span,
  )
}

fn with_default_maybe_read(tbl_node: Node, key: Node, user_schema: bool, span: Span) -> Node {
  const SENTINEL: &str = "__ledger_lookup_none";
  let default_row = node(
    Term::Object(vec![(
      Field(Text::from(SENTINEL)),
      node(Term::Const(Literal::Bool(true)), span.clone()),
    )]),
    span.clone(),
  );
  let bind_obj_var = || node(Term::Var(PName::Bare(Text::from(BIND_OBJECT))), span.clone());
  let is_missing = apply_builtin(
    Builtin::Contains,
    vec![
      node(Term::Const(Literal::String(Text::from(SENTINEL))), span.clone()),
      bind_obj_var(),
    ],
    span.clone(),
  );
  let val_expr = if user_schema {
    bind_obj_var()
  } else {
    apply_builtin(
      Builtin::At,
      vec![
        node(Term::Const(Literal::String(Text::from("value"))), span.clone()),
        bind_obj_var(),
      ],
      span.clone(),
    )
  };
  let some_val = node(
    Term::Object(vec![
      (
        Field(Text::from("is-some")),
        node(Term::Const(Literal::Bool(true)), span.clone()),
      ),
      (Field(Text::from("value")), val_expr),
    ]),
    span.clone(),
  );
  let body = node(
    Term::Form(FormKind::If, vec![is_missing, none_expr(span.clone()), some_val]),
    span.clone(),
  );
  let handler = node(
    Term::Lam(
      vec![SArg {
        name: Text::from(BIND_OBJECT),
        ty: None,
        span: span.clone(),
      }],
      Box::new(body),
    ),
    span.clone(),
  );
  apply_builtin(
    Builtin::WithDefaultRead,
    vec![tbl_node, key, default_row, handler],
    span,
  )
}

fn parse_positive_u32(int: ast::Integer<'_>, span: Span) -> Result<u32> {
  let raw = int.token().map_or("", SyntaxToken::text);
  let Ok(n) = raw.parse::<u32>() else {
    return err(K::InvalidSyntax("expected positive integer type parameter"), span);
  };
  if n == 0 {
    return err(K::InvalidSyntax("type length parameter must be positive"), span);
  }
  Ok(n)
}

fn parse_depth_u8(int: ast::Integer<'_>, span: Span) -> Result<u8> {
  let raw = int.token().map_or("", SyntaxToken::text);
  let Ok(d) = raw.parse::<u8>() else {
    return err(K::InvalidSyntax("merkle tree depth must be between 1 and 64"), span);
  };
  if !(1..=64).contains(&d) {
    return err(K::InvalidSyntax("merkle tree depth must be between 1 and 64"), span);
  }
  Ok(d)
}
