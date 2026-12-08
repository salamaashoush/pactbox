//! Relay connections with the reference's names: one connection and edge
//! type per list, `edges`, `pageInfo`, and `totalCount` where the
//! reference has it, counted only when selected.

use std::sync::Arc;

use async_graphql::{Context, Object};
use rusqlite::Connection;

use super::{Api, bad_input, ids};
use crate::index::IndexError;
use crate::read::{Page, Window};

#[derive(Clone, Debug, Default)]
pub(crate) struct PageInfo {
  pub(crate) start: Option<String>,
  pub(crate) end: Option<String>,
  pub(crate) has_next: bool,
  pub(crate) has_previous: bool,
}

#[Object(name = "PageInfo")]
impl PageInfo {
  #[graphql(complexity = "child_complexity")]
  async fn end_cursor(&self) -> Option<&String> {
    self.end.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn has_next_page(&self) -> bool {
    self.has_next
  }

  #[graphql(complexity = "child_complexity")]
  async fn has_previous_page(&self) -> bool {
    self.has_previous
  }

  #[graphql(complexity = "child_complexity")]
  async fn start_cursor(&self) -> Option<&String> {
    self.start.as_ref()
  }
}

/// A count run against the index when `totalCount` is selected.
pub(crate) type Counter = Arc<dyn Fn(&Connection) -> Result<u64, IndexError> + Send + Sync>;

/// How a connection's `totalCount` is had.
#[derive(Clone)]
pub(crate) enum Total {
  Known(u64),
  Count(Counter),
}

impl Total {
  pub(crate) fn count(f: impl Fn(&Connection) -> Result<u64, IndexError> + Send + Sync + 'static) -> Self {
    Self::Count(Arc::new(f))
  }

  pub(crate) async fn get(&self, ctx: &Context<'_>) -> async_graphql::Result<i32> {
    let n = match self {
      Self::Known(n) => *n,
      Self::Count(f) => {
        let f = Arc::clone(f);
        ctx.data_unchecked::<Arc<Api>>().read(move |c| f(c)).await?
      },
    };
    Ok(i32::try_from(n).unwrap_or(i32::MAX))
  }
}

/// The window the arguments name. The reference refuses `after` with
/// `before` or `last`, and `first` with `last` or `before`, with these
/// texts; a cursor that is not one is refused too.
pub(crate) fn window(
  first: Option<i32>,
  last: Option<i32>,
  after: Option<String>,
  before: Option<String>,
) -> async_graphql::Result<Window> {
  let given = |n: Option<i32>| n.is_some_and(|n| n != 0);
  let refused = |text: &str| Err(super::internal(text));
  if after.is_some() && before.is_some() {
    return refused(r#"You cannot use both "after" and "before" at the same time. Please use only one or none."#);
  }
  if given(first) && given(last) {
    return refused(r#"You cannot use both "first" and "last" at the same time. Please use only one or none."#);
  }
  if before.is_some() && given(first) {
    return refused(
      r#"You cannot use both "before" and "first" at the same time. Use before with last or after with first instead."#,
    );
  }
  if after.is_some() && given(last) {
    return refused(
      r#"You cannot use both "after" and "last" at the same time. Use before with last or after with first instead."#,
    );
  }
  let size = |n: Option<i32>| n.filter(|&n| n > 0).map(|n| usize::try_from(n).unwrap_or(0));
  let key = |c: Option<String>| {
    c.map(|c| ids::key(&c).ok_or_else(|| bad_input(format!("Invalid cursor: {c}"))))
      .transpose()
  };
  Ok(Window {
    first: size(first),
    last: size(last),
    after: key(after)?,
    before: key(before)?,
    skip: 0,
  })
}

/// A page's edges and page info, each node built by `node`.
pub(crate) fn edges<T, N, E>(
  page: Page<T>,
  mut node: impl FnMut(T) -> N,
  edge: impl Fn(String, N) -> E,
) -> (Vec<E>, PageInfo) {
  let start = page.rows.first().map(|(k, _)| ids::cursor(*k));
  let end = page.rows.last().map(|(k, _)| ids::cursor(*k));
  let info = PageInfo {
    start,
    end,
    has_next: page.has_next,
    has_previous: page.has_previous,
  };
  let edges = page
    .rows
    .into_iter()
    .map(|(k, t)| edge(ids::cursor(k), node(t)))
    .collect();
  (edges, info)
}

/// A connection type and its edge type, with the reference's names, the
/// edges' nullability, and `totalCount` when the reference has it.
macro_rules! connection {
  (@edge $edge:ident = $edge_name:literal, $node:ty) => {
    pub(crate) struct $edge {
      pub(crate) cursor: String,
      pub(crate) node: $node,
    }

    #[async_graphql::Object(name = $edge_name)]
    impl $edge {
      #[graphql(complexity = "child_complexity")]
      async fn cursor(&self) -> &String {
        &self.cursor
      }

      #[graphql(complexity = "child_complexity")]
      async fn node(&self) -> &$node {
        &self.node
      }
    }
  };
  (@edges required, $edge:ident) => { Vec<&$edge> };
  (@edges nullable, $edge:ident) => { Vec<Option<&$edge>> };
  (@edges_value required, $e:expr) => { $e.iter().collect() };
  (@edges_value nullable, $e:expr) => { $e.iter().map(Some).collect() };
  ($conn:ident = $conn_name:literal, $edge:ident = $edge_name:literal, $node:ty, edges: $edges:ident, total: yes) => {
    connection!(@edge $edge = $edge_name, $node);

    pub(crate) struct $conn {
      pub(crate) edges: Vec<$edge>,
      pub(crate) page_info: $crate::graphql::connection::PageInfo,
      pub(crate) total: $crate::graphql::connection::Total,
    }

    impl $conn {
      pub(crate) fn of<T>(
        page: $crate::read::Page<T>,
        node: impl FnMut(T) -> $node,
        total: $crate::graphql::connection::Total,
      ) -> Self {
        let (edges, page_info) =
          $crate::graphql::connection::edges(page, node, |cursor, node| $edge { cursor, node });
        Self { edges, page_info, total }
      }
    }

    #[async_graphql::Object(name = $conn_name)]
    impl $conn {
      #[graphql(complexity = "child_complexity")]
      async fn edges(&self) -> connection!(@edges $edges, $edge) {
        connection!(@edges_value $edges, self.edges)
      }

      #[graphql(complexity = "child_complexity")]
      async fn page_info(&self) -> &$crate::graphql::connection::PageInfo {
        &self.page_info
      }

      #[graphql(complexity = "child_complexity")]
      async fn total_count(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<i32> {
        self.total.get(ctx).await
      }
    }
  };
  ($conn:ident = $conn_name:literal, $edge:ident = $edge_name:literal, $node:ty, edges: $edges:ident, total: no) => {
    connection!(@edge $edge = $edge_name, $node);

    pub(crate) struct $conn {
      pub(crate) edges: Vec<$edge>,
      pub(crate) page_info: $crate::graphql::connection::PageInfo,
    }

    impl $conn {
      pub(crate) fn of<T>(page: $crate::read::Page<T>, node: impl FnMut(T) -> $node) -> Self {
        let (edges, page_info) =
          $crate::graphql::connection::edges(page, node, |cursor, node| $edge { cursor, node });
        Self { edges, page_info }
      }
    }

    #[async_graphql::Object(name = $conn_name)]
    impl $conn {
      #[graphql(complexity = "child_complexity")]
      async fn edges(&self) -> connection!(@edges $edges, $edge) {
        connection!(@edges_value $edges, self.edges)
      }

      #[graphql(complexity = "child_complexity")]
      async fn page_info(&self) -> &$crate::graphql::connection::PageInfo {
        &self.page_info
      }
    }
  };
}

pub(crate) use connection;
