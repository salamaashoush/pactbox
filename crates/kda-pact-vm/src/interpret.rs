//! Top-level forms and transactions: lowering through the machine's
//! environment, module installation with governance, and the exec and
//! continuation entry points.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{DefPactExec, DefRef, DefView, StoredModule, TxId, TxLog};
use kda_pact_ir::def::DefKind;
use kda_pact_ir::{
  Body, CapMeta, ConstValue, Def, Expr, Governance, IfDef, Interface, LowerEnv, LowerError, Module, ModuleData,
  NameKind, SourceName, SourceText, Span, Step, TopLevel,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, Parse, parse};
use kda_pact_value::{FullyQualifiedName, Guard, Hash, ModuleHash, ModuleName, NamespaceName, PactValue, Text};

use crate::caps::{After, Pop};
use crate::compile::Code;
use crate::env::{Flag, NamespacePolicy};
use crate::error::{ErrorKind, EvalError, Invariant, PactError, Result};
use crate::gas::{GasArgs, HashOp, ModuleOp};
use crate::machine::{Env, Machine};
use crate::state::{CapSlot, DefPactStep, PactEvent, QualCap, State};
use crate::value::{Args, Ctx, Purity, Value};

/// What a top-level form evaluated to.
#[derive(Clone, Debug)]
pub enum CompileValue {
  LoadedModule(ModuleName, ModuleHash),
  LoadedInterface(ModuleName, ModuleHash),
  LoadedImports(ModuleName),
  Value(PactValue),
  /// A REPL script's top-level `defun` or `defconst`.
  ReplDefinition(DefKind, Text),
}

impl CompileValue {
  /// The value a transaction result reports.
  #[must_use]
  pub fn to_pact_value(&self) -> PactValue {
    let hash = |h: &ModuleHash| kda_pact_crypto::encode_base64url(&h.0.0);
    match self {
      Self::Value(v) => v.clone(),
      Self::LoadedModule(m, h) => PactValue::String(format!("Loaded module {m}, hash {}", hash(h)).into()),
      Self::LoadedInterface(m, h) => PactValue::String(format!("Loaded interface {m}, hash {}", hash(h)).into()),
      Self::LoadedImports(m) => PactValue::String(format!("Loaded imports from {m}").into()),
      Self::ReplDefinition(DefKind::Defun, n) => PactValue::String(format!("Loaded repl defun {n}").into()),
      Self::ReplDefinition(_, n) => PactValue::String(format!("Loaded repl defconst {n}").into()),
    }
  }
}

/// The outcome of a transaction.
#[derive(Debug)]
pub struct TxResult {
  pub result: std::result::Result<Vec<CompileValue>, Box<PactError>>,
  /// In emission order.
  pub events: Vec<PactEvent>,
  /// The committed writes in write order, which Chainweb concatenates
  /// across the buy-gas, payload and redeem transactions before hashing;
  /// empty when the transaction failed.
  pub logs: Vec<TxLog>,
  /// Whole gas, rounded up.
  pub gas: u64,
  /// The defpact state the transaction left, for a continuation.
  pub continuation: Option<DefPactExec>,
  pub tx_id: Option<TxId>,
}

impl TxResult {
  /// The command result's `logs`: the hash of the transaction's logs when
  /// it succeeded, none when it failed.
  #[must_use]
  pub fn logs_hash(&self) -> Option<kda_pact_crypto::PactHash> {
    self.result.is_ok().then(|| kda_pact_db::hash_tx_logs(&self.logs))
  }
}

impl From<LowerError> for Box<PactError> {
  fn from(e: LowerError) -> Self {
    let span = e.span.clone();
    Box::new(PactError::new(ErrorKind::Lower(e), Vec::new(), span))
  }
}

impl LowerEnv for Machine {
  type Error = Box<PactError>;

  fn flags(&self) -> kda_pact_ir::Flags {
    kda_pact_ir::Flags {
      disable_pact51: self.flag(Flag::DisablePact51),
      disable_pact53: self.flag(Flag::DisablePact53),
    }
  }

  fn namespace(&self) -> Option<NamespaceName> {
    self.state.loaded.namespace.as_ref().map(|n| n.name.clone())
  }

  fn tx_hash(&self) -> Hash {
    self.env.hash.clone()
  }

  fn host_native(&self, name: &str) -> Option<kda_pact_ir::HostNativeId> {
    self.host.as_ref().and_then(|h| h.lookup(name))
  }

  fn host_apply(&self, native: kda_pact_ir::HostNativeId, argc: usize) -> Option<kda_pact_ir::HostApply> {
    self.host.as_ref().and_then(|h| h.host_apply(native, argc))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>> {
    Ok(Machine::lookup_module_data(self, span, name)?.map(|m| m.module.clone()))
  }

  fn lookup_module(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>> {
    if let Some(m) = self.state.loaded.modules.get(name) {
      return Ok(Some(m.module.clone()));
    }
    let Some(m) = self.read_stored_module(span, name)? else {
      return Ok(None);
    };
    if let ModuleData::Module(_) = m.module {
      self.merge_loaded(&m);
    }
    Ok(Some(m.module.clone()))
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.state.loaded.top_level.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.state.loaded.top_level.insert(name, (fqn, kind));
  }

  /// `MOpDesugarModule` over the lowered module, locations erased.
  fn module_lowered(&mut self, module: &Module) -> Result<()> {
    let size = self.code_size(&module.span, 0, |s| s.module(module))?;
    self.charge(&module.span, GasArgs::ModuleOp(ModuleOp::Desugar(size)))
  }

  fn interface_lowered(&mut self, interface: &Interface) -> Result<()> {
    let size = self.code_size(&interface.span, 0, |s| s.interface(interface))?;
    self.charge(&interface.span, GasArgs::ModuleOp(ModuleOp::Desugar(size)))
  }
}

impl Machine {
  /// The state a transaction starts from; the database is untouched.
  pub fn reset_state(&mut self) {
    self.state = State::default();
    self.lambda_depth = 0;
    self.code.prune();
  }

  /// Parses and runs `code` as one transaction, as Chainweb's exec does:
  /// every top-level form in order, committed together or not at all.
  pub fn exec(&mut self, code: &str) -> TxResult {
    self.exec_parsed(code, &parse(code, Entry::Program))
  }

  /// [`exec`](Self::exec) of code already parsed as a program, as a
  /// command's verification parses it.
  pub fn exec_parsed(&mut self, code: &str, parsed: &Parse) -> TxResult {
    self.reset_state();
    if let Err(e) = self.start_gas() {
      return self.finish(Err(e), Vec::new(), None);
    }
    self.in_tx(|m| m.run_parsed(&SourceName::default(), code, parsed))
  }

  /// [`exec`](Self::exec) with `granted` in force for the whole
  /// transaction, as Chainweb runs its genesis transactions.
  pub fn exec_granted(&mut self, code: &str, granted: impl IntoIterator<Item = QualCap>) -> TxResult {
    self.reset_state();
    if let Err(e) = self.start_gas() {
      return self.finish(Err(e), Vec::new(), None);
    }
    self.state.caps.slots.extend(granted.into_iter().map(|cap| CapSlot {
      cap,
      composed: Vec::new(),
    }));
    let parsed = parse(code, Entry::Program);
    self.in_tx(|m| m.run_parsed(&SourceName::default(), code, &parsed))
  }

  /// Runs `code`, an expression, as one transaction inside the scope of
  /// the capability `cap`, which is acquired as `with-capability` would
  /// acquire it from within its module, with `granted` in force: Pact's
  /// `evalWithinCap`, how Chainweb buys gas through a gas station's
  /// `GAS_PAYER` capability. The result holds no values.
  pub fn exec_within_cap(&mut self, code: &str, cap: &QualCap, granted: impl IntoIterator<Item = QualCap>) -> TxResult {
    self.reset_state();
    if let Err(e) = self.start_gas() {
      return self.finish(Err(e), Vec::new(), None);
    }
    self.state.caps.slots.extend(granted.into_iter().map(|cap| CapSlot {
      cap,
      composed: Vec::new(),
    }));
    let parsed = parse(code, Entry::Program);
    self.in_tx(|m| {
      let name = SourceName::default();
      let lines = LineIndex::new(code);
      let source = SourceText {
        name: &name,
        text: code,
        lines: &lines,
      };
      if let Some(e) = parsed.consensus_error() {
        let at = e.offset(&parsed.tokens).unwrap_or(0);
        return Err(Box::new(PactError::new(
          ErrorKind::Syntax(e.message(code, &parsed.tokens).into()),
          Vec::new(),
          source.span(at, at),
        )));
      }
      for item in SourceFile::new(code, &parsed).items() {
        let lowered = kda_pact_ir::lower_with(
          item,
          source,
          m,
          kda_pact_ir::LowerOptions {
            allow_recursion: m.env.allow_recursion,
            ..kda_pact_ir::LowerOptions::default()
          },
        )?;
        let TopLevel::Term(body) = lowered.top_level else {
          return m.fail(&Span::default(), EvalError::Unhandled("expected an expression".into()));
        };
        let span = body.span(body.root()).clone();
        let (_, fqn) = m.module_member(&span, &cap.name)?;
        let token = kda_pact_value::CapToken {
          name: fqn,
          args: cap.args.clone(),
        };
        m.eval_top_within(&body, &token)?;
      }
      Ok(Vec::new())
    })
  }

  /// Runs the continuation step `step`, from the stored state or, given a
  /// cross-chain `proof`, from the state the SPV support verifies it
  /// proves. Without SPV support a proof fails, as in the reference's
  /// server.
  pub fn continue_pact(&mut self, step: DefPactStep, proof: Option<&str>) -> TxResult {
    self.reset_state();
    if let Err(e) = self.start_gas() {
      return self.finish(Err(e), Vec::new(), None);
    }
    self.env.defpact_step = Some(step);
    let cross_chain = match proof {
      None => None,
      Some(proof) => {
        let verified = match &self.spv {
          Some(spv) => spv.verify_continuation(proof),
          None => Err("Cross-chain continuations not supported".into()),
        };
        match verified {
          Ok(exec) => Some(exec),
          Err(e) => {
            let e = Box::new(PactError::new(
              ErrorKind::Eval(EvalError::Continuation(e)),
              Vec::new(),
              Span::default(),
            ));
            return self.finish(Err(e), Vec::new(), None);
          },
        }
      },
    };
    self.in_tx(|m| {
      let v = m.resume_pact(&Span::default(), cross_chain)?;
      Ok(vec![CompileValue::Value(v)])
    })
  }

  fn in_tx(&mut self, run: impl FnOnce(&mut Self) -> Result<Vec<CompileValue>>) -> TxResult {
    let tx_id = match self.db.begin_tx(self.env.mode) {
      Ok(id) => id,
      Err(e) => return self.finish(Err(self.error(&Span::default(), EvalError::from(e))), Vec::new(), None),
    };
    match run(self) {
      Ok(values) => match self.db.commit_tx() {
        Ok(logs) => self.finish(Ok(values), logs, tx_id),
        Err(e) => {
          let e = self.error(&Span::default(), EvalError::from(e));
          self.finish(Err(e), Vec::new(), None)
        },
      },
      Err(e) => {
        let _ = self.db.rollback_tx();
        self.finish(Err(e), Vec::new(), None)
      },
    }
  }

  /// Starts a transaction's meter at what the environment says was spent
  /// before it began, failing as any charge past the limit does.
  fn start_gas(&mut self) -> Result<()> {
    self.gas.used = 0;
    let charged = self.env.gas_charged;
    if charged == 0 {
      return Ok(());
    }
    match self.gas.charge(charged) {
      Ok(()) => Ok(()),
      Err(e) => self.fail(
        &Span::default(),
        EvalError::GasExceeded {
          limit: crate::gas::to_gas(e.limit),
          used: crate::gas::to_gas(e.used),
        },
      ),
    }
  }

  fn finish(
    &mut self,
    result: std::result::Result<Vec<CompileValue>, Box<PactError>>,
    logs: Vec<TxLog>,
    tx_id: Option<TxId>,
  ) -> TxResult {
    TxResult {
      result,
      events: std::mem::take(&mut self.state.events),
      logs,
      gas: crate::gas::to_gas(self.gas.used),
      continuation: self.state.defpact.clone(),
      tx_id,
    }
  }

  /// Parses a program and runs each of its top-level forms. Transaction
  /// code has no source name.
  ///
  /// # Errors
  ///
  /// The first syntax, lowering or evaluation error.
  pub fn run_program(&mut self, code: &str) -> Result<Vec<CompileValue>> {
    self.run_source(&SourceName::default(), code, Entry::Program)
  }

  /// Parses `code` with `entry` and runs each top-level form against the
  /// current state, without any transaction boundary; spans name `name`.
  ///
  /// # Errors
  ///
  /// The first syntax, lowering or evaluation error; forms before it have
  /// run.
  pub fn run_source(&mut self, name: &SourceName, code: &str, entry: Entry) -> Result<Vec<CompileValue>> {
    self.run_parsed(name, code, &parse(code, entry))
  }

  fn run_parsed(&mut self, name: &SourceName, code: &str, parsed: &Parse) -> Result<Vec<CompileValue>> {
    let lines = LineIndex::new(code);
    let source = SourceText {
      name,
      text: code,
      lines: &lines,
    };
    if let Some(e) = parsed.consensus_error() {
      let at = e.offset(&parsed.tokens).unwrap_or(0);
      return Err(Box::new(PactError::new(
        ErrorKind::Syntax(e.message(code, &parsed.tokens).into()),
        Vec::new(),
        source.span(at, at),
      )));
    }
    let mut out = Vec::new();
    for item in SourceFile::new(code, parsed).items() {
      out.push(self.run_item(item, source)?);
    }
    Ok(out)
  }

  /// Lowers and runs one top-level form: module governance first, then
  /// lowering, then evaluation or installation. A module's or interface's
  /// source is stored as the form's text.
  ///
  /// # Errors
  ///
  /// The governance, lowering or evaluation error.
  pub fn run_item(&mut self, item: Item<'_>, source: SourceText<'_>) -> Result<CompileValue> {
    self.run_item_with(
      item,
      source,
      kda_pact_ir::LowerOptions {
        allow_recursion: self.env.allow_recursion,
        ..kda_pact_ir::LowerOptions::default()
      },
    )
  }

  /// Lowers and runs one top-level form under explicit [`kda_pact_ir::LowerOptions`].
  ///
  /// # Errors
  ///
  /// The governance, lowering or evaluation error.
  pub fn run_item_with(
    &mut self,
    item: Item<'_>,
    source: SourceText<'_>,
    lower_options: kda_pact_ir::LowerOptions,
  ) -> Result<CompileValue> {
    let (lowered, code) = self.lower_item(item, source, lower_options)?;
    self.run_top_level(lowered.top_level, &lowered.deps, code)
  }

  /// [`Self::run_item_with`] up to evaluation: module governance, then
  /// lowering. Returns the lowered form and the text a module or interface
  /// stores, for [`Self::run_top_level`].
  ///
  /// # Errors
  ///
  /// The governance or lowering error.
  pub fn lower_item<'a>(
    &mut self,
    item: Item<'a>,
    source: SourceText<'_>,
    lower_options: kda_pact_ir::LowerOptions,
  ) -> Result<(kda_pact_ir::Lowered, &'a str)> {
    let code = match item {
      Item::Module(m) => {
        let r = m.0.byte_range();
        let raw = m.name().map_or_else(Text::default, |t| Text::from(t.text()));
        self.module_governance(&source.span(r.start, r.end), raw, false)?;
        m.0.text()
      },
      Item::Interface(i) => {
        let r = i.0.byte_range();
        let raw = i.name().map_or_else(Text::default, |t| Text::from(t.text()));
        self.module_governance(&source.span(r.start, r.end), raw, true)?;
        i.0.text()
      },
      _ => "",
    };
    let effective = kda_pact_ir::LowerOptions {
      allow_recursion: lower_options.allow_recursion || self.env.allow_recursion,
      ..lower_options
    };
    let lowered = kda_pact_ir::lower_with(item, source, self, effective)?;
    Ok((lowered, code))
  }

  fn mangle(&self, name: Text) -> ModuleName {
    ModuleName::new(name, self.state.loaded.namespace.as_ref().map(|n| n.name.clone()))
  }

  /// `evalModuleGovernance`: before lowering, an upgrade must satisfy the
  /// existing module's governance, and a new module or interface the
  /// namespace's.
  fn module_governance(&mut self, span: &Span, raw: Text, interface: bool) -> Result<()> {
    let name = self.mangle(raw);
    if interface {
      return match Machine::lookup_module_data(self, span, &name)? {
        None => self.enforce_namespace_install(span),
        Some(_) => self.fail(span, EvalError::CannotUpgradeInterface(name)),
      };
    }
    let saved = self.state.loaded.clone();
    let Some(target) = self.lookup_module(span, &name)? else {
      return self.enforce_namespace_install(span);
    };
    let ctx = self.top_ctx(Purity::Impure);
    match &target.governance {
      Governance::KeySet(ksn) => {
        let rendered = name.to_string();
        let ksn = PactValue::String(ksn.to_string().into());
        self.with_magic_cap(span, "MODULE_KEYSET", &rendered, |m| {
          // The reference evaluates `(enforce-guard (keyset-ref-guard
          // ksn))` built at the module's span, five terms coverage counts.
          if let Some(c) = &m.coverage {
            for _ in 0..5 {
              c.expr(span);
            }
          }
          let g = m.call_native_value(
            span,
            kda_pact_ir::Builtin::KeysetRefGuard,
            Args::from_iter([Value::Pact(ksn)]),
          )?;
          m.call_native_value(span, kda_pact_ir::Builtin::EnforceGuard, Args::from_iter([g]))?;
          Ok(())
        })?;
      },
      Governance::Capability(fqn) => {
        if !self.state.caps.module_admin.contains(&name) {
          let qn = crate::machine::qualified(fqn);
          let (_, cap_fqn) = self.module_member(span, &qn)?;
          let token = kda_pact_value::CapToken {
            name: cap_fqn,
            args: Vec::new(),
          };
          self.eval_cap(
            span,
            &ctx,
            &token,
            Pop::Invoke,
            true,
            After::Value(Value::Pact(PactValue::Unit)),
          )?;
          self.state.caps.module_admin.insert(name.clone());
        }
      },
    }
    self.state.loaded = saved;
    Ok(())
  }

  fn call_native_value(&mut self, span: &Span, b: kda_pact_ir::Builtin, args: Args) -> Result<Value> {
    let ctx = self.top_ctx(Purity::Impure);
    self.call_native(&crate::value::NativeFn::Core(b), args, &ctx, span)
  }

  /// `enforceNamespaceInstall`: the namespace's user guard, or the policy's
  /// verdict on the root namespace.
  fn enforce_namespace_install(&mut self, span: &Span) -> Result<()> {
    match self.state.loaded.namespace.clone() {
      Some(ns) => {
        let ctx = self.top_ctx(Purity::Impure);
        self.with_magic_cap(span, "NAMESPACE", &ns.name.0, |m| m.enforce_guard(span, &ctx, &ns.user))
      },
      None => match &self.env.namespace_policy {
        NamespacePolicy::Simple | NamespacePolicy::Smart { allow_root: true, .. } => Ok(()),
        NamespacePolicy::Smart { allow_root: false, .. } => self.fail(span, EvalError::RootNamespaceInstall),
      },
    }
  }

  pub(crate) fn top_ctx(&self, purity: Purity) -> Rc<Ctx> {
    Ctx::top(purity, self.env.defpact_step.clone().map(Rc::new))
  }

  /// `eval`: a top-level term in a fresh environment of the given purity.
  pub(crate) fn eval_top(&mut self, body: &Body, purity: Purity) -> Result<PactValue> {
    let root = body.root();
    let span = body.span(root).clone();
    let code = Rc::new(Code::compile(body, root, 0));
    let base = self.push_frame_slots(&code.entry, [], &[]);
    let env = Env {
      base,
      ctx: self.top_ctx(purity),
    };
    let r = self.eval(&code, code.entry.body, &env);
    self.slots.truncate(base);
    match r? {
      Value::Pact(p) => Ok(p),
      Value::Closure(_) => self.fail(
        &span,
        EvalError::Unhandled("Evaluation did not reduce to a value".into()),
      ),
    }
  }

  /// [`eval_top`](Self::eval_top) of an impure term inside the scope of
  /// `token`.
  fn eval_top_within(&mut self, body: &Body, token: &kda_pact_value::CapToken) -> Result<PactValue> {
    let root = body.root();
    let span = body.span(root).clone();
    let code = Rc::new(Code::compile(body, root, 0));
    let base = self.push_frame_slots(&code.entry, [], &[]);
    let env = Env {
      base,
      ctx: self.top_ctx(Purity::Impure),
    };
    let r = self.eval_cap(
      &span,
      &env.ctx,
      token,
      Pop::Invoke,
      true,
      After::Expr(&code, code.entry.body, &env),
    );
    self.slots.truncate(base);
    match r? {
      Value::Pact(p) => Ok(p),
      Value::Closure(_) => self.fail(
        &span,
        EvalError::Unhandled("Evaluation did not reduce to a value".into()),
      ),
    }
  }

  /// Runs a lowered top-level form; `code` is its source, which a module
  /// or interface stores beside itself.
  ///
  /// # Errors
  ///
  /// The evaluation or installation error.
  pub fn run_top_level(&mut self, tl: TopLevel, deps: &BTreeSet<ModuleName>, code: &str) -> Result<CompileValue> {
    match tl {
      TopLevel::Term(body) => Ok(CompileValue::Value(self.eval_top(&body, Purity::Impure)?)),
      TopLevel::Use(import) => Ok(CompileValue::LoadedImports(import.module)),
      TopLevel::Module(m) => self.install_module(m, deps, code),
      TopLevel::Interface(i) => self.install_interface(i, deps, code),
      TopLevel::ReplDefun(d) => {
        let name = d.spec.name.clone();
        self.bind_repl(Def::Defun(d), DefKind::Defun);
        Ok(CompileValue::ReplDefinition(DefKind::Defun, name))
      },
      TopLevel::ReplDefConst(mut c) => {
        if let ConstValue::Term(body) = &c.value {
          let v = self.eval_top(body, Purity::SysOnly)?;
          if let Some(ty) = &c.spec.ty {
            self.typecheck(&c.span, &v, ty)?;
          }
          c.value = ConstValue::Value(v);
        }
        let name = c.spec.name.clone();
        self.bind_repl(Def::Const(c), DefKind::Const);
        Ok(CompileValue::ReplDefinition(DefKind::Const, name))
      },
    }
  }

  fn bind_repl(&mut self, def: Def, kind: DefKind) {
    let (module, hash) = kda_pact_ir::lower::repl_module();
    let name = Text::from(def.name());
    let fqn = FullyQualifiedName {
      module,
      name: name.clone(),
      hash,
    };
    self.state.loaded.defs.insert(fqn.clone(), DefRef::Owned(Arc::new(def)));
    self.state.loaded.top_level.insert(name, (fqn, kind));
  }

  /// `evalModuleDefConsts`: each constant evaluated in a system-only
  /// environment, in definition order, seeing the definitions before it.
  fn eval_module_consts(&mut self, m: &mut Module) -> Result<()> {
    let saved = self.state.loaded.clone();
    for def in &mut m.defs {
      if let Def::Const(c) = def
        && let ConstValue::Term(body) = &c.value
      {
        let v = self.eval_top(body, Purity::SysOnly)?;
        if let Some(ty) = &c.spec.ty {
          self.typecheck(&c.span, &v, ty)?;
        }
        c.value = ConstValue::Value(v);
      }
      let fqn = FullyQualifiedName {
        module: m.name.clone(),
        name: def.name().into(),
        hash: m.hash.clone(),
      };
      self.state.loaded.defs.insert(fqn, DefRef::Owned(Arc::new(def.clone())));
    }
    self.state.loaded = saved;
    Ok(())
  }

  /// The interface version: a constant is recorded unevaluated for the
  /// constants after it, as the reference does.
  fn eval_interface_consts(&mut self, i: &mut Interface) -> Result<()> {
    let saved = self.state.loaded.clone();
    for def in &mut i.defs {
      if let IfDef::Const(c) = def
        && let ConstValue::Term(body) = &c.value
      {
        let fqn = FullyQualifiedName {
          module: i.name.clone(),
          name: c.spec.name.clone(),
          hash: i.hash.clone(),
        };
        let unevaluated = DefRef::Owned(Arc::new(Def::Const(c.clone())));
        let v = self.eval_top(body, Purity::SysOnly)?;
        self.state.loaded.defs.insert(fqn, unevaluated);
        c.value = ConstValue::Value(v);
      }
    }
    self.state.loaded = saved;
    Ok(())
  }

  fn install_module(&mut self, mut m: Module, deps: &BTreeSet<ModuleName>, code: &str) -> Result<CompileValue> {
    let span = m.span.clone();
    self.eval_module_consts(&mut m)?;
    let size = self.code_size(&span, 0, |s| s.module(&m))?;
    self.charge(&span, GasArgs::Hash(HashOp::Blake(size)))?;
    kda_pact_ir::hash::hash_module(&mut m);
    if let Some(c) = &self.coverage {
      c.module(&m);
    }
    if let Governance::KeySet(ksn) = &m.governance {
      let ctx = self.top_ctx(Purity::Impure);
      let ksn = ksn.clone();
      self.with_magic_cap(&span, "MODULE_KEYSET", &m.name.to_string(), |mm| {
        mm.enforce_guard(&span, &ctx, &Guard::KeySetRef(ksn))
      })?;
    }
    let module = Arc::new(m);
    let own: Vec<(FullyQualifiedName, DefRef, DefKind)> = (0..module.defs.len())
      .map(|i| {
        let fqn = FullyQualifiedName {
          module: module.name.clone(),
          name: module.defs[i].name().into(),
          hash: module.hash.clone(),
        };
        (fqn, DefRef::Module(module.clone(), i), module.defs[i].kind())
      })
      .collect();
    for (fqn, d, _) in &own {
      self.state.loaded.defs.insert(fqn.clone(), d.clone());
    }
    let deps = self.transitive_deps(&span, &own, deps)?;
    let stored = Arc::new(StoredModule {
      module: ModuleData::Module(module.clone()),
      deps,
    });
    self.write_module(&span, &stored)?;
    self.write_module_source(&span, &stored, code)?;
    for (fqn, _, kind) in own {
      self.state.loaded.top_level.insert(fqn.name.clone(), (fqn, kind));
    }
    self.state.loaded.modules.insert(module.name.clone(), stored);
    self.state.caps.module_admin.insert(module.name.clone());
    Ok(CompileValue::LoadedModule(module.name.clone(), module.hash.clone()))
  }

  fn install_interface(&mut self, mut i: Interface, deps: &BTreeSet<ModuleName>, code: &str) -> Result<CompileValue> {
    let span = i.span.clone();
    let before = self.state.loaded.defs.clone();
    self.eval_interface_consts(&mut i)?;
    let size = self.code_size(&span, 0, |s| s.interface(&i))?;
    self.charge(&span, GasArgs::Hash(HashOp::Blake(size)))?;
    kda_pact_ir::hash::hash_interface(&mut i);
    let dep_defs = before
      .iter()
      .filter(|(k, _)| deps.contains(&k.module))
      .map(|(k, v)| (k.clone(), v.clone()))
      .collect();
    let iface = Arc::new(i);
    let stored = Arc::new(StoredModule {
      module: ModuleData::Interface(iface.clone()),
      deps: dep_defs,
    });
    self.write_module(&span, &stored)?;
    self.write_module_source(&span, &stored, code)?;
    for (n, d) in stored.own_defs() {
      let kind = match d.view() {
        DefView::Schema(s) => DefKind::Schema(s.schema.clone()),
        _ => DefKind::Const,
      };
      let fqn = FullyQualifiedName {
        module: iface.name.clone(),
        name: n.clone(),
        hash: iface.hash.clone(),
      };
      self.state.loaded.defs.insert(fqn.clone(), d);
      self.state.loaded.top_level.insert(n, (fqn, kind));
    }
    self.state.loaded.modules.insert(iface.name.clone(), stored);
    Ok(CompileValue::LoadedInterface(iface.name.clone(), iface.hash.clone()))
  }

  /// `sizeOf` over definitions, with `info` bytes per location (0 where the
  /// reference erases locations).
  fn code_size(
    &mut self,
    span: &Span,
    info: u64,
    f: impl FnOnce(&mut crate::sizeof::Sizer) -> std::result::Result<(), crate::sizeof::LimitReached>,
  ) -> Result<u64> {
    let builtin = self.env.code_sizes.builtin_bytes();
    self.size_of_with(span, info, builtin, f)
  }

  /// Charges for and writes a module or interface with its dependencies.
  pub(crate) fn write_module(&mut self, span: &Span, stored: &Arc<StoredModule>) -> Result<()> {
    let info = self.env.code_sizes.info_bytes();
    let size = self.code_size(span, info, |s| s.stored_module(stored))?;
    self.charge(span, GasArgs::Write(size))?;
    match self.db.write_module(stored.name(), stored.clone()) {
      Ok(()) => Ok(()),
      Err(e) => self.fail(span, EvalError::from(e)),
    }
  }

  /// Writes a module's source under its name and hash, apart from the
  /// module, as the reference does since Pact 5.
  pub(crate) fn write_module_source(&mut self, span: &Span, stored: &StoredModule, code: &str) -> Result<()> {
    match self.db.write_module_source(stored.name(), stored.hash(), code.into()) {
      Ok(()) => Ok(()),
      Err(e) => self.fail(span, EvalError::from(e)),
    }
  }

  /// `getAllTransitiveDependencies`: every definition of another module
  /// the new module's code reaches, through the definitions it reaches,
  /// charged as the reference's set searches and tree walk.
  fn transitive_deps(
    &mut self,
    span: &Span,
    own: &[(FullyQualifiedName, DefRef, DefKind)],
    direct: &BTreeSet<ModuleName>,
  ) -> Result<BTreeMap<FullyQualifiedName, DefRef>> {
    let initial: BTreeSet<FullyQualifiedName> = own.iter().map(|(f, _, _)| f.clone()).collect();
    if self.flag(Flag::DisablePact51) {
      return Ok(
        self
          .state
          .loaded
          .defs
          .iter()
          .filter(|(k, _)| direct.contains(&k.module))
          .map(|(k, v)| (k.clone(), v.clone()))
          .collect(),
      );
    }
    let mut walk = DepWalk {
      deps: initial.clone(),
      work: initial.clone(),
      cost: 0,
      budget: self.gas.limit.map(|l| l.saturating_sub(self.gas.used)),
      stopped: false,
    };
    let mut unbound = None;
    while let Some(fqn) = walk.work.pop_first() {
      if walk.stopped {
        break;
      }
      let Some(def) = self.state.loaded.defs.get(&fqn).cloned() else {
        unbound = Some(fqn);
        break;
      };
      match def.view() {
        DefView::Defun(d) => walk.body(&d.body),
        DefView::Cap(c) => {
          if let CapMeta::Managed(kda_pact_ir::ManagedMeta::User { manager, .. }) = &c.meta {
            walk.check(manager);
          }
          walk.body(&c.body);
        },
        DefView::Pact(p) => {
          for s in &p.steps {
            match s {
              Step::Plain(b) => walk.body(b),
              Step::WithRollback(b, r) => {
                walk.body(b);
                walk.body(r);
              },
              Step::LegacyEntity { entity, body } => {
                walk.body(entity);
                walk.body(body);
              },
              Step::LegacyEntityWithRollback { entity, body, rollback } => {
                walk.body(entity);
                walk.body(body);
                walk.body(rollback);
              },
            }
          }
        },
        _ => {},
      }
    }
    let loaded = self.state.loaded.defs.len() as u64;
    let (walked, found) = (walk.cost, walk.deps.len() as u64);
    self.charge_with(span, || {
      let cost = walked.saturating_add(crate::gas::restrict_keys_cost(loaded, found));
      GasArgs::ModuleOp(ModuleOp::FindTransitiveDep(cost))
    })?;
    if let Some(fqn) = unbound {
      return Err(Box::new(PactError::new(
        ErrorKind::Eval(EvalError::Invariant(Invariant::UnboundFreeVariable(fqn))),
        Vec::new(),
        span.clone(),
      )));
    }
    Ok(
      walk
        .deps
        .difference(&initial)
        .filter_map(|f| self.state.loaded.defs.get(f).map(|d| (f.clone(), d.clone())))
        .collect(),
    )
  }
}

/// The reference's transitive-closure walk and the gas it accrues.
struct DepWalk {
  deps: BTreeSet<FullyQualifiedName>,
  work: BTreeSet<FullyQualifiedName>,
  cost: u64,
  /// The gas left when the walk started; it stops once it has spent more.
  budget: Option<u64>,
  stopped: bool,
}

impl DepWalk {
  const FQN_COMPARISON: u64 = 200;
  const TICK: u64 = 5;

  fn charge(&mut self, cost: u64) {
    if self.stopped {
      return;
    }
    self.cost = self.cost.saturating_add(cost);
    self.stopped = self.budget.is_some_and(|b| self.cost > b);
  }

  fn search(&mut self, size: usize) {
    if size > 0 {
      self.charge(crate::gas::ceil_ln(size as u64).saturating_mul(Self::FQN_COMPARISON));
    }
  }

  fn check(&mut self, fqn: &FullyQualifiedName) {
    if self.stopped {
      return;
    }
    self.search(self.deps.len());
    if !self.deps.contains(fqn) {
      self.search(self.deps.len());
      self.search(self.work.len());
      self.work.insert(fqn.clone());
      self.deps.insert(fqn.clone());
    }
  }

  fn body(&mut self, b: &Body) {
    self.expr(b, b.root());
  }

  /// Every node is ticked; a top-level name is checked. Children come
  /// before their parent, left to right.
  fn expr(&mut self, arena: &Body, id: kda_pact_ir::ExprId) {
    kda_pact_syntax::stack::grow(|| self.expr_inner(arena, id));
  }

  fn expr_inner(&mut self, arena: &Body, id: kda_pact_ir::ExprId) {
    use kda_pact_ir::Form;
    if self.stopped {
      return;
    }
    match arena.expr(id) {
      Expr::Lam { body, .. } | Expr::Nullary(body) => self.expr(arena, *body),
      Expr::Let { value, body, .. } => {
        self.expr(arena, *value);
        self.expr(arena, *body);
      },
      Expr::App { func, args } => {
        self.expr(arena, *func);
        for a in args {
          self.expr(arena, *a);
        }
      },
      Expr::Sequence(first, second) => {
        self.expr(arena, *first);
        self.expr(arena, *second);
      },
      Expr::Form(f) => match f {
        Form::And(first, second)
        | Form::Or(first, second)
        | Form::Enforce(first, second)
        | Form::WithCapability(first, second)
        | Form::EnforceOne(first, second)
        | Form::Try(first, second) => {
          self.expr(arena, *first);
          self.expr(arena, *second);
        },
        Form::If(first, second, third) => {
          self.expr(arena, *first);
          self.expr(arena, *second);
          self.expr(arena, *third);
        },
        Form::CreateUserGuard(first) | Form::Error(first) | Form::Pure(first) => self.expr(arena, *first),
      },
      Expr::List(items) => {
        for first in items {
          self.expr(arena, *first);
        }
      },
      Expr::Object(fields) => {
        for (_, first) in fields {
          self.expr(arena, *first);
        }
      },
      Expr::Var(_) | Expr::Builtin(_) | Expr::HostNative(_) | Expr::Const(_) | Expr::Value(_) => {},
    }
    self.charge(Self::TICK);
    if let Expr::Var(n) = arena.expr(id)
      && let NameKind::TopLevel(m, h) = &n.kind
    {
      self.check(&FullyQualifiedName {
        module: m.clone(),
        name: n.text.clone(),
        hash: h.clone(),
      });
    }
  }
}
