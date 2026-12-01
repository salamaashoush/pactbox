//! User tables: each column an array from row key to value, row existence
//! another, with the tracking the database properties and invariants
//! need.

use std::collections::BTreeMap;

use kda_pact_ir::Span;
use kda_pact_value::Text;

use super::value::{GuardKind, GuardVal, Provenance, TableRef, Val, assemble, leaves, scatter, sort_of};
use super::{EventKind, Purity, R, ReadRecord, Sym, TableState, WriteRecord, stop};
use crate::encode::{self, Columns};
use crate::prop::Ty;
use crate::smt::{Sort, TermId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteKind {
  Insert,
  Update,
  Write,
}

impl WriteKind {
  fn name(self) -> &'static str {
    match self {
      Self::Insert => "insert",
      Self::Update => "update",
      Self::Write => "write",
    }
  }
}

/// The stored leaves of a table's columns.
pub(crate) fn column_leaves(columns: &[(Text, Ty)]) -> Vec<(Text, Ty)> {
  let mut out = Vec::new();
  for (c, t) in columns {
    leaves(c, t, &mut out);
  }
  out
}

impl Sym<'_> {
  /// The row at a key, column by column, from the table's arrays.
  pub(crate) fn row_at(&mut self, types: &BTreeMap<Text, Ty>, s: &TableState, key: TermId) -> BTreeMap<Text, Val> {
    let mut row = BTreeMap::new();
    for (c, t) in types {
      let v = assemble(c, t, &mut |leaf| self.t.select(s.cols[leaf], key));
      row.insert(c.clone(), v);
    }
    row
  }

  /// The table's columns, when the encoding can store every one of them.
  fn column_types(span: &Span, table: &TableRef) -> R<BTreeMap<Text, Ty>> {
    table
      .columns
      .iter()
      .map(|(k, t)| match t {
        Some(t)
          if column_leaves(&[(k.clone(), t.clone())])
            .iter()
            .all(|(_, l)| sort_of(l).is_some()) =>
        {
          Ok((k.clone(), t.clone()))
        },
        _ => stop(
          span,
          format!(
            "table {} has a column ({k}) of a type the encoding does not support",
            table.name
          ),
        ),
      })
      .collect()
  }

  /// The table's arrays in this transaction, created on first use.
  pub(crate) fn table_state(&mut self, span: &Span, table: &TableRef) -> R<TableState> {
    if let Some(s) = self.st.db.get(&table.key) {
      return Ok(s.clone());
    }
    let types = Self::column_types(span, table)?;
    let base = crate::smt::term::sanitize(&table.key);
    let mut cols = BTreeMap::new();
    for (c, t) in column_leaves(&types.into_iter().collect::<Vec<_>>()) {
      let sort = sort_of(&t).unwrap_or(Sort::Bool);
      let name = self.tx_name(&format!("{base}__{}", crate::smt::term::sanitize(&c)));
      cols.insert(c, self.t.fresh(&name, Sort::Array(Box::new(Sort::Str), Box::new(sort))));
    }
    let exists = self.t.fresh(
      &self.tx_name(&format!("{base}__exists")),
      Sort::Array(Box::new(Sort::Str), Box::new(Sort::Bool)),
    );
    let s = TableState { cols, exists };
    let tx = self.tx;
    if self.inputs.tables.len() <= tx {
      self.inputs.tables.resize(tx + 1, BTreeMap::new());
    }
    self.inputs.tables[tx].insert(table.key.clone(), (s.clone(), Vec::new()));
    let changed = self.changed_by_unknown(&table.module);
    let s = self.havocked(&table.key, &s, changed);
    self.st.db.insert(table.key.clone(), s.clone());
    Ok(s)
  }

  /// The table's arrays, replaced by unknown ones when `changed` holds.
  fn havocked(&mut self, key: &str, s: &TableState, changed: TermId) -> TableState {
    if self.t.as_bool(changed) == Some(false) {
      return s.clone();
    }
    let base = crate::smt::term::sanitize(key);
    let mut cols = BTreeMap::new();
    for (c, arr) in &s.cols {
      let sort = self.t.sort(*arr).clone();
      let fresh = self
        .t
        .fresh(&format!("{base}__{}__changed", crate::smt::term::sanitize(c)), sort);
      cols.insert(c.clone(), self.t.ite(changed, fresh, *arr));
    }
    let sort = self.t.sort(s.exists).clone();
    let fresh = self.t.fresh(&format!("{base}__exists__changed"), sort);
    let exists = self.t.ite(changed, fresh, s.exists);
    TableState { cols, exists }
  }

  /// After a call into a module no model knows (when `g` holds), every
  /// table not of `caller`, whose functions run read-only meanwhile.
  pub(crate) fn havoc_tables(&mut self, g: TermId, caller: &kda_pact_value::ModuleName) {
    let keys: Vec<Text> = self.st.db.keys().cloned().collect();
    for k in keys {
      let owner = k.rsplit_once('.').map(|(m, _)| m.to_owned()).unwrap_or_default();
      if owner == caller.to_string() {
        continue;
      }
      if let Some(s) = self.st.db.get(&k).cloned() {
        let h = self.havocked(&k, &s, g);
        self.st.db.insert(k, h);
      }
    }
  }

  /// Records a key the transaction touches: replay seeds it, and the
  /// table's invariants hold for its row as the transaction found it.
  fn touch(&mut self, span: &Span, table: &TableRef, key: TermId) -> R<()> {
    let tx = self.tx;
    let Some((initial, keys)) = self.inputs.tables.get_mut(tx).and_then(|t| t.get_mut(&table.key)) else {
      return Ok(());
    };
    if keys.contains(&key) {
      return Ok(());
    }
    keys.push(key);
    let initial = initial.clone();
    let types = Self::column_types(span, table)?;
    let mut cols = BTreeMap::new();
    for (c, t) in column_leaves(&types.clone().into_iter().collect::<Vec<_>>()) {
      let x = self.t.select(initial.cols[&c], key);
      self.prefer_loaded_modules(&Val::of(&t, x));
      cols.insert(c, (t, x));
    }
    let exists_term = self.t.select(initial.exists, key);
    self.inputs.rows.push(super::RowInput {
      tx,
      table: table.key.clone(),
      key,
      exists: exists_term,
      cols,
    });
    if let Some(prev) = self.prev_exists.get(&table.key).copied() {
      let before = self.t.select(prev, key);
      let now = self.t.select(initial.exists, key);
      let monotone = self.t.implies(before, now);
      self.assumptions.push(monotone);
    }
    let Some(invs) = self.invariants.get(&table.key) else {
      return Ok(());
    };
    let row = self.row_at(&types, &initial, key);
    let exists = self.t.select(initial.exists, key);
    for inv in invs.clone() {
      let holds = encode::invariant(&mut self.t, &inv, &Columns(&row)).map_err(|m| super::Stop {
        span: span.clone(),
        message: m,
      })?;
      let axiom = self.t.implies(exists, holds);
      self.assumptions.push(axiom);
    }
    Ok(())
  }

  fn table_access(&mut self, table: &TableRef) {
    if table.module != self.current_module() {
      self.fail(true);
    }
  }

  /// Whether the cell was written by this transaction before now.
  fn written(&mut self, table: &str, column: &str, key: TermId) -> TermId {
    let writes: Vec<(TermId, TermId)> = self
      .writes
      .iter()
      .filter(|w| &*w.table == table && w.cells.iter().any(|(c, ..)| &**c == column))
      .map(|w| (w.guard, w.key))
      .collect();
    let mut parts = Vec::new();
    for (g, k) in writes {
      let same = self.t.eq(k, key);
      parts.push(self.t.and(g, same));
    }
    self.t.or_all(&parts)
  }

  /// `read`, `with-read` and `with-default-read`: the row object, or the
  /// default when the row is missing.
  pub(crate) fn read_row(
    &mut self,
    span: &Span,
    table: &TableRef,
    key: TermId,
    fields: Option<Vec<Text>>,
    default: Option<BTreeMap<Text, Val>>,
    used: Option<Vec<Text>>,
  ) -> R<Val> {
    self.table_access(table);
    let s = self.table_state(span, table)?;
    let types = Self::column_types(span, table)?;
    if self.t.is_open(key) || self.in_lambda > 0 {
      return self.read_listed(span, &s, &types, key, fields, default);
    }
    self.touch(span, table, key)?;
    let exists = self.t.select(s.exists, key);
    let guard = self.guard();
    let mut row = self.row_at(&types, &s, key);
    for (c, t) in &types {
      if *t != Ty::Guard {
        continue;
      }
      let v = self.t.select(s.cols[c], key);
      let written = self.written(&table.key, c, key);
      let clean = self.t.not(written);
      let tru = self.t.tru();
      row.insert(
        c.clone(),
        Val::Guard(GuardVal {
          term: v,
          kind: GuardKind::Opaque,
          prov: vec![Provenance {
            table: table.key.clone(),
            column: c.clone(),
            key,
            cond: tru,
            clean,
          }],
        }),
      );
    }
    for v in row.values().cloned().collect::<Vec<_>>() {
      self.prefer_loaded_modules(&v);
    }
    let bound = used.clone();
    self.reads.push(ReadRecord {
      table: table.key.clone(),
      key,
      guard,
      columns: used.or_else(|| fields.clone()),
    });
    self.event(EventKind::Read {
      table: table.key.clone(),
      key,
      found: exists,
      row: row.clone(),
    });
    let row = match fields {
      Some(fs) => row.into_iter().filter(|(k, _)| fs.contains(k)).collect(),
      None => row,
    };
    match default {
      None => {
        let missing = self.t.not(exists);
        self.fail_if(missing, false);
        Ok(Val::Obj(row))
      },
      Some(d) if d.keys().eq(row.keys()) => self.merge(span, exists, Val::Obj(row), Val::Obj(d)),
      Some(d) => {
        // Only the fields the binding takes matter; one the default lacks
        // fails when the row is missing.
        let Some(bound) = bound else {
          return stop(span, "with-default-read whose default has other fields than the row");
        };
        let mut out = BTreeMap::new();
        for k in bound {
          let Some(r) = row.get(&k).cloned() else {
            self.fail(true);
            continue;
          };
          let v = if let Some(dv) = d.get(&k) {
            self.merge(span, exists, r, dv.clone())?
          } else {
            let missing = self.t.not(exists);
            self.fail_if(missing, true);
            r
          };
          out.insert(k, v);
        }
        Ok(Val::Obj(out))
      },
    }
  }

  /// A read at a key bound by a quantifier (a key of `keys`, under a
  /// `map`): the row from the table's arrays, with nothing recorded for
  /// the key, which no model names; properties about which rows were read
  /// are then not checked.
  fn read_listed(
    &mut self,
    span: &Span,
    s: &TableState,
    types: &BTreeMap<Text, Ty>,
    key: TermId,
    fields: Option<Vec<Text>>,
    default: Option<BTreeMap<Text, Val>>,
  ) -> R<Val> {
    self.reads_unrecorded = true;
    let exists = self.t.select(s.exists, key);
    let row = self.row_at(types, s, key);
    let row = match fields {
      Some(fs) => row.into_iter().filter(|(k, _)| fs.contains(k)).collect(),
      None => row,
    };
    match default {
      None => {
        let missing = self.t.not(exists);
        self.fail_if(missing, false);
        Ok(Val::Obj(row))
      },
      Some(d) if d.keys().eq(row.keys()) => self.merge(span, exists, Val::Obj(row), Val::Obj(d)),
      Some(_) => stop(
        span,
        "with-default-read under a quantifier whose default has other fields than the row",
      ),
    }
  }

  /// `keys`: the keys of the rows that exist, as a sequence the table's
  /// existence array is exactly the members of. That the VM lists them in
  /// code-point order, once each, is left out: solvers do not decide it in
  /// incremental sessions, and leaving it out only admits more lists, so a
  /// property proved still holds; a counterexample that needs another
  /// order does not replay.
  pub(crate) fn keys(&mut self, span: &Span, table: &TableRef) -> R<TermId> {
    self.table_access(table);
    let s = self.table_state(span, table)?;
    let name = self.tx_name(&format!("keys__{}", crate::smt::term::sanitize(&table.key)));
    let k = self.t.fresh(&name, Sort::Seq(Box::new(Sort::Str)));
    let x = self.t.bound(Sort::Str);
    let member = self.t.seq_contains(k, x);
    let set = self.t.lambda(&[x], member);
    let listed = self.t.eq(s.exists, set);
    self.assumptions.push(listed);
    let tx = self.tx;
    let initial = self
      .inputs
      .tables
      .get(tx)
      .and_then(|t| t.get(&table.key))
      .map(|(st, _)| st.clone());
    if let Some(initial) = initial {
      self.inputs.listed.push(super::Listed {
        tx,
        table: table.key.clone(),
        keys: k,
        initial,
        types: Self::column_types(span, table)?,
      });
    }
    Ok(k)
  }

  /// The row at a key as an object of the table's columns.
  pub(crate) fn listed_row(&mut self, span: &Span, table: &TableRef, key: TermId) -> R<Val> {
    self.reads_unrecorded = true;
    let s = self.table_state(span, table)?;
    let types = Self::column_types(span, table)?;
    Ok(Val::Obj(self.row_at(&types, &s, key)))
  }

  pub(crate) fn write_row(
    &mut self,
    span: &Span,
    kind: WriteKind,
    table: &TableRef,
    key: TermId,
    obj: BTreeMap<Text, Val>,
  ) -> R<Val> {
    let done = Val::Str(self.t.str("Write succeeded"));
    self.table_access(table);
    let types = Self::column_types(span, table)?;
    let mut obj = obj;
    for (k, v) in obj.clone() {
      if let (Val::Msg { .. }, Some(t)) = (&v, types.get(&k)) {
        let c = self.coerce(span, v, t)?;
        obj.insert(k, c);
      }
    }
    let fits = obj
      .iter()
      .all(|(k, v)| types.get(k).is_some_and(|t| v.ty().as_ref() == Some(t)))
      && (kind == WriteKind::Update || obj.len() == types.len());
    if !fits {
      self.fail(true);
      return Ok(done);
    }
    if self.st.purity == Purity::ReadOnly {
      self.fail(true);
      return Ok(done);
    }
    let s = self.table_state(span, table)?;
    let in_lambda = self.in_lambda > 0 || self.t.is_open(key);
    if !in_lambda {
      self.touch(span, table, key)?;
    }
    let existed = self.t.select(s.exists, key);
    match kind {
      WriteKind::Insert => self.fail_if(existed, true),
      WriteKind::Update => {
        let missing = self.t.not(existed);
        self.fail_if(missing, true);
      },
      WriteKind::Write => {},
    }
    let g = self.guard();
    let mut cols = s.cols.clone();
    let mut cells = Vec::new();
    let mut new_row = BTreeMap::new();
    for (c, t) in &types {
      let Some(v) = obj.get(c) else {
        let current = self.row_at(&BTreeMap::from([(c.clone(), t.clone())]), &s, key);
        new_row.extend(current);
        continue;
      };
      let mut parts = Vec::new();
      if !scatter(c, t, v, &mut parts) {
        self.fail(true);
        return Ok(done);
      }
      for (leaf, new) in parts {
        let old = self.t.select(s.cols[&leaf], key);
        let stored = self.t.ite(g, new, old);
        cols.insert(leaf.clone(), self.t.store(s.cols[&leaf], key, stored));
        let prev = if matches!(t, Ty::Int | Ty::Dec) {
          let zero = self.t.small(0);
          if kind == WriteKind::Insert {
            zero
          } else {
            self.t.ite(existed, old, zero)
          }
        } else {
          old
        };
        cells.push((leaf, new, prev));
      }
      new_row.insert(c.clone(), v.clone());
    }
    let now = self.t.or(g, existed);
    let exists = self.t.store(s.exists, key, now);
    self.st.db.insert(table.key.clone(), TableState { cols, exists });
    if in_lambda {
      self.writes_unrecorded = true;
      self.lambda_writes.insert(table.key.clone());
    } else {
      self.writes.push(WriteRecord {
        table: table.key.clone(),
        key,
        guard: g,
        cells,
      });
      self.event(EventKind::Write {
        table: table.key.clone(),
        kind: kind.name(),
        key,
        ok: g,
        row: obj,
      });
    }
    self.record_write_invariants(span, &table.key, g, &new_row, in_lambda)?;
    Ok(done)
  }

  fn record_write_invariants(
    &mut self,
    span: &Span,
    table_key: &Text,
    g: TermId,
    new_row: &BTreeMap<Text, Val>,
    in_lambda: bool,
  ) -> R<()> {
    if let Some(invs) = self.invariants.get(table_key) {
      for (i, inv) in invs.clone().iter().enumerate() {
        let holds = encode::invariant(&mut self.t, inv, &Columns(new_row)).map_err(|m| super::Stop {
          span: span.clone(),
          message: m,
        })?;
        let goal = self.t.implies(g, holds);
        if in_lambda {
          self.lambda_inv_goals.push((table_key.clone(), i, goal));
        } else {
          self.inv_goals.entry((table_key.clone(), i)).or_default().push(goal);
        }
      }
    }
    Ok(())
  }
}
