//! Replaying a counterexample in the VM: the model's arguments, rows,
//! message data, chain data, keysets, signatures and granted capabilities
//! become a real transaction, and the property is evaluated on what the VM
//! actually did. A counterexample that does not replay is reported as such,
//! never as a finding.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{
  DbError, DefPactState, ExecutionMode, MemoryDb, Namespace, PactDb, RowData, StoredModule, TxId, TxLog,
  WriteSemantics, WriteType,
};
use kda_pact_ir::{CapMeta, Def, Locations, ManagedMeta, Module, SourceName};
use kda_pact_value::{
  DefPactId, Field, Hash, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, PactValue, QualifiedName,
  TableName, Text,
};
use kda_pact_vm::state::{CapSlot, DefPactStep, QualCap};
use kda_pact_vm::{ChainData, Flag, Flags, Machine, TxEnv};

use crate::encode::{self, Facts};
use crate::model::Model;
use crate::prop::{Op, Prop, Ty};
use crate::report::CheckKind;
use crate::smt::{Answer, Session, SolverConfig, Sort, TermId, Terms};
use crate::sym::value::{LEAF, Provenance, Val};
use crate::sym::{EnforceRecord, ReadRecord, Sym, TableState, WriteRecord};

/// The terms replay needs from a model.
pub(crate) fn input_terms(sym: &Sym<'_>, out: &mut Vec<TermId>) {
  let i = &sym.inputs;
  for (_, v) in &i.args {
    crate::model::val_terms(v, out);
  }
  for row in &i.rows {
    out.push(row.key);
    out.push(row.exists);
    out.extend(row.cols.values().map(|(_, t)| *t));
  }
  for (_, _, key, has, value) in &i.msg {
    out.extend([*key, *has, *value]);
  }
  for (_, _, v) in &i.chain {
    crate::model::val_terms(v, out);
  }
  for (_, name, defined, guard) in &i.keysets {
    out.extend([*name, *defined, *guard]);
  }
  for (_, g, p) in &i.passes {
    out.extend([*g, *p]);
  }
  for site in &i.sites {
    out.extend([site.guard, site.passes, site.unscoped]);
    for (cond, cap) in &site.scope {
      out.push(*cond);
      for a in &cap.args {
        crate::model::val_terms(a, out);
      }
    }
  }
  for (_, _, _, args, granted) in &i.granted {
    for a in args {
      crate::model::val_terms(a, out);
    }
    out.push(*granted);
  }
  for (_, c) in &i.cancels {
    out.push(*c);
  }
  for l in &i.listed {
    out.push(l.keys);
  }
  for (g, text) in &i.guard_texts {
    out.extend([*g, *text]);
  }
  for (_, _, _, args, installed, amount) in &i.installed {
    for a in args {
      crate::model::val_terms(a, out);
    }
    out.push(*installed);
    if let Some(a) = amount {
      crate::model::val_terms(a, out);
    }
  }
}

/// What the replayed transaction did to the database.
#[derive(Default)]
struct Log {
  reads: Vec<(TableName, Text)>,
  /// Table, key, the row before (if any) and the fields written.
  writes: Vec<(TableName, Text, Option<RowData>, RowData)>,
}

struct Recorder {
  db: MemoryDb,
  log: Rc<RefCell<Log>>,
}

impl PactDb for Recorder {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    self.db.begin_tx(mode)
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    self.db.commit_tx()
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.db.rollback_tx()
  }

  fn tx_id(&self) -> TxId {
    self.db.tx_id()
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    self.db.begin_scope()
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    self.db.begin_scope_at(at)
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    self.db.discard_scope()
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    self.db.commit_scope()
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    self.db.rewind_scope(at)
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    self.db.create_user_table(table)
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    self.log.borrow_mut().reads.push((table.clone(), Text::from(key)));
    self.db.read_row(table, key)
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let before = self.db.read_row(table, key).ok().flatten();
    let r = self.db.write_row(wt, table, key, row.clone());
    if r.is_ok() {
      self
        .log
        .borrow_mut()
        .writes
        .push((table.clone(), Text::from(key), before, row));
    }
    r
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.db.keys(table)
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.db.read_keyset(name)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.db.write_keyset(name, keyset)
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    self.db.read_module(name)
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.db.write_module(name, data)
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self.db.module_names()
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.db.read_module_source(name, hash)
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.db.write_module_source(name, hash, code)
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.db.read_namespace(name)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.db.write_namespace(namespace)
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.db.read_defpact(id)
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.db.write_defpact(id, state)
  }
}

fn table_name(key: &str, modules: &BTreeMap<ModuleName, Arc<StoredModule>>) -> Option<TableName> {
  let (module, name) = key.rsplit_once('.')?;
  let module = modules.keys().find(|m| m.to_string() == module)?.clone();
  Some(TableName {
    name: Text::from(name),
    module,
  })
}

fn table_key(t: &TableName) -> Text {
  Text::from(format!("{}.{}", t.module, t.name))
}

/// The database the model starts from: every module, every table, and the
/// rows the first transaction touches as the model has them.
struct Seed {
  db: MemoryDb,
  /// Initial rows by table key and row key.
  rows: BTreeMap<Text, BTreeMap<Text, Object>>,
}

fn row_object(sym: &Sym<'_>, model: &Model, row: &crate::sym::RowInput) -> Result<Object, String> {
  let mut leaves = Vec::new();
  for (c, (ty, term)) in &row.cols {
    let v = model
      .value(&sym.t, &Val::of(ty, *term))
      .ok_or("a cell without a value")?;
    leaves.push((c.split(LEAF).map(Text::from).collect::<Vec<_>>(), v));
  }
  Ok(nest(&leaves))
}

/// An object from values at field paths.
fn nest(leaves: &[(Vec<Text>, PactValue)]) -> Object {
  let mut fields: BTreeMap<Text, Vec<(Vec<Text>, PactValue)>> = BTreeMap::new();
  let mut out = Vec::new();
  for (path, v) in leaves {
    match path.as_slice() {
      [field] => out.push((Field(field.clone()), v.clone())),
      [field, rest @ ..] => fields
        .entry(field.clone())
        .or_default()
        .push((rest.to_vec(), v.clone())),
      [] => {},
    }
  }
  for (field, inner) in fields {
    out.push((Field(field), PactValue::Object(Arc::new(nest(&inner)))));
  }
  Object::from_fields(out)
}

/// The value at a field path in a row.
fn at_path<'v>(row: &'v Object, path: &str) -> Option<&'v PactValue> {
  let mut parts = path.split(LEAF);
  let mut v = row.get(parts.next()?)?;
  for p in parts {
    let PactValue::Object(o) = v else { return None };
    v = o.get(p)?;
  }
  Some(v)
}

fn seed(
  stored: &BTreeMap<ModuleName, Arc<StoredModule>>,
  sym: &Sym<'_>,
  model: &Model,
  extra: &[crate::sym::RowInput],
) -> Result<Seed, String> {
  let t = &sym.t;
  let err = |e: DbError| format!("{e:?}");
  let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
  for (name, s) in stored {
    db.write_module(name, s.clone()).map_err(err)?;
    if let kda_pact_ir::ModuleData::Module(m) = &s.module {
      for d in &m.defs {
        if let Def::Table(tb) = d {
          db.create_user_table(&TableName {
            name: tb.name.clone(),
            module: name.clone(),
          })
          .map_err(err)?;
        }
      }
    }
  }
  let mut rows: BTreeMap<Text, BTreeMap<Text, Object>> = BTreeMap::new();
  for row in sym.inputs.rows.iter().chain(extra).filter(|r| r.tx == 0) {
    let table = table_name(&row.table, stored).ok_or("a table of an unknown module")?;
    let key = Text::from(model.string(t, row.key).ok_or("a row key without a value")?);
    let entry = rows.entry(row.table.clone()).or_default();
    if entry.contains_key(&key) || model.bool(t, row.exists) != Some(true) {
      continue;
    }
    let obj = row_object(sym, model, row)?;
    db.write_row(WriteType::Write, &table, &key, Arc::new(obj.clone()))
      .map_err(err)?;
    entry.insert(key, obj);
  }
  for (tx, name, defined, guard) in &sym.inputs.keysets {
    if *tx != 0 || model.bool(t, *defined) != Some(true) {
      continue;
    }
    let name = model.string(t, *name).ok_or("a keyset name without a value")?;
    let Some(ks) = KeySetName::parse(&name) else { continue };
    let id = model.guard(t, *guard).ok_or("a keyset without a value")?;
    let PactValue::Guard(g) = &model.keyset(id) else {
      continue;
    };
    let kda_pact_value::Guard::KeySet(k) = &**g else {
      continue;
    };
    db.write_keyset(&ks, k.clone()).map_err(err)?;
  }
  Ok(Seed { db, rows })
}

/// What one transaction (a defpact step) runs with.
struct TxPlan {
  env: TxEnv,
  /// Capabilities a caller granted.
  slots: Vec<QualCap>,
  /// Guard elements signed for.
  signers: Vec<usize>,
  /// Those signed for without a capability scope.
  unscoped: Vec<usize>,
}

fn chain_data(sym: &Sym<'_>, model: &Model, tx: usize) -> Result<ChainData, String> {
  let mut chain = ChainData::default();
  for (_, name, v) in sym.inputs.chain.iter().filter(|c| c.0 == tx) {
    let value = model.value(&sym.t, v).ok_or("chain data without a value")?;
    let count = |i: &kda_pact_num::Integer| i.to_i64().and_then(|i| u64::try_from(i).ok());
    match (&**name, &value) {
      ("chain-id", PactValue::String(s)) => chain.chain_id = s.clone(),
      ("block-height", PactValue::Integer(i)) => chain.block_height = count(i).ok_or("a block height out of range")?,
      ("block-time", PactValue::Time(tm)) => chain.block_time = tm.posix_micros(),
      ("prev-block-hash", PactValue::String(s)) => chain.prev_block_hash = s.clone(),
      ("sender", PactValue::String(s)) => chain.sender = s.clone(),
      ("gas-limit", PactValue::Integer(i)) => chain.gas_limit = count(i).ok_or("a gas limit out of range")?,
      ("gas-price", PactValue::Decimal(d)) => chain.gas_price = d.clone(),
      _ => return Err(format!("chain data {name} of an unexpected type")),
    }
  }
  Ok(chain)
}

fn plan(
  stored: &BTreeMap<ModuleName, Arc<StoredModule>>,
  sym: &Sym<'_>,
  model: &Model,
  tx: usize,
  args: &[PactValue],
) -> Result<TxPlan, String> {
  let t = &sym.t;
  let mut data = Vec::new();
  for (i, a) in args.iter().enumerate() {
    data.push((Field(Text::from(format!("__verify_arg_{i}"))), a.clone()));
  }
  for (_, ty, key, has, value) in sym.inputs.msg.iter().filter(|m| m.0 == tx) {
    if model.bool(t, *has) != Some(true) {
      continue;
    }
    let key = model.string(t, *key).ok_or("a message key without a value")?;
    let v = model
      .value(t, &Val::of(ty, *value))
      .ok_or("a message value without a value")?;
    data.push((Field(Text::from(key)), v));
  }
  let mut env = TxEnv::new(Hash(Arc::from(&[][..])));
  env.flags = Flags::session().with(Flag::DisableRuntimeRtc);
  env.data = PactValue::Object(Arc::new(Object::from_fields(data)));
  env.chain = chain_data(sym, model, tx)?;
  let mut signers = Vec::new();
  for (_, g, p) in sym.inputs.passes.iter().filter(|p| p.0 == tx) {
    if model.bool(t, *p) == Some(true)
      && let Some(id) = model.guard(t, *g)
      && !signers.contains(&id)
    {
      signers.push(id);
    }
  }
  let unscoped = signers.clone();
  let value_of = |a: &Val| model.value(t, a);
  let granted_by_caller = caller_grants(sym, model, tx);
  for (id, caps) in scopes(sym, model, tx, &signers, &granted_by_caller) {
    if !signers.contains(&id) {
      signers.push(id);
    }
    env.signers.insert(Text::from(model.guard_key(id)), caps);
  }
  for id in &signers {
    env.signers.entry(Text::from(model.guard_key(*id))).or_default();
  }
  let mut caps = Vec::new();
  for (_, module, name, filtered, installed, amount) in sym.inputs.installed.iter().filter(|i| i.0 == tx) {
    if model.bool(t, *installed) != Some(true) {
      continue;
    }
    let mut args: Vec<PactValue> = filtered
      .iter()
      .map(value_of)
      .collect::<Option<_>>()
      .ok_or("a capability argument without a value")?;
    if let Some(a) = amount {
      let index = managed_index(stored, module, name).ok_or("a managed capability without its parameter")?;
      args.insert(
        index.min(args.len()),
        value_of(a).ok_or("a managed amount without a value")?,
      );
    }
    caps.push(QualCap {
      name: QualifiedName {
        name: name.clone(),
        module: module.clone(),
      },
      args,
    });
  }
  if !caps.is_empty() {
    env.signers.insert(Text::from("verify-capability-signer"), caps);
  }
  let mut slots = Vec::new();
  for (_, module, name, args, granted) in sym.inputs.granted.iter().filter(|g| g.0 == tx) {
    if model.bool(t, *granted) != Some(true) {
      continue;
    }
    slots.push(QualCap {
      name: QualifiedName {
        name: name.clone(),
        module: module.clone(),
      },
      args: args
        .iter()
        .map(value_of)
        .collect::<Option<_>>()
        .ok_or("a granted capability argument without a value")?,
    });
  }
  Ok(TxPlan {
    env,
    slots,
    signers,
    unscoped,
  })
}

/// The capabilities a caller granted, as the model has them.
fn caller_grants(sym: &Sym<'_>, model: &Model, tx: usize) -> Vec<QualCap> {
  let t = &sym.t;
  sym
    .inputs
    .granted
    .iter()
    .filter(|g| g.0 == tx && model.bool(t, g.4) == Some(true))
    .filter_map(|(_, module, name, args, _)| {
      Some(QualCap {
        name: QualifiedName {
          name: name.clone(),
          module: module.clone(),
        },
        args: args.iter().map(|a| model.value(t, a)).collect::<Option<_>>()?,
      })
    })
    .collect()
}

/// The capabilities to scope each guard element's signature to, for the
/// enforcements its unscoped signature (if any) does not explain: those in
/// scope where it passes, less those in scope where it fails.
fn scopes(
  sym: &Sym<'_>,
  model: &Model,
  tx: usize,
  unscoped: &[usize],
  caller: &[QualCap],
) -> Vec<(usize, Vec<QualCap>)> {
  let t = &sym.t;
  let mut wanted: BTreeMap<usize, (Vec<QualCap>, Vec<QualCap>)> = BTreeMap::new();
  for site in sym.inputs.sites.iter().filter(|s| s.tx == tx) {
    let Some(id) = model.guard(t, site.guard) else { continue };
    let passes = model.bool(t, site.passes) == Some(true);
    let allowed = model.bool(t, site.unscoped) == Some(true);
    if passes && allowed && unscoped.contains(&id) {
      continue;
    }
    let mut tokens: Vec<QualCap> = site
      .scope
      .iter()
      .filter(|(c, _)| model.bool(t, *c) == Some(true))
      .filter_map(|(_, cap)| {
        Some(QualCap {
          name: QualifiedName {
            name: cap.name.clone(),
            module: cap.module.clone(),
          },
          args: cap.args.iter().map(|a| model.value(t, a)).collect::<Option<_>>()?,
        })
      })
      .collect();
    if site.caller {
      tokens.extend(caller.iter().cloned());
    }
    let entry = wanted.entry(id).or_default();
    if passes {
      entry.0.extend(tokens);
    } else {
      entry.1.extend(tokens);
    }
  }
  wanted
    .into_iter()
    .filter_map(|(id, (pass, fail))| {
      let mut caps: Vec<QualCap> = Vec::new();
      for c in pass {
        if !fail.contains(&c) && !caps.contains(&c) {
          caps.push(c);
        }
      }
      (!caps.is_empty() && !unscoped.contains(&id)).then_some((id, caps))
    })
    .collect()
}

fn managed_index(stored: &BTreeMap<ModuleName, Arc<StoredModule>>, module: &ModuleName, name: &str) -> Option<usize> {
  let kda_pact_ir::ModuleData::Module(m) = &stored.get(module)?.module else {
    return None;
  };
  m.defs.iter().find_map(|d| match d {
    Def::Cap(c) if *c.spec.name == *name => match &c.meta {
      CapMeta::Managed(ManagedMeta::User { index, .. }) => Some(*index as usize),
      _ => None,
    },
    _ => None,
  })
}

/// The outcome of running the function, or every step of the defpact the
/// model takes.
struct Outcome {
  result: Result<PactValue, String>,
  log: Log,
  /// Rows after the run, for the keys touched.
  after: BTreeMap<Text, BTreeMap<Text, Option<Object>>>,
}

/// Starts a transaction with the plan's environment and grants.
fn begin(machine: &mut Machine, plan: TxPlan, drop_signer: Option<&str>) {
  let mut env = plan.env;
  if let Some(key) = drop_signer {
    env.signers.remove(key);
  }
  machine.set_tx_env(env);
  machine.reset_state();
  for cap in plan.slots {
    machine.state_mut().caps.slots.push(CapSlot {
      cap,
      composed: Vec::new(),
    });
  }
}

/// Runs the counterexample: the call, then each later defpact step the
/// model reaches (after writing the rows it says other transactions left),
/// or the rollback when the model cancels.
fn run(case: &Case<'_>, args: &[PactValue], drop_signer: Option<usize>) -> Result<(Outcome, Seed), String> {
  let (stored, sym, model, m) = (case.stored, case.sym, case.model, case.module);
  let seed_db = seed(stored, sym, model, case.extra_rows)?;
  let rows = seed_db.rows.clone();
  let log = Rc::new(RefCell::new(Log::default()));
  let recorder = Recorder {
    db: seed_db.db,
    log: log.clone(),
  };
  let mut machine = Machine::new(Box::new(recorder), TxEnv::new(Hash(Arc::from(&[][..]))));
  let _ = machine.db_mut().begin_tx(ExecutionMode::Transactional);
  let dropped = drop_signer.map(|id| model.guard_key(id));
  begin(&mut machine, plan(stored, sym, model, 0, args)?, dropped.as_deref());
  let refs: Vec<String> = args
    .iter()
    .enumerate()
    .map(|(i, a)| match a {
      PactValue::ModRef(m) => m.module.to_string(),
      _ => format!("(read-msg \"__verify_arg_{i}\")"),
    })
    .collect();
  let code = format!("({}.{} {})", m.name, case.function, refs.join(" "));
  let mut result = match machine.run_source(&SourceName::default(), &code, kda_pact_syntax::Entry::Program) {
    Ok(mut vals) => vals
      .pop()
      .map(|v| v.to_pact_value())
      .ok_or_else(|| "no value".to_owned()),
    Err(e) => Err(e.to_string()),
  };
  let mut rows = rows;
  if let Some(Def::Pact(p)) = m.defs.iter().find(|d| d.name() == case.function) {
    let steps = case.step.map_or(p.steps.len(), |s| s + 1);
    let (r, at_step) = continue_steps(case, &mut machine, &log, steps, result, args, dropped.as_deref())?;
    result = r;
    if let Some(at_step) = at_step {
      rows = at_step;
    }
  }
  let after = rows_after(stored, &mut machine, &log, &rows);
  drop(machine);
  let log = Rc::try_unwrap(log).map(RefCell::into_inner).unwrap_or_default();
  let outcome = Outcome { result, log, after };
  Ok((
    outcome,
    Seed {
      db: MemoryDb::new(WriteSemantics::Merge, Locations::Line),
      rows,
    },
  ))
}

/// Each later defpact step the model reaches, after writing the rows it
/// says other transactions left, or the rollback when it cancels. For a
/// step's own checks, also the rows its transaction starts from, as the
/// model has them.
fn continue_steps(
  case: &Case<'_>,
  machine: &mut Machine,
  log: &Rc<RefCell<Log>>,
  steps: usize,
  mut result: Result<PactValue, String>,
  args: &[PactValue],
  dropped: Option<&str>,
) -> Result<(Result<PactValue, String>, Option<SeededRows>), String> {
  let (stored, sym, model) = (case.stored, case.sym, case.model);
  let mut at_step = None;
  for i in 1..steps {
    if result.is_err() {
      break;
    }
    let Some(exec) = machine.state().defpact.clone() else {
      break;
    };
    let cancelled = sym
      .inputs
      .cancels
      .iter()
      .find(|(s, _)| *s == i)
      .and_then(|(_, c)| model.bool(&sym.t, *c))
      .unwrap_or(false);
    if cancelled && !exec.step_has_rollback {
      break;
    }
    let target = case.step == Some(i);
    let mut seeded: SeededRows = BTreeMap::new();
    // Rows other transactions left are not this defpact's writes.
    let logged = log.borrow().writes.len();
    for row in sym.inputs.rows.iter().chain(case.extra_rows).filter(|r| r.tx == i) {
      let table = table_name(&row.table, stored).ok_or("a table of an unknown module")?;
      let key = model.string(&sym.t, row.key).ok_or("a row key without a value")?;
      let exists = model.bool(&sym.t, row.exists) == Some(true);
      let current = machine.db_mut().read_row(&table, &key).ok().flatten();
      match (exists, current) {
        (true, _) => {
          let obj = row_object(sym, model, row)?;
          seeded
            .entry(row.table.clone())
            .or_default()
            .insert(Text::from(key.as_str()), obj.clone());
          machine
            .db_mut()
            .write_row(WriteType::Write, &table, &key, Arc::new(obj))
            .map_err(|e| format!("{e:?}"))?;
        },
        (false, Some(_)) => return Err("the model removes a row between steps".to_owned()),
        (false, None) => {},
      }
    }
    log.borrow_mut().writes.truncate(logged);
    log.borrow_mut().reads.clear();
    if target {
      log.borrow_mut().writes.clear();
      at_step = Some(seeded);
    }
    begin(machine, plan(stored, sym, model, i, args)?, dropped);
    let step = DefPactStep {
      step: i64::try_from(if cancelled { i - 1 } else { i }).unwrap_or(i64::MAX),
      rollback: cancelled,
      id: exec.id.clone(),
      resume: None,
    };
    result = machine
      .resume_defpact(&kda_pact_ir::Span::default(), step, None)
      .map_err(|e| e.to_string());
    if cancelled {
      break;
    }
  }
  Ok((result, at_step))
}

/// Rows by table key and row key.
type SeededRows = BTreeMap<Text, BTreeMap<Text, Object>>;

/// The rows the run read or wrote, and the seeded ones, as they are now.
fn rows_after(
  stored: &BTreeMap<ModuleName, Arc<StoredModule>>,
  machine: &mut Machine,
  log: &Rc<RefCell<Log>>,
  rows: &BTreeMap<Text, BTreeMap<Text, Object>>,
) -> BTreeMap<Text, BTreeMap<Text, Option<Object>>> {
  let mut after: BTreeMap<Text, BTreeMap<Text, Option<Object>>> = BTreeMap::new();
  let touched: Vec<(TableName, Text)> = {
    let l = log.borrow();
    l.reads
      .iter()
      .cloned()
      .chain(l.writes.iter().map(|(t, k, ..)| (t.clone(), k.clone())))
      .collect()
  };
  for (table, key) in touched {
    let row = machine
      .db_mut()
      .read_row(&table, &key)
      .ok()
      .flatten()
      .map(|r| (*r).clone());
    after.entry(table_key(&table)).or_default().insert(key, row);
  }
  for (table, rs) in rows {
    let Some(tn) = table_name(table, stored) else { continue };
    for key in rs.keys() {
      let row = machine.db_mut().read_row(&tn, key).ok().flatten().map(|r| (*r).clone());
      after
        .entry(table.clone())
        .or_default()
        .entry(key.clone())
        .or_insert(row);
    }
  }
  after
}

/// A counterexample to replay.
pub(crate) struct Case<'a> {
  pub(crate) stored: &'a BTreeMap<ModuleName, Arc<StoredModule>>,
  pub(crate) module: &'a Arc<Module>,
  pub(crate) function: &'a str,
  /// For a defpact step's own checks: the step.
  pub(crate) step: Option<usize>,
  /// Rows the model lists that no read touched.
  pub(crate) extra_rows: &'a [crate::sym::RowInput],
  pub(crate) sym: &'a Sym<'a>,
  pub(crate) facts: &'a Facts,
  pub(crate) model: &'a Model,
  pub(crate) kind: CheckKind,
  pub(crate) prop: Option<&'a Prop>,
  /// Whether the check's counterexample is a successful transaction.
  pub(crate) expect_success: bool,
  pub(crate) solver: &'a SolverConfig,
}

/// What the VM did with the counterexample's inputs.
struct Observed {
  args: Vec<PactValue>,
  outcome: Outcome,
  rows: BTreeMap<Text, BTreeMap<Text, Object>>,
  /// Guard elements whose signature the run cannot do without.
  enforced: Vec<usize>,
  signers: Vec<usize>,
}

/// Replays the counterexample; `Ok` when the VM reproduces it.
pub(crate) fn replay(case: &Case<'_>) -> Result<(), String> {
  let (stored, sym, model) = (case.stored, case.sym, case.model);
  let t = &sym.t;
  let args: Vec<PactValue> = sym
    .inputs
    .args
    .iter()
    .map(|(_, v)| model.value(t, v))
    .collect::<Option<_>>()
    .ok_or("an argument without a value")?;
  if args
    .iter()
    .any(|a| matches!(a, PactValue::ModRef(m) if !stored.contains_key(&m.module)))
  {
    return Err("the counterexample calls a module no model knows, which replay does not build".to_owned());
  }
  let model_success = model.bool(t, case.facts.success).ok_or("success without a value")?;
  if model_success != case.expect_success {
    return Err("the model contradicts its own check".to_owned());
  }
  let (outcome, seeded) = run(case, &args, None)?;
  let rows = seeded.rows;
  let (signers, unscoped) = {
    let (mut ids, mut free) = (Vec::new(), Vec::new());
    for tx in 0..sym.inputs.tables.len().max(1) {
      let p = plan(stored, sym, model, tx, &args)?;
      ids.extend(p.signers);
      free.extend(p.unscoped);
    }
    ids.sort_unstable();
    ids.dedup();
    free.sort_unstable();
    free.dedup();
    (ids, free)
  };
  match (&outcome.result, model_success) {
    (Ok(_), true) | (Err(_), false) => {},
    (Ok(v), false) => return Err(format!("the VM succeeded with {v} where the model fails")),
    (Err(e), true) => return Err(format!("the VM failed where the model succeeds: {e}")),
  }
  if case.kind == CheckKind::Invariant {
    return invariant_broken(sym, &outcome);
  }
  let Some(prop) = case.prop else {
    return Ok(());
  };
  let mut enforced = Vec::new();
  if mentions(prop, &|o| matches!(o, Op::RowEnforced(..))) {
    for id in &signers {
      let (flipped, _) = run(case, &args, Some(*id))?;
      if flipped.result.is_err() {
        enforced.push(*id);
      }
    }
  }
  let observed = Observed {
    args,
    outcome,
    rows,
    enforced,
    signers: unscoped,
  };
  let holds = evaluate(case, prop, &observed)?;
  let wanted = case.kind != CheckKind::Property;
  if holds == wanted {
    Ok(())
  } else {
    Err(format!(
      "the property {} on the VM's run",
      if holds { "holds" } else { "fails" }
    ))
  }
}

/// The columns the code used of a row it read, as the evaluated path
/// says; `None` when it used the whole row.
fn columns_used(case: &Case<'_>, table: &str, key: &str) -> Option<Vec<Text>> {
  let (sym, model) = (case.sym, case.model);
  let mut out: Vec<Text> = Vec::new();
  for r in &sym.reads {
    if *r.table != *table
      || model.bool(&sym.t, r.guard) != Some(true)
      || model.string(&sym.t, r.key).as_deref() != Some(key)
    {
      continue;
    }
    out.extend(r.columns.as_ref()?.iter().cloned());
  }
  Some(out)
}

fn mentions(p: &Prop, f: &dyn Fn(&Op) -> bool) -> bool {
  let mut found = false;
  p.visit(&mut |n| found |= f(&n.op));
  found
}

/// Whether the run wrote a row that breaks an invariant of its table.
fn invariant_broken(sym: &Sym<'_>, outcome: &Outcome) -> Result<(), String> {
  let mut t = Terms::default();
  for (table, key, _, _) in &outcome.log.writes {
    let tk = table_key(table);
    let Some(invs) = sym.invariants.get(&tk) else { continue };
    let Some(Some(row)) = outcome.after.get(&tk).and_then(|r| r.get(key)) else {
      continue;
    };
    let mut cols = BTreeMap::new();
    for (k, v) in row.iter() {
      if let Some(v) = literal(&mut t, v) {
        cols.insert(k.0.clone(), v);
      }
    }
    for inv in invs {
      let holds = encode::invariant(&mut t, inv, &encode::Columns(&cols))?;
      if t.as_bool(holds) == Some(false) {
        return Ok(());
      }
    }
  }
  Err("no row the VM wrote breaks an invariant".to_owned())
}

fn literal(t: &mut Terms, v: &PactValue) -> Option<Val> {
  match v {
    PactValue::Guard(g) => {
      let f = t.declare("concrete_guard", vec![Sort::Str], Sort::Guard);
      let key = t.str(&format!("{g:?}"));
      Some(Val::of(&Ty::Guard, t.app(f, vec![key])))
    },
    other => Val::literal(t, other),
  }
}

/// The property on the VM's run, decided by the solver over a closed
/// formula.
fn evaluate(case: &Case<'_>, prop: &Prop, observed: &Observed) -> Result<bool, String> {
  let (facts, model, sym, solver) = (case.facts, case.model, case.sym, case.solver);
  let Observed {
    args,
    outcome,
    rows,
    enforced,
    signers,
  } = observed;
  let mut t = Terms::default();
  let args: Vec<Val> = args
    .iter()
    .map(|a| literal(&mut t, a))
    .collect::<Option<_>>()
    .ok_or("an argument the property cannot see")?;
  let result = match &outcome.result {
    Ok(v) => literal(&mut t, v),
    Err(_) => None,
  };
  let success = t.bool(outcome.result.is_ok());
  let (reads, writes) = effects(case, outcome, &mut t);
  let enforced_records = enforcements(model, rows, enforced, &mut t);
  let (initial, last) = tables(facts, rows, outcome, &mut t)?;
  let concrete = Facts {
    module_prefix: facts.module_prefix.clone(),
    args,
    result,
    success,
    governance: {
      let g = model.bool(&sym.t, facts.governance).unwrap_or(false);
      t.bool(g)
    },
    reads,
    writes,
    enforced: enforced_records,
    initial,
    last,
    table_types: facts.table_types.clone(),
  };
  let e = encode::property(&mut t, prop, &concrete)?;
  let constraints = keyset_outcomes(case, &e, signers, &mut t);
  decide(&mut t, e.holds, &constraints, solver)
}

/// The run's reads and writes as the database properties see them.
fn effects(case: &Case<'_>, outcome: &Outcome, t: &mut Terms) -> (Vec<ReadRecord>, Vec<WriteRecord>) {
  let mut reads = Vec::new();
  for (table, key) in &outcome.log.reads {
    let k = t.str(key);
    let g = t.tru();
    reads.push(ReadRecord {
      table: table_key(table),
      key: k,
      guard: g,
      columns: columns_used(case, &table_key(table), key),
    });
  }
  let mut writes = Vec::new();
  for (table, key, before, row) in &outcome.log.writes {
    let k = t.str(key);
    let g = t.tru();
    let mut cells = Vec::new();
    for (c, v) in row.iter() {
      let Some(new) = literal(t, v).and_then(|v| v.term()) else {
        continue;
      };
      let prev = match before.as_ref().and_then(|b| b.get(&c.0)) {
        Some(old) => literal(t, old).and_then(|v| v.term()).unwrap_or(new),
        None => t.small(0),
      };
      cells.push((c.0.clone(), new, prev));
    }
    writes.push(WriteRecord {
      table: table_key(table),
      key: k,
      guard: g,
      cells,
    });
  }
  (reads, writes)
}

/// The cells whose guard the run could not do without, as enforcements.
fn enforcements(
  model: &Model,
  rows: &BTreeMap<Text, BTreeMap<Text, Object>>,
  enforced: &[usize],
  t: &mut Terms,
) -> Vec<EnforceRecord> {
  let mut out = Vec::new();
  for (table, rs) in rows {
    for (key, row) in rs {
      for (c, v) in row.iter() {
        if let PactValue::Guard(_) = v
          && enforced.iter().any(|id| model.keyset(*id).to_string() == v.to_string())
        {
          let k = t.str(key);
          let tru = t.tru();
          out.push(EnforceRecord {
            guard: tru,
            prov: vec![Provenance {
              table: table.clone(),
              column: c.0.clone(),
              key: k,
              cond: tru,
              clean: tru,
            }],
          });
        }
      }
    }
  }
  out
}

type States = BTreeMap<Text, TableState>;

/// The module's tables before and after the run, as literal arrays.
fn tables(
  facts: &Facts,
  rows: &BTreeMap<Text, BTreeMap<Text, Object>>,
  outcome: &Outcome,
  t: &mut Terms,
) -> Result<(States, States), String> {
  let mut initial = BTreeMap::new();
  let mut last = BTreeMap::new();
  for (table, types) in &facts.table_types {
    let before: Vec<(Text, Option<Object>)> = rows
      .get(table)
      .map(|r| r.iter().map(|(k, o)| (k.clone(), Some(o.clone()))).collect())
      .unwrap_or_default();
    let after: Vec<(Text, Option<Object>)> = outcome
      .after
      .get(table)
      .map(|r| r.iter().map(|(k, o)| (k.clone(), o.clone())).collect())
      .unwrap_or_default();
    initial.insert(table.clone(), state(t, types, before.into_iter())?);
    last.insert(table.clone(), state(t, types, after.into_iter())?);
  }
  Ok((initial, last))
}

/// Each `authorized-by` keyset passes exactly when replay signed for it.
fn keyset_outcomes(case: &Case<'_>, encoded: &encode::Encoded, signers: &[usize], terms: &mut Terms) -> Vec<TermId> {
  let (model, sym) = (case.model, case.sym);
  let keyset_f = terms.declare("keyset", vec![Sort::Str], Sort::Guard);
  let passes_f = terms.declare("passes", vec![Sort::Guard], Sort::Bool);
  let mut out = Vec::new();
  for (name, _) in &encoded.keysets {
    let n = model
      .string(&sym.t, *name)
      .or_else(|| terms.as_str(*name).map(str::to_owned));
    let registered = sym
      .inputs
      .keysets
      .iter()
      .find(|k| k.0 == 0 && model.string(&sym.t, k.1) == n);
    let passes = registered
      .and_then(|k| model.guard(&sym.t, k.3))
      .is_some_and(|id| signers.contains(&id));
    let g = terms.app(keyset_f, vec![*name]);
    let p = terms.app(passes_f, vec![g]);
    let v = terms.bool(passes);
    out.push(terms.eq(p, v));
  }
  out
}

/// Whether a closed formula holds, by asking the solver both ways.
fn decide(t: &mut Terms, holds: TermId, constraints: &[TermId], solver: &SolverConfig) -> Result<bool, String> {
  if let Some(b) = t.as_bool(holds)
    && constraints.is_empty()
  {
    return Ok(b);
  }
  let mut s = Session::start(solver)?;
  for c in constraints {
    s.assert(t, *c);
  }
  s.push();
  s.assert(t, holds);
  let can_hold = s.check();
  s.pop();
  let not = t.not(holds);
  s.push();
  s.assert(t, not);
  let can_fail = s.check();
  s.pop();
  match (can_hold, can_fail) {
    (Answer::Sat, Answer::Unsat) => Ok(true),
    (Answer::Unsat, Answer::Sat) => Ok(false),
    (a, b) => Err(format!(
      "the property's value on the VM's run is not determined ({a:?}, {b:?})"
    )),
  }
}

/// A table as literal arrays: the given rows over an empty table.
fn state(
  t: &mut Terms,
  types: &BTreeMap<Text, Ty>,
  rows: impl Iterator<Item = (Text, Option<Object>)>,
) -> Result<TableState, String> {
  let fls = t.fls();
  let mut exists = t.const_array(Sort::Str, fls);
  let leaves = crate::sym::column_leaves(&types.clone().into_iter().collect::<Vec<_>>());
  let mut cols = BTreeMap::new();
  for (c, ty) in &leaves {
    let sort = crate::sym::value::sort_of(ty).ok_or("a column the encoding does not support")?;
    let default = default_of(t, &sort);
    cols.insert(c.clone(), t.const_array(Sort::Str, default));
  }
  for (key, row) in rows {
    let k = t.str(&key);
    let Some(row) = row else { continue };
    let tru = t.tru();
    exists = t.store(exists, k, tru);
    for (c, _) in &leaves {
      let Some(x) = at_path(&row, c).and_then(|v| literal(t, v)).and_then(|v| v.term()) else {
        continue;
      };
      let arr = cols[c];
      cols.insert(c.clone(), t.store(arr, k, x));
    }
  }
  Ok(TableState { cols, exists })
}

fn default_of(terms: &mut Terms, sort: &Sort) -> TermId {
  match sort {
    Sort::Bool => terms.fls(),
    Sort::Int => terms.small(0),
    Sort::Field(p) => terms.ff(kda_pact_num::Integer::ZERO, p.clone()),
    Sort::Str => terms.str(""),
    Sort::Guard => {
      let f = terms.declare("concrete_guard", vec![Sort::Str], Sort::Guard);
      let e = terms.str("");
      terms.app(f, vec![e])
    },
    Sort::Seq(e) => terms.empty_seq((**e).clone()),
    Sort::Array(k, v) => {
      let d = default_of(terms, v);
      terms.const_array((**k).clone(), d)
    },
    Sort::Rec(fields) => {
      let parts: Vec<TermId> = fields.iter().map(|(_, f)| default_of(terms, f)).collect();
      terms.mk(sort.clone(), parts)
    },
    Sort::Fun(..) => unreachable!("no column holds a function"),
  }
}
