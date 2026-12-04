//! `@model` annotations, kept beside a lowered module for verification.
//!
//! They are not part of the module: neither its hash nor its stored form
//! encodes them, as Pact 5 drops them before hashing. A module decoded from
//! storage has none; verification recovers them from its source.

use std::collections::BTreeMap;

use kda_pact_num::{Decimal, Integer};
use kda_pact_value::Text;

use crate::term::Span;

/// One `@model [ ... ]` annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
  pub props: Vec<Prop>,
  pub span: Span,
}

/// An element of a model: the annotation grammar is an uninterpreted tree
/// of parenthesised sequences, bracketed lists and atoms.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
  pub kind: PropKind,
  pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropKind {
  /// `( ... )`
  Seq(Vec<Prop>),
  /// `[ ... ]`
  List(Vec<Prop>),
  Atom(PropAtom),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Punct {
  LBrace,
  RBrace,
  Comma,
  Colon,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropAtom {
  /// A name as written, qualified or not (`x`, `m.x`, `ns.m.x`, `r::x`).
  Name(Text),
  Integer(Integer),
  Decimal(Decimal),
  /// A number whose digits are not ASCII, which the expression grammar
  /// only rejects when it is evaluated.
  InvalidNumber(Text),
  String(Text),
  /// `'name`, without the tick.
  Symbol(Text),
  Bool(bool),
  Punct(Punct),
  /// `let` or `lambda`, which the grammar admits as atoms.
  Keyword(Text),
}

/// Heads of the `@model` forms that configure a compilation target rather
/// than state a property. Verification skips them and `kda-pact-target`
/// reads them, so both agree on one list.
pub const TARGET_DIRECTIVE_HEADS: &[&str] = &[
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
];

#[must_use]
pub fn is_target_directive(head: &str) -> bool {
  TARGET_DIRECTIVE_HEADS.contains(&head)
}

/// The models of a module or interface, by where they are attached.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Models {
  pub module: Option<Model>,
  /// Of the definitions carrying one (functions, defpacts, schemas,
  /// capabilities, interface signatures), by name.
  pub defs: BTreeMap<Text, Model>,
  /// Of defpact steps, by defpact name and zero-based step index.
  pub steps: BTreeMap<(Text, u32), Model>,
}

impl Models {
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.module.is_none() && self.defs.is_empty() && self.steps.is_empty()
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
