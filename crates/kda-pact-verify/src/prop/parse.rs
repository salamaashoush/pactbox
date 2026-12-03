//! Reading the IR's model trees: module declarations, function checks,
//! schema invariants, and property expressions in their surface form.

use std::fmt;

use kda_pact_ir::{Model, Prop as Tree, PropAtom, PropKind, Punct, Span};
use kda_pact_value::Text;

use super::{Binder, CheckKind, DefProperty, ModuleCheck, Pre, PreKind, QTy, Scope, Ty};

/// A model element that could not be read, rendered by the caller as
/// `<loc>: could not parse <expr>: <message>`.
#[derive(Clone, Debug)]
pub(crate) struct ParseError {
  pub(crate) span: Span,
  pub(crate) expr: String,
  pub(crate) message: String,
}

impl ParseError {
  fn at(tree: &Tree, message: impl Into<String>) -> Self {
    Self {
      span: tree.span.clone(),
      expr: render(tree),
      message: message.into(),
    }
  }

  fn at_item(item: &Item<'_>, message: impl Into<String>) -> Self {
    Self {
      span: item.span().clone(),
      expr: item.to_string(),
      message: message.into(),
    }
  }
}

/// A model tree element with brace-delimited runs grouped: the annotation
/// grammar keeps `{` and `}` as atoms among their siblings.
#[derive(Clone, Debug)]
enum Item<'a> {
  Tree(&'a Tree),
  Brace(Vec<Item<'a>>, Span),
}

impl Item<'_> {
  fn span(&self) -> &Span {
    match self {
      Self::Tree(t) => &t.span,
      Self::Brace(_, s) => s,
    }
  }

  fn punct(&self) -> Option<&Punct> {
    match self {
      Self::Tree(Tree {
        kind: PropKind::Atom(PropAtom::Punct(p)),
        ..
      }) => Some(p),
      _ => None,
    }
  }

  fn name(&self) -> Option<&Text> {
    match self {
      Self::Tree(Tree {
        kind: PropKind::Atom(PropAtom::Name(n)),
        ..
      }) => Some(n),
      _ => None,
    }
  }

  fn string(&self) -> Option<&Text> {
    match self {
      Self::Tree(Tree {
        kind: PropKind::Atom(PropAtom::String(s) | PropAtom::Symbol(s)),
        ..
      }) => Some(s),
      _ => None,
    }
  }
}

impl fmt::Display for Item<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Tree(t) => f.write_str(&render(t)),
      Self::Brace(items, _) => {
        f.write_str("{")?;
        for (i, x) in items.iter().enumerate() {
          if i > 0 && x.punct() != Some(&Punct::Colon) && x.punct() != Some(&Punct::Comma) {
            f.write_str(" ")?;
          }
          write!(f, "{x}")?;
        }
        f.write_str("}")
      },
    }
  }
}

/// A model tree as Pact source writes it.
pub(crate) fn render(t: &Tree) -> String {
  let join = |items: &[Tree]| {
    let mut out = String::new();
    for (i, x) in items.iter().enumerate() {
      let tight = matches!(
        &x.kind,
        PropKind::Atom(PropAtom::Punct(Punct::Colon | Punct::Comma | Punct::RBrace))
      ) || (i > 0
        && matches!(
          &items[i - 1].kind,
          PropKind::Atom(PropAtom::Punct(Punct::LBrace | Punct::Colon))
        ));
      if i > 0 && !tight {
        out.push(' ');
      }
      out.push_str(&render(x));
    }
    out
  };
  match &t.kind {
    PropKind::Seq(items) => format!("({})", join(items)),
    PropKind::List(items) => format!("[{}]", join(items)),
    PropKind::Atom(a) => match a {
      PropAtom::Name(n) | PropAtom::InvalidNumber(n) | PropAtom::Keyword(n) => n.to_string(),
      PropAtom::Integer(i) => i.to_string(),
      PropAtom::Decimal(d) => d.to_pact_string(),
      PropAtom::String(s) => format!("{s:?}"),
      PropAtom::Symbol(s) => format!("'{s}"),
      PropAtom::Bool(b) => b.to_string(),
      PropAtom::Punct(Punct::LBrace) => "{".to_owned(),
      PropAtom::Punct(Punct::RBrace) => "}".to_owned(),
      PropAtom::Punct(Punct::Comma) => ",".to_owned(),
      PropAtom::Punct(Punct::Colon) => ":".to_owned(),
    },
  }
}

fn group(items: &[Tree]) -> Vec<Item<'_>> {
  let mut stack: Vec<(Vec<Item<'_>>, Option<&Tree>)> = vec![(Vec::new(), None)];
  for t in items {
    match &t.kind {
      PropKind::Atom(PropAtom::Punct(Punct::LBrace)) => stack.push((Vec::new(), Some(t))),
      PropKind::Atom(PropAtom::Punct(Punct::RBrace)) if stack.len() > 1 => {
        let (inner, open) = stack.pop().unwrap_or_default();
        let start = open.map_or_else(|| t.span.clone(), |o| o.span.clone());
        let span = Span {
          source: start.source.clone(),
          start: start.start,
          end: t.span.end,
        };
        if let Some(top) = stack.last_mut() {
          top.0.push(Item::Brace(inner, span));
        }
      },
      _ => {
        if let Some(top) = stack.last_mut() {
          top.0.push(Item::Tree(t));
        }
      },
    }
  }
  // An unclosed brace leaves its contents as they were.
  while stack.len() > 1 {
    let (inner, open) = stack.pop().unwrap_or_default();
    if let Some(top) = stack.last_mut() {
      if let Some(o) = open {
        top.0.push(Item::Tree(o));
      }
      top.0.extend(inner);
    }
  }
  stack.pop().map(|(items, _)| items).unwrap_or_default()
}

/// Either no commas or one between every pair; the commas removed.
fn normalize(items: Vec<Item<'_>>) -> Option<Vec<Item<'_>>> {
  let is_comma = |i: &Item<'_>| i.punct() == Some(&Punct::Comma);
  if items.len() >= 2 && is_comma(&items[1]) {
    let mut out = Vec::new();
    let mut it = items.into_iter();
    loop {
      let x = it.next()?;
      if is_comma(&x) {
        return None;
      }
      out.push(x);
      match it.next() {
        None => return Some(out),
        Some(c) if is_comma(&c) => {},
        Some(_) => return None,
      }
    }
  }
  if items.iter().any(is_comma) {
    return None;
  }
  Some(items)
}

const MALFORMED_LIST: &str = "malformed list (inconsistent use of comma separators?)";

fn model_items(model: &Model) -> Result<Vec<Item<'_>>, ParseError> {
  normalize(group(&model.props)).ok_or_else(|| ParseError {
    span: model.span.clone(),
    expr: format!("[{}]", model.props.iter().map(render).collect::<Vec<_>>().join(" ")),
    message: MALFORMED_LIST.to_owned(),
  })
}

fn seq_items(t: &Tree) -> Option<Vec<Item<'_>>> {
  match &t.kind {
    PropKind::Seq(items) => Some(group(items)),
    _ => None,
  }
}

/// Whether `head` is a recognized target-compilation directive allowed inside
/// `@model [...]` blocks and skipped by SMT verification.
#[must_use]
pub fn is_target_directive(head: &str) -> bool {
  matches!(
    head,
    "target"
      | "targets"
      | "zk-system"
      | "ledger-table"
      | "private-table"
      | "nullifier-table"
      | "private"
      | "public"
      | "field-bits"
      | "zk"
      | "witness"
      | "circuit-bound"
      | "constructor"
  )
}

/// Whether a raw `@model` tree is a recognized target directive form `(directive ...)`.
pub(crate) fn is_target_directive_tree(t: &Tree) -> bool {
  matches!(
    &t.kind,
    PropKind::Seq(items)
      if matches!(
        items.first(),
        Some(Tree {
          kind: PropKind::Atom(PropAtom::Name(head)),
          ..
        }) if is_target_directive(head)
      )
  )
}

fn is_target_directive_item(item: &Item<'_>) -> bool {
  matches!(item, Item::Tree(t) if is_target_directive_tree(t))
}

/// Whether a `@model` block contains any non-target-directive items (including
/// malformed entries so verification still reports parse errors).
pub(crate) fn has_verification_items(model: &Model) -> bool {
  match model_items(model) {
    Ok(items) => items.iter().any(|item| !is_target_directive_item(item)),
    Err(_) => true,
  }
}

/// A module-level declaration.
pub(crate) enum Decl {
  DefProperty(Text, DefProperty),
  Check(ModuleCheck),
}

/// The declarations of a module's (or interface's) own model.
pub(crate) fn module_decls(model: &Model) -> Result<Vec<Decl>, ParseError> {
  let mut out = Vec::new();
  for item in model_items(model)? {
    let Item::Tree(t) = &item else {
      return Err(ParseError::at_item(&item, "expected a set of property / defproperty"));
    };
    let Some(parts) = seq_items(t) else {
      return Err(ParseError::at(t, "expected a set of property / defproperty"));
    };
    let head = parts.first().and_then(Item::name).map(|n| &**n);
    match head {
      Some(h) if is_target_directive(h) => {},
      Some("defproperty") => {
        let decl = match &parts[1..] {
          [name, Item::Tree(args), body] if name.name().is_some() && seq_items(args).is_some() => {
            let params = binders(&seq_items(args).unwrap_or_default()).map_err(|m| ParseError::at(t, m))?;
            DefProperty {
              params,
              body: pre_item(body)?,
            }
          },
          [name, body] if name.name().is_some() => DefProperty {
            params: Vec::new(),
            body: pre_item(body)?,
          },
          _ => return Err(ParseError::at(t, "Invalid property definition")),
        };
        let name = parts[1].name().cloned().unwrap_or_default();
        out.push(Decl::DefProperty(name, decl));
      },
      Some(h) if CheckKind::from_name(h).is_some() => {
        let kind = CheckKind::from_name(h).unwrap_or(CheckKind::Property);
        let (body, scope) = match &parts[1..] {
          [body] => (body, Scope::Everywhere),
          [body, Item::Brace(fields, _)] => (
            body,
            scope(fields).ok_or_else(|| ParseError::at(t, "malformed property definition"))??,
          ),
          _ => return Err(ParseError::at(t, "malformed property definition")),
        };
        out.push(Decl::Check(ModuleCheck {
          kind,
          body: pre_item(body)?,
          scope,
        }));
      },
      _ => return Err(ParseError::at(t, "expected a set of property / defproperty")),
    }
  }
  Ok(out)
}

/// `{'except: [names]}` or `{'only: [names]}`; `None` when the braces hold
/// anything else.
fn scope(fields: &[Item<'_>]) -> Option<Result<Scope, ParseError>> {
  let [key, colon, names] = fields else {
    return None;
  };
  if colon.punct() != Some(&Punct::Colon) {
    return None;
  }
  let make: fn(Vec<Text>) -> Scope = match key.string().map(|s| &**s) {
    Some("except") => Scope::Except,
    Some("only") => Scope::Only,
    _ => return None,
  };
  let list = match names {
    Item::Tree(
      t @ Tree {
        kind: PropKind::List(items),
        ..
      },
    ) => normalize(group(items)).ok_or_else(|| ParseError::at(t, "expected a list of names")),
    other => Err(ParseError::at_item(other, "expected a list of names")),
  };
  Some(list.and_then(|items| {
    items
      .iter()
      .map(|i| {
        i.name()
          .cloned()
          .ok_or_else(|| ParseError::at_item(i, "expected a bare word name"))
      })
      .collect::<Result<Vec<_>, _>>()
      .map(make)
  }))
}

/// A function's, defpact's or step's checks.
pub(crate) fn function_checks(model: &Model) -> Result<Vec<(CheckKind, Pre)>, ParseError> {
  let mut out = Vec::new();
  for item in model_items(model)? {
    if is_target_directive_item(&item) {
      continue;
    }
    let parsed = match &item {
      Item::Tree(t) => seq_items(t).and_then(|parts| match parts.as_slice() {
        [head, body] => head
          .name()
          .and_then(|h| CheckKind::from_name(h))
          .map(|k| pre_item(body).map(|b| (k, b))),
        _ => None,
      }),
      Item::Brace(..) => None,
    };
    match parsed {
      Some(r) => out.push(r?),
      None => {
        return Err(ParseError::at_item(
          &item,
          "expected an application of \"property\", \"succeeds-when\", or \"fails-when\"",
        ));
      },
    }
  }
  Ok(out)
}

/// A schema's invariants.
pub(crate) fn invariants(model: &Model) -> Result<Vec<Pre>, ParseError> {
  let mut out = Vec::new();
  for item in model_items(model)? {
    if is_target_directive_item(&item) {
      continue;
    }
    let parsed = match &item {
      Item::Tree(t) => seq_items(t).and_then(|parts| match parts.as_slice() {
        [head, body] if head.name().map(|n| &**n) == Some("invariant") => Some(pre_item(body)),
        _ => None,
      }),
      Item::Brace(..) => None,
    };
    match parsed {
      Some(r) => out.push(r?),
      None => return Err(ParseError::at_item(&item, "expected an application of \"invariant\"")),
    }
  }
  Ok(out)
}

fn in_item(item: &Item<'_>, message: &str) -> ParseError {
  ParseError::at_item(item, format!("in {item}, {message}"))
}

fn pre_item(item: &Item<'_>) -> Result<Pre, ParseError> {
  match item {
    Item::Tree(t) => pre(t),
    Item::Brace(fields, span) => {
      let mut out = Vec::new();
      let mut rest = fields.as_slice();
      while !rest.is_empty() {
        let [key, colon, value, tail @ ..] = rest else {
          return Err(in_item(item, "cannot parse as object"));
        };
        if colon.punct() != Some(&Punct::Colon) {
          return Err(in_item(item, "cannot parse as object"));
        }
        let Some(k) = key.string() else {
          return Err(in_item(key, "static key required"));
        };
        out.push((k.clone(), pre_item(value)?));
        rest = match tail {
          [] => &[],
          [comma, more @ ..] if comma.punct() == Some(&Punct::Comma) => more,
          _ => return Err(in_item(key, "unexpected token")),
        };
      }
      Ok(Pre {
        kind: PreKind::Object(out),
        span: span.clone(),
      })
    },
  }
}

/// A property expression.
pub(crate) fn pre(t: &Tree) -> Result<Pre, ParseError> {
  let kind = match &t.kind {
    PropKind::Atom(a) => match a {
      PropAtom::Integer(i) => PreKind::Int(i.clone()),
      PropAtom::Decimal(d) => PreKind::Dec(d.clone()),
      PropAtom::String(s) | PropAtom::Symbol(s) => PreKind::Str(s.clone()),
      PropAtom::Bool(b) => PreKind::Bool(*b),
      PropAtom::Name(n) => PreKind::Name(n.clone()),
      PropAtom::InvalidNumber(_) | PropAtom::Punct(_) | PropAtom::Keyword(_) => {
        return Err(ParseError::at(t, format!("in {}, expected property", render(t))));
      },
    },
    PropKind::List(items) => {
      let items = normalize(group(items)).ok_or_else(|| ParseError::at(t, MALFORMED_LIST))?;
      PreKind::List(items.iter().map(pre_item).collect::<Result<_, _>>()?)
    },
    PropKind::Seq(items) => {
      let parts = group(items);
      let Some(head) = parts.first().and_then(Item::name) else {
        return Err(ParseError::at(t, format!("in {}, expected property", render(t))));
      };
      match (&**head, &parts[1..]) {
        ("forall" | "exists", [Item::Tree(bs), body]) if seq_items(bs).is_some() => {
          let binders = binders(&seq_items(bs).unwrap_or_default()).map_err(|m| ParseError::at(t, m))?;
          PreKind::Quant {
            forall: &**head == "forall",
            binders,
            body: Box::new(pre_item(body)?),
          }
        },
        ("read", [_, _]) => {
          return Err(ParseError::at(
            t,
            format!(
              "in {}, read must specify a time ('before or 'after). example: (= result (read accounts user 'before))",
              render(t)
            ),
          ));
        },
        _ => PreKind::App(head.clone(), parts[1..].iter().map(pre_item).collect::<Result<_, _>>()?),
      }
    },
  };
  Ok(Pre {
    kind,
    span: t.span.clone(),
  })
}

/// `(x:integer y:string)`.
fn binders(items: &[Item<'_>]) -> Result<Vec<Binder>, String> {
  let mut out = Vec::new();
  let mut rest = items;
  while let Some(first) = rest.first() {
    let Some(name) = first.name() else {
      return Err(format!(
        "in {}, unexpected binding form",
        rest.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
      ));
    };
    match rest {
      [_, colon, ty, tail @ ..] if colon.punct() == Some(&Punct::Colon) => {
        let Some(ty) = qtype(ty) else {
          return Err(format!(
            "in {first}, currently objects can't be quantified in properties (issue 139)"
          ));
        };
        out.push(Binder { name: name.clone(), ty });
        rest = tail;
      },
      _ => {
        return Err(format!(
          "in {first}, type annotation required for all property bindings."
        ));
      },
    }
  }
  Ok(out)
}

fn qtype(item: &Item<'_>) -> Option<QTy> {
  if let Some(n) = item.name() {
    return Some(match &**n {
      "bool" => QTy::Ty(Ty::Bool),
      "decimal" => QTy::Ty(Ty::Dec),
      "integer" => QTy::Ty(Ty::Int),
      "string" => QTy::Ty(Ty::Str),
      "time" => QTy::Ty(Ty::Time),
      "keyset" | "guard" => QTy::Ty(Ty::Guard),
      "table" => QTy::Table,
      _ => return None,
    });
  }
  match item {
    Item::Tree(Tree {
      kind: PropKind::List(items),
      ..
    }) => match group(items).as_slice() {
      [inner] => match qtype(inner)? {
        QTy::Ty(t) => Some(QTy::Ty(Ty::List(Box::new(t)))),
        _ => None,
      },
      _ => None,
    },
    Item::Tree(t) => match seq_items(t)?.as_slice() {
      [head, table] if head.name().map(|n| &**n) == Some("column-of") => Some(QTy::ColumnOf(table.name()?.clone())),
      _ => None,
    },
    Item::Brace(..) => None,
  }
}

#[cfg(test)]
mod tests {
  use super::is_target_directive;

  #[test]
  fn target_directive_allowlist_is_exact() {
    for directive in [
      "target",
      "targets",
      "zk-system",
      "ledger-table",
      "private-table",
      "nullifier-table",
      "private",
      "public",
      "field-bits",
      "zk",
      "witness",
      "circuit-bound",
      "constructor",
    ] {
      assert!(is_target_directive(directive), "expected {directive} to be allowed");
    }
    for non_directive in [
      "",
      "property",
      "defproperty",
      "invariant",
      "succeeds-when",
      "fails-when",
      "bogus-prop",
    ] {
      assert!(
        !is_target_directive(non_directive),
        "expected {non_directive} to be rejected"
      );
    }
  }
}
