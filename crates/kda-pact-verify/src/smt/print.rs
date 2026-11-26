//! SMT-LIB2 text for terms. Every closed compound term is a `define-fun`
//! named after its id, emitted once before first use, so shared subterms
//! are printed once however often they occur; terms under a quantifier are
//! printed inline.

use std::fmt::Write as _;

use super::term::{Node, Op, Sort, TermId, Terms};

pub(crate) fn sort(s: &Sort) -> String {
  match s {
    Sort::Bool => "Bool".to_owned(),
    Sort::Int => "Int".to_owned(),
    Sort::Str => "String".to_owned(),
    Sort::Guard => "Guard".to_owned(),
    Sort::Seq(e) => format!("(Seq {})", sort(e)),
    Sort::Array(k, v) => format!("(Array {} {})", sort(k), sort(v)),
  }
}

/// An SMT-LIB string literal: `"` doubled, anything outside printable
/// ASCII as `\u{...}`.
pub(crate) fn string_literal(s: &str) -> String {
  let mut out = String::with_capacity(s.len() + 2);
  out.push('"');
  for c in s.chars() {
    match c {
      '"' => out.push_str("\"\""),
      '\\' => out.push_str("\\u{5c}"),
      ' '..='~' => out.push(c),
      _ => {
        let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
      },
    }
  }
  out.push('"');
  out
}

fn op_name(op: Op) -> &'static str {
  match op {
    Op::Not => "not",
    Op::And => "and",
    Op::Or => "or",
    Op::Implies => "=>",
    Op::Ite => "ite",
    Op::Eq => "=",
    Op::Add => "+",
    Op::Sub | Op::Neg => "-",
    Op::Mul => "*",
    Op::Div => "div",
    Op::Mod => "mod",
    Op::Abs => "abs",
    Op::Lt => "<",
    Op::Le => "<=",
    Op::StrConcat => "str.++",
    Op::StrLen => "str.len",
    Op::StrSubstr => "str.substr",
    Op::StrContains => "str.contains",
    Op::StrPrefixOf => "str.prefixof",
    Op::StrSuffixOf => "str.suffixof",
    Op::StrToInt => "str.to_int",
    Op::IntToStr => "str.from_int",
    Op::StrLt => "str.<",
    Op::StrLe => "str.<=",
    Op::StrMaxChar(_) | Op::KeyPrincipal => "str.in_re",
    Op::SeqUnit => "seq.unit",
    Op::SeqConcat => "seq.++",
    Op::SeqLen => "seq.len",
    Op::SeqNth => "seq.nth",
    Op::SeqExtract => "seq.extract",
    Op::SeqContains => "seq.contains",
    Op::Select => "select",
    Op::Store => "store",
    Op::ConstArray => "const",
  }
}

/// Which declarations and definitions a solver session has seen. What is
/// emitted inside a `push` is forgotten at its `pop`, as the solver forgets
/// it.
#[derive(Default)]
pub(crate) struct Emitter {
  declared: Vec<bool>,
  defined: Vec<bool>,
  /// Per open scope: the terms defined and functions declared in it.
  scopes: Vec<(Vec<usize>, Vec<usize>)>,
}

impl Emitter {
  fn is_leaf(terms: &Terms, t: TermId) -> bool {
    match terms.node(t) {
      Node::Bool(_) | Node::Int(_) | Node::Str(_) | Node::EmptySeq(_) | Node::Bound(..) => true,
      Node::App(_, args) => args.is_empty(),
      Node::Op(..) | Node::Quant { .. } => false,
    }
  }

  pub(crate) fn push(&mut self) {
    self.scopes.push((Vec::new(), Vec::new()));
  }

  pub(crate) fn pop(&mut self) {
    if let Some((terms, funs)) = self.scopes.pop() {
      for t in terms {
        self.defined[t] = false;
      }
      for f in funs {
        self.declared[f] = false;
      }
    }
  }

  /// Emits the declarations and definitions `t` needs into `out`.
  pub(crate) fn ensure(&mut self, terms: &Terms, t: TermId, out: &mut String) {
    self.defined.resize(terms.len(), false);
    self.declared.resize(terms.fun_count(), false);
    let mut stack = vec![(t, false)];
    while let Some((t, children_done)) = stack.pop() {
      let i = t.index();
      if self.defined[i] {
        continue;
      }
      if children_done {
        self.defined[i] = true;
        if let Some(scope) = self.scopes.last_mut() {
          scope.0.push(i);
        }
        self.declare_head(terms, t, out);
        if !terms.is_open(t) && !Self::is_leaf(terms, t) {
          let _ = writeln!(
            out,
            "(define-fun t{i} () {} {})",
            sort(terms.sort(t)),
            self.body(terms, t)
          );
        }
        continue;
      }
      stack.push((t, true));
      match terms.node(t) {
        Node::App(_, args) | Node::Op(_, args) => {
          for &a in args.iter().rev() {
            stack.push((a, false));
          }
        },
        Node::Quant { body, .. } => stack.push((*body, false)),
        _ => {},
      }
    }
  }

  fn declare_head(&mut self, terms: &Terms, t: TermId, out: &mut String) {
    if let Node::App(f, _) = terms.node(t) {
      let fi = f.index();
      if !self.declared[fi] {
        self.declared[fi] = true;
        if let Some(scope) = self.scopes.last_mut() {
          scope.1.push(fi);
        }
        let d = terms.fun(*f);
        let params: Vec<String> = d.params.iter().map(sort).collect();
        let _ = writeln!(
          out,
          "(declare-fun {} ({}) {})",
          d.name,
          params.join(" "),
          sort(&d.result)
        );
      }
    }
  }

  /// How a term is referred to once ensured.
  pub(crate) fn expr(&self, terms: &Terms, t: TermId) -> String {
    if !terms.is_open(t) && !Self::is_leaf(terms, t) {
      return format!("t{}", t.index());
    }
    self.body(terms, t)
  }

  fn body(&self, terms: &Terms, t: TermId) -> String {
    match terms.node(t) {
      Node::Bool(b) => b.to_string(),
      Node::Int(i) => {
        if i.signum() < 0 {
          format!("(- {})", i.abs())
        } else {
          i.to_string()
        }
      },
      Node::Str(s) => string_literal(s),
      Node::EmptySeq(e) => format!("(as seq.empty (Seq {}))", sort(e)),
      Node::Bound(v, _) => format!("b{v}"),
      Node::App(f, args) => {
        let name = &terms.fun(*f).name;
        if args.is_empty() {
          name.clone()
        } else {
          let args: Vec<String> = args.iter().map(|a| self.expr(terms, *a)).collect();
          format!("({name} {})", args.join(" "))
        }
      },
      Node::Op(Op::StrMaxChar(max), args) => format!(
        "(str.in_re {} (re.* (re.range \"\\u{{0}}\" \"\\u{{{max:x}}}\")))",
        self.expr(terms, args[0])
      ),
      Node::Op(Op::KeyPrincipal, args) => format!(
        "(str.in_re {} (re.++ (str.to_re \"k:\") ((_ re.loop 64 64) (re.union (re.range \"0\" \"9\") (re.range \"a\" \"f\")))))",
        self.expr(terms, args[0])
      ),
      Node::Op(Op::ConstArray, args) => format!("((as const {}) {})", sort(terms.sort(t)), self.expr(terms, args[0])),
      Node::Op(op, args) => {
        let args: Vec<String> = args.iter().map(|a| self.expr(terms, *a)).collect();
        format!("({} {})", op_name(*op), args.join(" "))
      },
      Node::Quant { forall, vars, body } => {
        let binders: Vec<String> = vars.iter().map(|(v, s)| format!("(b{v} {})", sort(s))).collect();
        format!(
          "({} ({}) {})",
          if *forall { "forall" } else { "exists" },
          binders.join(" "),
          self.expr(terms, *body)
        )
      },
    }
  }
}
