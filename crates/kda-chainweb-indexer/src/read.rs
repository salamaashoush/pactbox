//! The index's read side: a pool of read-only connections, which WAL lets
//! read while the writer commits, and the paging every list shares.
//!
//! Lists are newest first. Each row has a sort key of two integers (a
//! time or height, then a row id or chain) that grows with the row's
//! place in the list; a page is a keyset scan on an index ending in those
//! columns, so a deep page costs what the first does. A cursor is the key
//! of the row it names.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::types::ToSql;
use rusqlite::{Connection, OpenFlags};

use crate::filter;
use crate::index::IndexError;
use crate::schema;

/// The rows a page holds when the client does not say.
pub const DEFAULT_PAGE: usize = 20;
/// The most rows a page holds.
pub const MAX_PAGE: usize = 1000;

/// A pool of read-only connections to one index.
pub struct Reader {
  path: PathBuf,
  idle: Mutex<Vec<Connection>>,
}

impl Reader {
  /// Readers of the index at `path`, which must exist.
  ///
  /// # Errors
  ///
  /// The file failing to open.
  pub fn open(path: &Path) -> Result<Self, IndexError> {
    let reader = Self {
      path: path.to_owned(),
      idle: Mutex::new(Vec::new()),
    };
    let conn = reader.connect()?;
    reader.put(conn);
    Ok(reader)
  }

  fn connect(&self) -> Result<Connection, IndexError> {
    let conn = Connection::open_with_flags(
      &self.path,
      OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI,
    )?;
    schema::configure(&conn)?;
    filter::register(&conn)?;
    Ok(conn)
  }

  fn put(&self, conn: Connection) {
    if let Ok(mut idle) = self.idle.lock() {
      idle.push(conn);
    }
  }

  /// Runs `f` on a connection of the pool; it blocks, so async callers
  /// run it on a blocking thread.
  ///
  /// # Errors
  ///
  /// A connection failing to open, or `f`'s error.
  pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, IndexError>) -> Result<T, IndexError> {
    let pooled = self.idle.lock().ok().and_then(|mut idle| idle.pop());
    let conn = match pooled {
      Some(c) => c,
      None => self.connect()?,
    };
    let out = f(&conn);
    self.put(conn);
    out
  }
}

/// A row's place in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub i64, pub i64);

/// Which part of a list a page is: Relay's `first`/`after` forwards from
/// the newest, `last`/`before` backwards from the oldest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
  pub first: Option<usize>,
  pub last: Option<usize>,
  pub after: Option<Key>,
  pub before: Option<Key>,
  /// Rows to pass over first, reading forwards: chainweb-data's `offset`.
  pub skip: usize,
}

impl Window {
  #[must_use]
  pub fn first(n: usize) -> Self {
    Self {
      first: Some(n),
      ..Self::default()
    }
  }

  /// Whether the page is read from the old end: `last`, or `before`
  /// without `first`.
  fn backwards(&self) -> bool {
    self.first.is_none() && (self.last.is_some() || self.before.is_some())
  }

  fn size(&self) -> usize {
    self.first.or(self.last).unwrap_or(DEFAULT_PAGE).min(MAX_PAGE)
  }
}

/// A page of a list, newest first, each row with its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
  pub rows: Vec<(Key, T)>,
  pub has_next: bool,
  pub has_previous: bool,
}

impl<T> Page<T> {
  #[must_use]
  pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> Page<U> {
    Page {
      rows: self.rows.into_iter().map(|(k, t)| (k, f(t))).collect(),
      has_next: self.has_next,
      has_previous: self.has_previous,
    }
  }
}

/// A query being put together: `select` from `from`, and the conditions
/// and their parameters.
pub(crate) struct Query {
  select: String,
  from: String,
  conditions: Vec<String>,
  params: Vec<Box<dyn ToSql>>,
  /// The sort key's two columns.
  key: (&'static str, &'static str),
  arms: Option<Arms>,
}

/// Rows drawn from the union of index scans of one table, each read in
/// the list's order only as far as a page needs: an account's transfers
/// as sender and as receiver, which a single condition with `OR` would
/// make SQLite read and sort in full.
struct Arms {
  /// The outer query's row id column.
  outer: &'static str,
  table: &'static str,
  conditions: Vec<(String, Vec<Box<dyn ToSql>>)>,
}

impl Query {
  pub(crate) fn new(select: &str, from: &str, key: (&'static str, &'static str)) -> Self {
    Self {
      select: select.to_owned(),
      from: from.to_owned(),
      conditions: Vec::new(),
      params: Vec::new(),
      key,
      arms: None,
    }
  }

  /// Keeps the rows of `table` (whose row id `outer` names, and whose
  /// sort key has the outer key's column names) that any of `arms`
  /// selects.
  pub(crate) fn any_of(
    &mut self,
    outer: &'static str,
    table: &'static str,
    arms: Vec<(String, Vec<Box<dyn ToSql>>)>,
  ) -> &mut Self {
    self.arms = Some(Arms {
      outer,
      table,
      conditions: arms,
    });
    self
  }

  /// The arms as a condition and its parameters: each arm bounded by the
  /// window and limited to `limit` rows in the list's order, or whole.
  fn arms_condition<'q>(&'q self, window: Option<(&'q Window, usize)>) -> Option<(String, Vec<&'q dyn ToSql>)> {
    let arms = self.arms.as_ref()?;
    let inner = |c: &'static str| c.rsplit_once('.').map_or(c, |(_, n)| n);
    let (a, b) = (inner(self.key.0), inner(self.key.1));
    let mut params: Vec<&dyn ToSql> = Vec::new();
    let mut parts = Vec::new();
    for (condition, p) in &arms.conditions {
      params.extend(p.iter().map(AsRef::as_ref));
      let Some((w, limit)) = window else {
        parts.push(format!("SELECT id FROM {} WHERE {condition}", arms.table));
        continue;
      };
      let mut c = condition.clone();
      if let Some(k) = &w.after {
        let _ = write!(c, " AND ({a}, {b}) < (?, ?)");
        params.extend([&k.0 as &dyn ToSql, &k.1]);
      }
      if let Some(k) = &w.before {
        let _ = write!(c, " AND ({a}, {b}) > (?, ?)");
        params.extend([&k.0 as &dyn ToSql, &k.1]);
      }
      let dir = if w.backwards() { "ASC" } else { "DESC" };
      parts.push(format!(
        "SELECT id FROM (SELECT id FROM {} WHERE {c} ORDER BY {a} {dir}, {b} {dir} LIMIT {limit})",
        arms.table
      ));
    }
    Some((format!("{} IN ({})", arms.outer, parts.join(" UNION ALL ")), params))
  }

  /// Adds a condition whose `?`s take `params` in order.
  pub(crate) fn and(&mut self, condition: &str, params: Vec<Box<dyn ToSql>>) -> &mut Self {
    self.conditions.push(condition.to_owned());
    self.params.extend(params);
    self
  }

  pub(crate) fn when<T: ToSql + 'static>(&mut self, condition: &str, value: Option<T>) -> &mut Self {
    if let Some(v) = value {
      self.and(condition, vec![Box::new(v)]);
    }
    self
  }

  fn where_clause(&self, extra: &[&str]) -> String {
    let mut all: Vec<&str> = self.conditions.iter().map(String::as_str).collect();
    all.extend(extra);
    if all.is_empty() {
      String::new()
    } else {
      format!(" WHERE {}", all.join(" AND "))
    }
  }

  /// How many rows the query has, ignoring any window.
  pub(crate) fn count(&self, conn: &Connection) -> Result<u64, IndexError> {
    let mut params: Vec<&dyn ToSql> = self.params.iter().map(AsRef::as_ref).collect();
    let arms = self.arms_condition(None);
    let extra: Vec<&str> = arms.iter().map(|(c, _)| c.as_str()).collect();
    params.extend(arms.iter().flat_map(|(_, p)| p.iter().copied()));
    let sql = format!("SELECT count(*) FROM {}{}", self.from, self.where_clause(&extra));
    let n: i64 = conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?;
    Ok(u64::try_from(n).unwrap_or(0))
  }

  /// The page `window` names, each row read by `row` after the two key
  /// columns, which the select list must start with.
  pub(crate) fn page<T>(
    &self,
    conn: &Connection,
    window: &Window,
    row: impl Fn(&rusqlite::Row<'_>) -> Result<T, IndexError>,
  ) -> Result<Page<T>, IndexError> {
    let (a, b) = self.key;
    let size = window.size();
    let backwards = window.backwards();
    let skip = if backwards { 0 } else { window.skip };
    let mut params: Vec<&dyn ToSql> = self.params.iter().map(AsRef::as_ref).collect();
    let arms = self.arms_condition(Some((window, size + 1 + skip)));
    let mut bounds: Vec<String> = arms.iter().map(|(c, _)| c.clone()).collect();
    params.extend(arms.iter().flat_map(|(_, p)| p.iter().copied()));
    if let Some(k) = &window.after {
      bounds.push(format!("({a}, {b}) < (?, ?)"));
      params.extend([&k.0 as &dyn ToSql, &k.1]);
    }
    if let Some(k) = &window.before {
      bounds.push(format!("({a}, {b}) > (?, ?)"));
      params.extend([&k.0 as &dyn ToSql, &k.1]);
    }
    let bound: Vec<&str> = bounds.iter().map(String::as_str).collect();
    let order = if backwards {
      format!("{a} ASC, {b} ASC")
    } else {
      format!("{a} DESC, {b} DESC")
    };
    let sql = format!(
      "SELECT {a}, {b}, {} FROM {}{} ORDER BY {order} LIMIT {} OFFSET {skip}",
      self.select,
      self.from,
      self.where_clause(&bound),
      size + 1
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(params.as_slice())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
      out.push((Key(r.get(0)?, r.get(1)?), row(r)?));
    }
    let more = out.len() > size;
    out.truncate(size);
    if backwards {
      out.reverse();
    }
    let beyond = |key: Option<&Key>, newer: bool| -> Result<bool, IndexError> {
      let Some(k) = key else {
        return Ok(false);
      };
      let cmp = if newer { ">=" } else { "<=" };
      let at = format!("({a}, {b}) {cmp} (?, ?)");
      let arms = self.arms_condition(None);
      let mut extra: Vec<&str> = arms.iter().map(|(c, _)| c.as_str()).collect();
      extra.push(&at);
      let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM {}{})",
        self.from,
        self.where_clause(&extra)
      );
      let mut params: Vec<&dyn ToSql> = self.params.iter().map(AsRef::as_ref).collect();
      params.extend(arms.iter().flat_map(|(_, p)| p.iter().copied()));
      params.extend([&k.0 as &dyn ToSql, &k.1]);
      Ok(conn.prepare_cached(&sql)?.query_row(params.as_slice(), |r| r.get(0))?)
    };
    let (has_next, has_previous) = if backwards {
      (beyond(window.before.as_ref(), false)?, more)
    } else {
      (more, skip > 0 || beyond(window.after.as_ref(), true)?)
    };
    Ok(Page {
      rows: out,
      has_next,
      has_previous,
    })
  }
}
