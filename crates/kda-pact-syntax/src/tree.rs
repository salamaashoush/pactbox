//! A lossless syntax tree stored flat.
//!
//! Nodes sit in one vector in preorder. Each records its kind, the tokens it
//! covers, and the index one past its last descendant, so the first child of
//! node `n` is `n + 1` and a child's next sibling is that child's `end`.
//! Tokens are not copied into the tree: a node covers a range of indices
//! into [`Tokens`], trivia included, and the root covers all of them.

use crate::kind::SyntaxKind;
use crate::lexer::Tokens;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeData {
  pub(crate) kind: SyntaxKind,
  pub(crate) first_token: u32,
  pub(crate) end_token: u32,
  pub(crate) end: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
  pub(crate) nodes: Vec<NodeData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) u32);

/// A child of a node: a nested node or one of the node's own tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Child {
  Node(NodeId),
  Token(u32),
}

impl Tree {
  pub const ROOT: NodeId = NodeId(0);

  #[must_use]
  pub fn kind(&self, n: NodeId) -> SyntaxKind {
    self.nodes[n.0 as usize].kind
  }

  /// Token indices `first..end` the node covers.
  #[must_use]
  pub fn token_range(&self, n: NodeId) -> std::ops::Range<u32> {
    let d = self.nodes[n.0 as usize];
    d.first_token..d.end_token
  }

  pub fn child_nodes(&self, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let end = self.nodes[n.0 as usize].end;
    let mut next = n.0 + 1;
    std::iter::from_fn(move || {
      if next >= end {
        return None;
      }
      let id = NodeId(next);
      next = self.nodes[next as usize].end;
      Some(id)
    })
  }

  /// Child nodes and the node's own tokens, in source order.
  pub fn children(&self, n: NodeId) -> impl Iterator<Item = Child> + '_ {
    let range = self.token_range(n);
    let mut token = range.start;
    let mut nodes = self.child_nodes(n).peekable();
    std::iter::from_fn(move || {
      if let Some(&c) = nodes.peek() {
        let c_range = self.token_range(c);
        if token >= c_range.start {
          nodes.next();
          token = token.max(c_range.end);
          return Some(Child::Node(c));
        }
      }
      (token < range.end).then(|| {
        token += 1;
        Child::Token(token - 1)
      })
    })
  }

  /// Renders the tree with one line per node and token, for tests.
  #[must_use]
  pub fn debug_dump(&self, src: &str, tokens: &Tokens) -> String {
    let mut out = String::new();
    self.dump(Self::ROOT, 0, src, tokens, &mut out);
    out
  }

  fn dump(&self, n: NodeId, depth: usize, src: &str, tokens: &Tokens, out: &mut String) {
    use std::fmt::Write;
    let _ = writeln!(out, "{:indent$}{:?}", "", self.kind(n), indent = depth * 2);
    for c in self.children(n) {
      match c {
        Child::Node(c) => self.dump(c, depth + 1, src, tokens, out),
        Child::Token(t) => {
          let kind = tokens.kinds[t as usize];
          if !kind.is_trivia() {
            let _ = writeln!(
              out,
              "{:indent$}{kind:?} {:?}",
              "",
              tokens.text(src, t as usize),
              indent = depth * 2 + 2
            );
          }
        },
      }
    }
  }
}

pub(crate) struct Builder {
  pub(crate) tree: Tree,
  stack: Vec<u32>,
}

impl Builder {
  pub(crate) fn new(capacity: usize) -> Self {
    Self {
      tree: Tree {
        nodes: Vec::with_capacity(capacity),
      },
      stack: Vec::new(),
    }
  }

  pub(crate) fn depth(&self) -> usize {
    self.stack.len()
  }

  pub(crate) fn start(&mut self, kind: SyntaxKind, first_token: u32) {
    let id = u32::try_from(self.tree.nodes.len()).unwrap_or(u32::MAX);
    self.tree.nodes.push(NodeData {
      kind,
      first_token,
      end_token: first_token,
      end: id + 1,
    });
    self.stack.push(id);
  }

  pub(crate) fn finish(&mut self, end_token: u32) {
    let Some(id) = self.stack.pop() else { return };
    let end = u32::try_from(self.tree.nodes.len()).unwrap_or(u32::MAX);
    let node = &mut self.tree.nodes[id as usize];
    node.end_token = end_token.max(node.first_token);
    node.end = end;
  }
}
