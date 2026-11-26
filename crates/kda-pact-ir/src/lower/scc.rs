//! Definition order: strongly connected components exactly as
//! containers-0.7's `stronglyConnComp` produces them, over the dependency
//! sets the reference computes from desugared definitions.
//!
//! The order is observable: it is the order definitions are renamed in
//! (which error is reported first) and the order the module hash encodes.

use crate::{RED_ZONE, STACK_SEGMENT};
use std::cmp::Ordering;
use std::collections::BTreeSet;

use kda_pact_value::{ModuleName, Text};

use super::desugar::{Node, PName, SDef, SDefKind, SMeta, SStep, SType, Term, TyName, abort};
use crate::error::LowerError;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Component {
  Acyclic(usize),
  /// Indices in the order the reference lists them, root first.
  Cyclic(Vec<usize>),
}

/// `stronglyConnComp` over nodes `0..keys.len()` with the given keys and
/// out-edges (keys, ascending; unknown keys ignored).
pub(super) fn components(keys: &[&str], edges: &[Vec<&str>]) -> Vec<Component> {
  let n = keys.len();
  if n == 0 {
    return Vec::new();
  }
  // graphFromEdges: vertices are the nodes stably sorted by key.
  let mut order: Vec<usize> = (0..n).collect();
  order.sort_by(|&a, &b| keys[a].cmp(keys[b]));
  let sorted: Vec<&str> = order.iter().map(|&i| keys[i]).collect();
  let key_vertex = |k: &str| -> Option<usize> {
    let (mut a, mut b) = (0_isize, n.cast_signed() - 1);
    while a <= b {
      let mid = a + (b - a) / 2;
      match k.cmp(sorted[mid.cast_unsigned()]) {
        Ordering::Less => b = mid - 1,
        Ordering::Equal => return Some(mid.cast_unsigned()),
        Ordering::Greater => a = mid + 1,
      }
    }
    None
  };
  let graph: Vec<Vec<usize>> = order
    .iter()
    .map(|&i| edges[i].iter().filter_map(|k| key_vertex(k)).collect())
    .collect();
  // transposeG: accumArray prepends, so each predecessor list ends up in
  // reverse order of the edge list.
  let mut transposed: Vec<Vec<usize>> = vec![Vec::new(); n];
  for (v, ws) in graph.iter().enumerate() {
    for &w in ws {
      transposed[w].push(v);
    }
  }
  for preds in &mut transposed {
    preds.reverse();
  }
  let mut post = Vec::with_capacity(n);
  let mut visited = vec![false; n];
  for v in 0..n {
    dfs(&transposed, v, &mut visited, &mut |_| {}, &mut |u| post.push(u));
  }
  let mut visited = vec![false; n];
  let mut out = Vec::new();
  for &root in post.iter().rev() {
    if visited[root] {
      continue;
    }
    let mut tree = Vec::new();
    dfs(&graph, root, &mut visited, &mut |u| tree.push(order[u]), &mut |_| {});
    out.push(if tree.len() == 1 && !graph[root].contains(&root) {
      Component::Acyclic(tree[0])
    } else {
      Component::Cyclic(tree)
    });
  }
  out
}

/// Depth-first from `root`, children in list order, reporting each vertex
/// on entry and on exit.
fn dfs(g: &[Vec<usize>], root: usize, visited: &mut [bool], pre: &mut impl FnMut(usize), post: &mut impl FnMut(usize)) {
  if visited[root] {
    return;
  }
  visited[root] = true;
  pre(root);
  let mut stack = vec![(root, 0)];
  while let Some(&mut (v, ref mut next)) = stack.last_mut() {
    if let Some(&w) = g[v].get(*next) {
      *next += 1;
      if !visited[w] {
        visited[w] = true;
        pre(w);
        stack.push((w, 0));
      }
    } else {
      post(v);
      stack.pop();
    }
  }
}

/// The names of the current module's definitions a definition depends on.
/// Lambda and let binders hide names; defcap and defpact parameters do
/// not, and a qualified name counts only with the current (mangled)
/// module.
pub(super) struct Deps<'a> {
  module: &'a ModuleName,
  names: &'a BTreeSet<Text>,
  hidden: Vec<Text>,
  out: BTreeSet<Text>,
  aborts: Option<char>,
}

impl<'a> Deps<'a> {
  /// # Errors
  ///
  /// The abort of an invalid number literal anywhere in the definition.
  pub(super) fn of(
    def: &SDef,
    module: &'a ModuleName,
    names: &'a BTreeSet<Text>,
  ) -> Result<BTreeSet<Text>, LowerError> {
    let mut d = Deps {
      module,
      names,
      hidden: Vec::new(),
      out: BTreeSet::new(),
      aborts: None,
    };
    d.def(def);
    match d.aborts {
      Some(c) => Err(abort(c)),
      None => Ok(d.out),
    }
  }

  fn visible(&self, n: &Text) -> bool {
    self.names.contains(n) && !self.hidden.contains(n)
  }

  fn name(&mut self, n: &PName) {
    match n {
      PName::Bare(b) if self.visible(b) => {
        self.out.insert(b.clone());
      },
      PName::Qualified(q) if self.visible(&q.name) && &q.module == self.module => {
        self.out.insert(q.name.clone());
      },
      _ => {},
    }
  }

  fn ty(&mut self, t: &SType) {
    match t {
      SType::List(t) => self.ty(t),
      SType::Object(n) | SType::Table(n) => match n {
        TyName::Bare(b) => self.name(&PName::Bare(b.clone())),
        TyName::Qualified(q) => self.name(&PName::Qualified(q.clone())),
      },
      SType::Prim(_) | SType::AnyList | SType::AnyObject | SType::Any | SType::ModRef(_) => {},
    }
  }

  fn ret(&mut self, t: Option<&SType>) {
    if let Some(t) = t {
      self.ty(t);
    }
  }

  fn arg_types<'s>(&mut self, args: impl IntoIterator<Item = &'s super::desugar::SArg>) {
    for a in args {
      if let Some(t) = &a.ty {
        self.ty(t);
      }
    }
  }

  fn term(&mut self, n: &Node) {
    stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || self.term_inner(n));
  }

  fn term_inner(&mut self, n: &Node) {
    match &n.term {
      Term::Var(name) => self.name(name),
      Term::Lam(args, body) => {
        self.arg_types(args);
        let mark = self.hidden.len();
        self.hidden.extend(args.iter().map(|a| a.name.clone()));
        self.term(body);
        self.hidden.truncate(mark);
      },
      Term::Let(arg, value, body) => {
        self.arg_types([arg]);
        self.term(value);
        self.hidden.push(arg.name.clone());
        self.term(body);
        self.hidden.pop();
      },
      Term::App(f, args) => {
        self.term(f);
        for a in args {
          self.term(a);
        }
      },
      Term::Seq(a, b) => {
        self.term(a);
        self.term(b);
      },
      Term::Nullary(x) => self.term(x),
      Term::Form(_, xs) | Term::List(xs) => {
        for x in xs {
          self.term(x);
        }
      },
      Term::Object(fields) => {
        for (_, x) in fields {
          self.term(x);
        }
      },
      Term::InvalidNumber(c) => {
        self.aborts.get_or_insert(*c);
      },
      Term::Builtin(_) | Term::Host(_) | Term::Const(_) => {},
    }
  }

  fn def(&mut self, def: &SDef) {
    match &def.kind {
      SDefKind::Defun(sig, body) => {
        self.term(body);
        self.arg_types(&sig.args);
        self.ret(sig.ret.as_ref());
      },
      SDefKind::Const { ty, value, .. } => {
        self.term(value);
        self.ret(ty.as_ref());
      },
      SDefKind::Cap(sig, body, meta) => {
        self.arg_types(&sig.args);
        self.ret(sig.ret.as_ref());
        self.term(body);
        if let SMeta::Managed { manager, .. } = meta {
          self.name(manager);
        }
      },
      SDefKind::Schema(fields) => {
        for t in fields.values() {
          self.ty(t);
        }
      },
      SDefKind::Table(schema) => self.name(schema),
      SDefKind::Pact(sig, steps) => {
        self.arg_types(&sig.args);
        self.ret(sig.ret.as_ref());
        for s in steps {
          match s {
            SStep::Step(b) => self.term(b),
            SStep::WithRollback(b, r) => {
              self.term(b);
              self.term(r);
            },
          }
        }
      },
      SDefKind::IfDefun(sig) | SDefKind::IfPact(sig) => {
        self.arg_types(&sig.args);
        self.ret(sig.ret.as_ref());
      },
      SDefKind::IfCap(sig, meta) => {
        self.arg_types(&sig.args);
        self.ret(sig.ret.as_ref());
        if let SMeta::Managed { manager, .. } = meta {
          self.name(&PName::Bare(manager.raw().clone()));
        }
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Component, components};

  #[test]
  fn matches_containers_example() {
    // `stronglyConnComp [("a",0,[1]),("b",1,[2,3]),("c",2,[1]),("d",3,[3])]`
    // is `[CyclicSCC ["d"], CyclicSCC ["b","c"], AcyclicSCC "a"]`.
    let keys = ["0", "1", "2", "3"];
    let edges = vec![vec!["1"], vec!["2", "3"], vec!["1"], vec!["3"]];
    assert_eq!(
      components(&keys, &edges),
      vec![
        Component::Cyclic(vec![3]),
        Component::Cyclic(vec![1, 2]),
        Component::Acyclic(0)
      ]
    );
  }

  #[test]
  fn independent_definitions_come_in_reverse_name_order() {
    let keys = ["c", "a", "b"];
    let edges = vec![vec![], vec![], vec![]];
    assert_eq!(
      components(&keys, &edges),
      vec![Component::Acyclic(0), Component::Acyclic(2), Component::Acyclic(1)]
    );
  }
}
