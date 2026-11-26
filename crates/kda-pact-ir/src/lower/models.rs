//! Collecting `@model` annotations into [`Models`]. Nothing here can fail:
//! lowering ignores models, so a malformed one is verification's to report.

use kda_pact_num::{NumLiteral, parse_num_literal};
use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::{self, ModuleItem, PactStep, SyntaxNode};
use kda_pact_value::Text;

use super::desugar::Desugarer;
use crate::model::{Model, Models, Prop, PropAtom, PropKind, Punct};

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
