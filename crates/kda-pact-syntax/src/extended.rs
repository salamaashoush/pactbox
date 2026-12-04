//! Whether a parse uses the opt-in extended language.

use std::collections::BTreeSet;

use crate::ast::{self, Expr, NameParts, SyntaxNode};
use crate::parser::{EXT_PRIM_TYPES, Parse};
use crate::{SyntaxKind as K, Tokens};

impl Parse {
  /// The first extended construct in this parse of `source`, by the name a
  /// message can show: a declaration (`defcircuit`), a form (`match`), a
  /// type (`u64`), or a sugar call (`when`) its own definitions do not
  /// shadow. `None` for Pact 5 source.
  #[must_use]
  pub fn extended_form(&self, source: &str) -> Option<&'static str> {
    let root = SyntaxNode::root(source, self);
    let mut declared = BTreeSet::new();
    collect_declared(root, &mut declared);
    first_extended(root, &declared)
  }
}

fn collect_declared<'a>(node: SyntaxNode<'a>, out: &mut BTreeSet<&'a str>) {
  if matches!(node.kind(), K::Defun | K::Defcap | K::Defconst | K::Defpact | K::Param)
    && let Some(tok) = node.token(K::Ident)
  {
    out.insert(tok.text());
  }
  for child in node.child_nodes() {
    collect_declared(child, out);
  }
}

const SUGAR_CALLS: &[&str] = &["when", "unless", "->", "->>", "some", "left", "right"];

fn first_extended(node: SyntaxNode<'_>, declared: &BTreeSet<&str>) -> Option<&'static str> {
  let found = match node.kind() {
    K::TypeApp => Some("parameterized type"),
    K::WitnessParamGroup => Some("witness"),
    K::Defcircuit => Some("defcircuit"),
    K::Defledger => Some("defledger"),
    K::Definit => Some("definit"),
    K::Defenum => Some("defenum"),
    K::MatchExpr | K::MatchArm => Some("match"),
    K::PunnedField => Some("punned object field"),
    K::TypeName => node
      .token(K::Ident)
      .and_then(|tok| EXT_PRIM_TYPES.iter().copied().find(|t| *t == tok.text())),
    K::App => ast::App::cast(node)
      .and_then(|app| match app.head() {
        Some(Expr::Var(head)) => head.parts(),
        _ => None,
      })
      .and_then(|parts| match parts {
        NameParts::Qualified {
          namespace: None,
          module,
          ..
        } if module.text() == "ledger" => Some("ledger"),
        NameParts::Bare(tok) if !declared.contains(tok.text()) => {
          SUGAR_CALLS.iter().copied().find(|s| *s == tok.text())
        },
        _ => None,
      }),
    K::Var => ast::Var::cast(node)
      .and_then(ast::Var::parts)
      .and_then(|parts| match parts {
        NameParts::Bare(tok) if tok.text() == "none" && !declared.contains("none") => Some("none"),
        _ => None,
      }),
    _ => None,
  };
  found.or_else(|| node.child_nodes().find_map(|child| first_extended(child, declared)))
}

impl Tokens {
  /// Whether `source`, which these tokens lex, names the root-namespace
  /// module `module`: a member `module.name`, or `(use module ...)`.
  /// Comments and strings are tokens of their own, so text inside them
  /// never counts.
  #[must_use]
  pub fn references_module(&self, source: &str, module: &str) -> bool {
    let significant: Vec<usize> = (0..self.len()).filter(|&i| !self.kinds[i].is_trivia()).collect();
    let text = |i: usize| &source[self.range(i)];
    significant.iter().enumerate().any(|(at, &i)| {
      if self.kinds[i] != K::Ident || text(i) != module {
        return false;
      }
      let before = at.checked_sub(1).map(|p| self.kinds[significant[p]]);
      let after = significant.get(at + 1).map(|&n| self.kinds[n]);
      let member = before != Some(K::Dot)
        && after == Some(K::Dot)
        && significant.get(at + 2).is_some_and(|&n| self.kinds[n] == K::Ident);
      let used = before == Some(K::UseKw) && at >= 2 && self.kinds[significant[at - 2]] == K::LParen;
      member || used
    })
  }
}
