//! Collecting `@model` annotations into [`Models`]. Nothing here can fail:
//! lowering ignores models, so a malformed one is verification's to report.

use std::cell::RefCell;

use kda_pact_num::{NumLiteral, parse_num_literal};
use kda_pact_syntax::ast::{self, Item, ModuleItem, PactStep, SourceFile, SyntaxNode};
use kda_pact_syntax::{Entry, LineCol, LineIndex, ParseOptions, SyntaxKind as K, parse, parse_with};
use kda_pact_value::Text;

use super::SourceText;
use super::desugar::Desugarer;
use crate::env::Flags;
use crate::model::{Model, Models, Prop, PropAtom, PropKind, Punct};
use crate::term::{SourceName, Span};

/// The models of the module or interface named `name` (unqualified) in
/// `text`, a stored module's source, with spans placed as if the text
/// started at `origin` of `source`. Storage keeps a module's source but not
/// its models; `None` when the text does not parse or defines no such
/// module.
#[must_use]
pub fn source_models(text: &str, name: &str, source: &SourceName, origin: LineCol) -> Option<Models> {
  let parsed = parse(text, Entry::Program);
  if parsed.consensus_error().is_some() {
    return None;
  }
  let lines = LineIndex::new(text);
  let mut models = with_reader(text, source, &lines, |d| {
    SourceFile::new(text, &parsed).items().find_map(|item| match item {
      Item::Module(m) if m.name().is_some_and(|t| t.text() == name) => Some(d.module_models(m)),
      Item::Interface(i) if i.name().is_some_and(|t| t.text() == name) => Some(d.interface_models(i)),
      _ => None,
    })
  })?;
  let shift = |s: &mut Span| {
    for at in [&mut s.start, &mut s.end] {
      if at.line == 0 {
        at.col += origin.col;
      }
      at.line += origin.line;
    }
  };
  let all = models
    .module
    .iter_mut()
    .chain(models.defs.values_mut())
    .chain(models.steps.values_mut());
  for model in all {
    shift(&mut model.span);
    for p in &mut model.props {
      shift_prop(p, &shift);
    }
  }
  Some(models)
}

/// The models of every module and interface in the program `text` parsed
/// under `options`, in source order, read from the syntax as lowering reads
/// them. For callers that judge a file's `@model` directives before it can
/// lower, such as a deploy refusing ZK sources; a form that does not parse
/// contributes what parsed of it.
#[must_use]
pub fn program_models(text: &str, options: ParseOptions) -> Vec<Models> {
  let parsed = parse_with(text, Entry::Program, options);
  let lines = LineIndex::new(text);
  let source = SourceName::new("");
  with_reader(text, &source, &lines, |d| {
    SourceFile::new(text, &parsed)
      .items()
      .filter_map(|item| match item {
        Item::Module(m) => Some(d.module_models(m)),
        Item::Interface(i) => Some(d.interface_models(i)),
        _ => None,
      })
      .collect()
  })
}

fn with_reader<T>(text: &str, source: &SourceName, lines: &LineIndex, read: impl FnOnce(&Desugarer<'_>) -> T) -> T {
  let host = |_: &str| None;
  let host_apply = |_, _| None;
  let d = Desugarer {
    source: SourceText {
      name: source,
      text,
      lines,
    },
    flags: Flags::default(),
    options: super::LowerOptions::default(),
    host: &host,
    host_apply: &host_apply,
    binding: None,
    rebound: RefCell::default(),
    ctx: RefCell::default(),
  };
  read(&d)
}

fn shift_prop(p: &mut Prop, shift: &dyn Fn(&mut Span)) {
  shift(&mut p.span);
  if let PropKind::Seq(items) | PropKind::List(items) = &mut p.kind {
    for i in items {
      shift_prop(i, shift);
    }
  }
}

impl Desugarer<'_> {
  pub(super) fn module_models(&self, m: ast::Module<'_>) -> Models {
    let mut models = Models {
      module: m.model().map(|a| self.model(a.0)),
      ..Models::default()
    };
    self.item_models(m.items(), &mut models);
    models
  }

  pub(super) fn interface_models(&self, i: ast::Interface<'_>) -> Models {
    let mut models = Models {
      module: i.0.child(K::ModelAnnotation).map(|a| self.model(a)),
      ..Models::default()
    };
    self.item_models(i.items(), &mut models);
    models
  }

  fn item_models<'a>(&self, items: impl Iterator<Item = ModuleItem<'a>>, models: &mut Models) {
    for item in items {
      let (name, node) = match item {
        ModuleItem::Defun(d) => (d.name(), d.0),
        ModuleItem::Defcap(d) => (d.name(), d.0),
        ModuleItem::Defschema(d) => (d.name(), d.0),
        ModuleItem::Defcircuit(d) => (d.name(), d.0),
        ModuleItem::Defledger(d) => (d.name(), d.0),
        ModuleItem::Definit(d) => {
          if let Some(a) = d.0.child(K::ModelAnnotation) {
            models.defs.entry(Text::from("init")).or_insert_with(|| self.model(a));
          }
          continue;
        },
        ModuleItem::Defpact(d) => {
          let name = Text::from(d.name().map_or("", |t| t.text()));
          for (i, step) in d.steps().enumerate() {
            let node = match step {
              PactStep::Step(s) => s.0,
              PactStep::WithRollback(s) => s.0,
            };
            if let Some(a) = node.child(K::ModelAnnotation) {
              let index = u32::try_from(i).unwrap_or(u32::MAX);
              models.steps.insert((name.clone(), index), self.model(a));
            }
          }
          (d.name(), d.0)
        },
        ModuleItem::Defconst(_)
        | ModuleItem::Deftable(_)
        | ModuleItem::Defenum(_)
        | ModuleItem::Use(_)
        | ModuleItem::Implements(_)
        | ModuleItem::Bless(_) => continue,
      };
      if let Some(a) = node.child(K::ModelAnnotation) {
        let name = Text::from(name.map_or("", |t| t.text()));
        models.defs.entry(name).or_insert_with(|| self.model(a));
      }
    }
  }

  fn model(&self, annotation: SyntaxNode<'_>) -> Model {
    Model {
      props: annotation.child_nodes().filter_map(|n| self.prop(n)).collect(),
      span: self.span(annotation),
    }
  }

  fn prop(&self, n: SyntaxNode<'_>) -> Option<Prop> {
    let kind = match n.kind() {
      K::PropSeq => PropKind::Seq(n.child_nodes().filter_map(|c| self.prop(c)).collect()),
      K::PropList => PropKind::List(n.child_nodes().filter_map(|c| self.prop(c)).collect()),
      K::PropAtom => PropKind::Atom(atom(n)?),
      _ => return None,
    };
    Some(Prop {
      kind,
      span: self.span(n),
    })
  }
}

fn atom(n: SyntaxNode<'_>) -> Option<PropAtom> {
  let mut tokens = n.tokens();
  let first = tokens.next()?;
  Some(match first.kind() {
    K::Ident => {
      let text: String = std::iter::once(first)
        .chain(tokens)
        .map(ast::SyntaxToken::text)
        .collect();
      PropAtom::Name(Text::from(text))
    },
    K::Number => {
      let text: String = std::iter::once(first)
        .chain(tokens)
        .map(ast::SyntaxToken::text)
        .collect();
      match parse_num_literal(&text) {
        Some(NumLiteral::Integer(i)) => PropAtom::Integer(i),
        Some(NumLiteral::Decimal(d)) => PropAtom::Decimal(d),
        None => PropAtom::InvalidNumber(Text::from(text)),
      }
    },
    K::String => PropAtom::String(Text::from(first.string_value().unwrap_or_default())),
    K::Tick => PropAtom::Symbol(Text::from(first.string_value().unwrap_or_default())),
    K::True => PropAtom::Bool(true),
    K::False => PropAtom::Bool(false),
    K::LBrace => PropAtom::Punct(Punct::LBrace),
    K::RBrace => PropAtom::Punct(Punct::RBrace),
    K::Comma => PropAtom::Punct(Punct::Comma),
    K::Colon => PropAtom::Punct(Punct::Colon),
    _ => PropAtom::Keyword(Text::from(first.text())),
  })
}
