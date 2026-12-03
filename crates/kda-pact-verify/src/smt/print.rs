//! SMT-LIB2 text for terms. Every closed compound term is a `define-fun`
//! named after its id, emitted once before first use, so shared subterms
//! are printed once however often they occur; terms under a quantifier are
//! printed inline.

use std::fmt::Write as _;

use super::term::{Node, Op, Sort, TermId, Terms};

/// The datatype name of a record sort: a digest of its structure, so equal
/// sorts share one declaration.
pub(crate) fn record_name(fields: &[(kda_pact_value::Text, Sort)]) -> String {
  let mut text = String::new();
  for (k, s) in fields {
    let _ = write!(text, "{k}:{};", sort(s));
  }
  let mut h: u64 = 0xcbf2_9ce4_8422_2325;
  for b in text.bytes() {
    h ^= u64::from(b);
    h = h.wrapping_mul(0x0100_0000_01b3);
  }
  format!("Rec{h:016x}")
}

pub(crate) fn sort(s: &Sort) -> String {
  match s {
    Sort::Rec(fields) => record_name(fields),
    Sort::Bool => "Bool".to_owned(),
    Sort::Int => "Int".to_owned(),
    Sort::Field(p) => format!("(_ FiniteField {p})"),
    Sort::Str => "String".to_owned(),
    Sort::Guard => "Guard".to_owned(),
    Sort::Seq(e) => format!("(Seq {})", sort(e)),
    Sort::Array(k, v) => format!("(Array {} {})", sort(k), sort(v)),
    Sort::Fun(ps, r) => {
      let ps: Vec<String> = ps.iter().map(sort).collect();
      format!("(Array {} {})", ps.join(" "), sort(r))
    },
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
    Op::Mk | Op::Field(_) => "",
    Op::SeqMap => "seq.map",
    Op::SeqFoldl => "seq.foldl",
    Op::FfAdd => "ff.add",
    Op::FfMul => "ff.mul",
    Op::FfNeg => "ff.neg",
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
  /// Record datatypes declared, with the scope depth they were declared at.
  records: Vec<(String, usize)>,
}

impl Emitter {
  fn is_leaf(terms: &Terms, t: TermId) -> bool {
    match terms.node(t) {
      Node::Bool(_) | Node::Int(_) | Node::Ff { .. } | Node::Str(_) | Node::EmptySeq(_) | Node::Bound(..) => true,
      Node::App(_, args) => args.is_empty(),
      Node::Op(..) | Node::Quant { .. } | Node::Lambda { .. } => false,
    }
  }

  pub(crate) fn push(&mut self) {
    self.scopes.push((Vec::new(), Vec::new()));
  }

  pub(crate) fn pop(&mut self) {
    let depth = self.scopes.len();
    self.records.retain(|(_, d)| *d < depth);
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
      self.ensure_sort(terms.sort(t), out);
      match terms.node(t) {
        Node::Quant { vars, .. } | Node::Lambda { vars, .. } => {
          for (_, s) in vars {
            self.ensure_sort(s, out);
          }
        },
        _ => {},
      }
      match terms.node(t) {
        Node::App(_, args) | Node::Op(_, args) => {
          for &a in args.iter().rev() {
            stack.push((a, false));
          }
        },
        Node::Quant { body, .. } | Node::Lambda { body, .. } => stack.push((*body, false)),
        _ => {},
      }
    }
  }

  /// Declares the record datatypes a sort mentions.
  fn ensure_sort(&mut self, s: &Sort, out: &mut String) {
    match s {
      Sort::Seq(e) => self.ensure_sort(e, out),
      Sort::Array(k, v) => {
        self.ensure_sort(k, out);
        self.ensure_sort(v, out);
      },
      Sort::Fun(ps, r) => {
        for p in ps {
          self.ensure_sort(p, out);
        }
        self.ensure_sort(r, out);
      },
      Sort::Rec(fields) => {
        let name = record_name(fields);
        if self.records.iter().any(|(n, _)| *n == name) {
          return;
        }
        for (_, f) in fields {
          self.ensure_sort(f, out);
        }
        let selectors: Vec<String> = fields
          .iter()
          .enumerate()
          .map(|(i, (_, f))| format!("({name}_{i} {})", sort(f)))
          .collect();
        let _ = writeln!(
          out,
          "(declare-datatypes (({name} 0)) (((mk_{name} {}))))",
          selectors.join(" ")
        );
        self.records.push((name, self.scopes.len()));
      },
      Sort::Bool | Sort::Int | Sort::Field(_) | Sort::Str | Sort::Guard => {},
    }
  }

  fn declare_head(&mut self, terms: &Terms, t: TermId, out: &mut String) {
    if let Node::App(f, _) = terms.node(t) {
      let fi = f.index();
      if !self.declared[fi] {
        let d = terms.fun(*f);
        for p in &d.params {
          self.ensure_sort(p, out);
        }
        self.ensure_sort(&d.result, out);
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

  /// A term written out in full over the definitions already made, for a
  /// solver that drops its model on any new definition; `None` when it
  /// applies a function not declared yet.
  pub(crate) fn inline(&self, terms: &Terms, t: TermId) -> Option<String> {
    let i = t.index();
    let defined = self.defined.get(i).copied().unwrap_or(false);
    if defined && !terms.is_open(t) && !Self::is_leaf(terms, t) {
      return Some(format!("t{i}"));
    }
    let args_of = |args: &[TermId]| -> Option<Vec<String>> { args.iter().map(|a| self.inline(terms, *a)).collect() };
    match terms.node(t) {
      Node::App(f, args) => {
        if !self.declared.get(f.index()).copied().unwrap_or(false) {
          return None;
        }
        let name = &terms.fun(*f).name;
        if args.is_empty() {
          return Some(name.clone());
        }
        Some(format!("({name} {})", args_of(args)?.join(" ")))
      },
      Node::Op(Op::Field(n), args) => {
        let r = self.inline(terms, args[0])?;
        Some(format!("({}_{n} {r})", sort(terms.sort(args[0]))))
      },
      Node::Op(Op::Mk, args) => {
        let name = sort(terms.sort(t));
        let args = args_of(args)?;
        Some(if args.is_empty() {
          format!("mk_{name}")
        } else {
          format!("(mk_{name} {})", args.join(" "))
        })
      },
      Node::Op(Op::StrMaxChar(_) | Op::KeyPrincipal | Op::ConstArray, _) | Node::Quant { .. } | Node::Lambda { .. } => {
        defined.then(|| self.body(terms, t))
      },
      Node::Op(op, args) => Some(format!("({} {})", op_name(*op), args_of(args)?.join(" "))),
      Node::Bool(_) | Node::Int(_) | Node::Ff { .. } | Node::Str(_) | Node::EmptySeq(_) | Node::Bound(..) => {
        Some(self.body(terms, t))
      },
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
      Node::Ff { value, modulus } => format!("#f{value}m{modulus}"),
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
      Node::Op(Op::Mk, args) => {
        let args: Vec<String> = args.iter().map(|a| self.expr(terms, *a)).collect();
        if args.is_empty() {
          format!("mk_{}", sort(terms.sort(t)))
        } else {
          format!("(mk_{} {})", sort(terms.sort(t)), args.join(" "))
        }
      },
      Node::Op(Op::Field(i), args) => format!("({}_{i} {})", sort(terms.sort(args[0])), self.expr(terms, args[0])),
      Node::Op(op, args) => {
        let args: Vec<String> = args.iter().map(|a| self.expr(terms, *a)).collect();
        format!("({} {})", op_name(*op), args.join(" "))
      },
      Node::Lambda { vars, body } => {
        let binders: Vec<String> = vars.iter().map(|(v, s)| format!("(b{v} {})", sort(s))).collect();
        format!("(lambda ({}) {})", binders.join(" "), self.expr(terms, *body))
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
