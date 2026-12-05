//! Capability acquisition, managed capabilities, events and module admin.

use std::rc::Rc;

use kda_pact_db::DefView;
use kda_pact_ir::{CapMeta, Governance, ManagedMeta, Span};
use kda_pact_value::{CapToken, ModuleName, PactValue, QualifiedName, Text};

use crate::compile::{Code, NodeId};
use crate::env::Flag;
use crate::error::{EvalError, Invariant, Result, UserError};
use crate::machine::{Env, Machine, qualified};
use crate::state::{CapSlot, FrameKind, Managed, ManagedCap, PactEvent, QualCap, StackFrame};
use crate::value::{Args, BodySel, Ctx, Value};

/// What happens to a capability's slot once its body is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pop {
  /// `with-capability`: the slot goes.
  Invoke,
  /// `compose-capability`: the slot folds into the composing capability's.
  Composed,
}

/// A defcap body ready to run: its frame, its code, and the capability context.
struct CapBody<'a> {
  frame: StackFrame,
  code: &'a Rc<Code>,
  ctx: Rc<Ctx>,
}

/// What runs with the capability granted.
pub(crate) enum After<'a> {
  Expr(&'a Rc<Code>, NodeId, &'a Env),
  /// The reference's constant term at the capability's span.
  Value(Value),
}

impl Machine {
  fn run_after(&mut self, span: &Span, after: After<'_>) -> Result<Value> {
    match after {
      After::Expr(code, id, env) => self.eval(code, id, env),
      After::Value(v) => {
        if let Some(c) = &self.coverage {
          c.expr(span);
        }
        Ok(v)
      },
    }
  }

  /// The module guard on capabilities and tables: the caller must be the
  /// module itself or hold its admin.
  pub(crate) fn guard_module_call(&self, span: &Span, module: &ModuleName) -> Result<()> {
    if self.calling_module().as_ref() == Some(module) || self.state.caps.module_admin.contains(module) {
      Ok(())
    } else {
      self.fail(span, EvalError::ModuleAdminNotAcquired(module.clone()))
    }
  }

  /// `evalCap`: grants `token` around `after`, running its defcap first
  /// unless it is already granted. With `normal` unset (as for the REPL's
  /// `test-capability`) no event is emitted, no manager runs, and an
  /// unmanaged capability stays granted.
  pub(crate) fn eval_cap(
    &mut self,
    span: &Span,
    ctx: &Rc<Ctx>,
    token: &CapToken,
    pop: Pop,
    normal: bool,
    after: After<'_>,
  ) -> Result<Value> {
    let qual = QualCap {
      name: qualified(&token.name),
      args: token.args.clone(),
    };
    if self.state.caps.is_managed_in_flight(&qual) {
      return self.fail(span, EvalError::RuntimeRecursionDetected(qual.name));
    }
    if self.state.caps.is_granted(&qual) {
      return self.run_after(span, after);
    }
    let def = self.defcap(span, &token.name)?;
    let DefView::Cap(cap) = def.view() else {
      return self.invariant(span, Invariant::ExpectedDefCap(token.name.clone()));
    };
    if token.args.len() != cap.args.len() {
      return self.invariant(
        span,
        Invariant::ArgLengthMismatch(token.name.clone(), token.args.len(), cap.args.len()),
      );
    }
    let code = self.def_code(span, &def, BodySel::Main)?;
    let body = CapBody {
      frame: StackFrame {
        name: token.name.clone(),
        args: token.args.clone(),
        kind: FrameKind::Defcap,
        span: span.clone(),
      },
      code: &code,
      ctx: ctx.with(|c| c.in_cap = true),
    };
    let event = normal.then(|| event_of(token));
    match &cap.meta {
      CapMeta::Unmanaged => {
        let saved_evaluating = self.state.caps.being_evaluated.clone();
        self.state.caps.being_evaluated.push(qual.clone());
        self.state.caps.slots.push(CapSlot {
          cap: qual,
          composed: Vec::new(),
        });
        let v = self.run_cap_body(span, body, token, true)?;
        self.state.caps.being_evaluated = saved_evaluating;
        if !normal {
          return Ok(Value::Pact(v));
        }
        self.finish_cap(span, pop, None, after)
      },
      CapMeta::Event => {
        let saved_evaluating = self.state.caps.being_evaluated.clone();
        self.state.caps.slots.push(CapSlot {
          cap: qual.clone(),
          composed: Vec::new(),
        });
        self.state.caps.being_evaluated.push(qual);
        self.run_cap_body(span, body, token, false)?;
        self.state.caps.being_evaluated = saved_evaluating;
        self.finish_cap(span, pop, Some(event_of(token)), after)
      },
      CapMeta::Managed(ManagedMeta::Auto) => {
        let saved_evaluating = self.state.caps.being_evaluated.clone();
        let i = self.auto_managed(span, token, &qual)?;
        let Managed::Auto { used } = &mut self.state.caps.managed[i].managed else {
          return self.invariant(
            span,
            Invariant::InvalidManagedCapKind("expected automanaged, received user managed"),
          );
        };
        if *used {
          return self.fail_user(span, UserError::OneShotCapAlreadyUsed);
        }
        *used = true;
        self.state.caps.slots.push(CapSlot {
          cap: qual.clone(),
          composed: Vec::new(),
        });
        self.state.caps.being_evaluated.push(qual);
        self.run_cap_body(span, body, token, false)?;
        self.state.caps.being_evaluated = saved_evaluating;
        self.finish_cap(span, pop, event, after)
      },
      CapMeta::Managed(ManagedMeta::User { index, .. }) => {
        let mcap = self.user_managed(span, token, &qual, *index as usize)?;
        let composed = self.run_user_managed(span, ctx, token, &mcap, body, normal)?;
        self.state.caps.slots.push(CapSlot { cap: qual, composed });
        self.finish_cap(span, pop, event, after)
      },
    }
  }

  /// Runs a user-managed capability's defcap body and then, for a normal
  /// acquisition, its manager; returns what the body composed.
  fn run_user_managed(
    &mut self,
    span: &Span,
    ctx: &Rc<Ctx>,
    token: &CapToken,
    mcap: &ManagedCap,
    body: CapBody<'_>,
    normal: bool,
  ) -> Result<Vec<QualCap>> {
    let saved_evaluating = self.state.caps.being_evaluated.clone();
    let Managed::Param { index: mi, .. } = &mcap.managed else {
      return self.invariant(
        span,
        Invariant::InvalidManagedCapKind("expected user managed, received automanaged"),
      );
    };
    let Some(requested) = token.args.get(*mi).cloned() else {
      return self.invariant(span, Invariant::InvalidManagedCapIndex(*mi, token.name.clone()));
    };
    // The slot holds the installed token while the defcap body runs so
    // `compose-capability` folds into it; it is popped before the manager
    // runs (preventing premature grants or re-entrancy) and pushed with the
    // requested token once the manager approves the deduction.
    self.state.caps.slots.push(CapSlot {
      cap: mcap.original.clone(),
      composed: Vec::new(),
    });
    self.state.caps.being_evaluated.push(mcap.original.clone());
    self.state.caps.in_flight_managed.push((mcap.cap.clone(), *mi));
    let body_res = self.run_cap_body(span, body, token, false);
    let Some(slot) = self.state.caps.slots.pop() else {
      self.state.caps.in_flight_managed.pop();
      self.state.caps.being_evaluated = saved_evaluating;
      return self.invariant(span, Invariant::EmptyCapStack);
    };
    if let Err(e) = body_res {
      self.state.caps.in_flight_managed.pop();
      self.state.caps.being_evaluated = saved_evaluating;
      return Err(e);
    }
    let mgr_res = if normal {
      self.run_manager(span, ctx, mcap, requested)
    } else {
      Ok(())
    };
    self.state.caps.in_flight_managed.pop();
    self.state.caps.being_evaluated = saved_evaluating;
    mgr_res?;
    Ok(slot.composed)
  }

  /// The installed one-shot capability, installing it from a signature
  /// scoped to exactly this token if needed.
  fn auto_managed(&mut self, span: &Span, token: &CapToken, qual: &QualCap) -> Result<usize> {
    if let Some(i) = self.state.caps.managed.iter().position(|m| m.cap == *qual) {
      return Ok(i);
    }
    if !self.signed_caps().any(|c| c == qual) {
      return self.fail(span, EvalError::CapNotInstalled(qual.clone()));
    }
    self.install_cap(span, token, false)
  }

  /// The installed capability matching the token without its managed
  /// argument, installing the signed token with the same other arguments
  /// if needed.
  fn user_managed(&mut self, span: &Span, token: &CapToken, qual: &QualCap, index: usize) -> Result<ManagedCap> {
    let filtered = QualCap {
      name: qual.name.clone(),
      args: without(&token.args, index),
    };
    if let Some(m) = self.state.caps.managed.iter().find(|m| m.cap == filtered) {
      return Ok(m.clone());
    }
    // The signatures' capabilities form one set ordered by value, which the
    // reference searches from its least element.
    let signed = self
      .signed_caps()
      .filter(|c| c.name == filtered.name && crate::compare::values_eq(&without(&c.args, index), &filtered.args))
      .min_by(|a, b| PactValue::total_cmp_list(&a.args, &b.args))
      .cloned();
    let Some(signed) = signed else {
      return self.fail(span, EvalError::CapNotInstalled(qual.clone()));
    };
    let installed = CapToken {
      name: token.name.clone(),
      args: signed.args,
    };
    let i = self.install_cap(span, &installed, false)?;
    Ok(self.state.caps.managed[i].clone())
  }

  /// Applies the manager to the installed and requested values; its result
  /// becomes the installed value.
  fn run_manager(&mut self, span: &Span, ctx: &Rc<Ctx>, mcap: &ManagedCap, requested: PactValue) -> Result<()> {
    let Managed::Param { manager, value, .. } = &mcap.managed else {
      return Ok(());
    };
    let manager_def = self.defun(span, manager)?;
    let result = self.call_defun(
      span,
      manager_def,
      manager.clone(),
      ctx,
      Args::from_iter([Value::Pact(value.clone()), Value::Pact(requested)]),
    )?;
    let updated = self.pact_value(span, result)?;
    if let Some(entry) = self.state.caps.managed.iter_mut().find(|m| m.cap == mcap.cap)
      && let Managed::Param { value: current, .. } = &mut entry.managed
    {
      *current = updated;
    }
    Ok(())
  }

  /// A defcap body under its frame, with the token's arguments as its
  /// parameters. Only unmanaged capabilities get the reentrancy narrowing
  /// of a function call.
  fn run_cap_body(&mut self, span: &Span, body: CapBody<'_>, token: &CapToken, unmanaged: bool) -> Result<PactValue> {
    let CapBody { frame, code, ctx } = body;
    let base = self.push_frame_slots(&code.entry, token.args.iter().cloned().map(Value::Pact), &[]);
    let env = Env { base, ctx };
    let r = if unmanaged {
      self.eval_in_frame(frame, None, code, code.entry.body, env, span)
    } else {
      self
        .push_frame(span, frame)
        .and_then(|()| self.eval(code, code.entry.body, &env))
        .and_then(|v| self.pop_frame(span, None, v))
    };
    self.slots.truncate(base);
    r
  }

  fn finish_cap(&mut self, span: &Span, pop: Pop, event: Option<PactEvent>, after: After<'_>) -> Result<Value> {
    if let Some(e) = event {
      self.emit_event_unchecked(span, e)?;
    }
    let v = self.run_after(span, after)?;
    match pop {
      Pop::Invoke => {
        self.state.caps.slots.pop();
      },
      Pop::Composed => {
        let Some(top) = self.state.caps.slots.pop() else {
          return self.invariant(span, Invariant::EmptyCapStack);
        };
        if let Some(below) = self.state.caps.slots.last_mut() {
          below.composed.push(top.cap);
          below.composed.extend(top.composed);
        }
      },
    }
    Ok(v)
  }

  /// Every capability any signer scoped a signature to, signers in key
  /// order.
  fn signed_caps(&self) -> impl Iterator<Item = &QualCap> {
    self.env.signers.values().flatten()
  }

  /// `installCap`: records a managed capability; returns its index.
  pub(crate) fn install_cap(&mut self, span: &Span, token: &CapToken, autonomous: bool) -> Result<usize> {
    let def = self.defcap(span, &token.name)?;
    let DefView::Cap(cap) = def.view() else {
      return self.invariant(span, Invariant::ExpectedDefCap(token.name.clone()));
    };
    let qual = QualCap {
      name: qualified(&token.name),
      args: token.args.clone(),
    };
    let mcap = match &cap.meta {
      CapMeta::Managed(ManagedMeta::User { index, manager, .. }) => {
        let index = *index as usize;
        let Some(value) = token.args.get(index).cloned() else {
          return self.invariant(span, Invariant::InvalidManagedCapIndex(index, token.name.clone()));
        };
        ManagedCap {
          cap: QualCap {
            name: qual.name.clone(),
            args: without(&token.args, index),
          },
          original: qual.clone(),
          managed: Managed::Param {
            manager: manager.clone(),
            value,
            index,
          },
        }
      },
      CapMeta::Managed(ManagedMeta::Auto) => ManagedCap {
        cap: qual.clone(),
        original: qual.clone(),
        managed: Managed::Auto { used: false },
      },
      CapMeta::Event | CapMeta::Unmanaged => {
        return self.fail(span, EvalError::InvalidManagedCap(token.name.clone()));
      },
    };
    if self.state.caps.managed.iter().any(|m| m.cap == mcap.cap) {
      return self.fail(span, EvalError::CapAlreadyInstalled(qual));
    }
    let filtered_index = match &mcap.managed {
      Managed::Param { index, .. } => Some(*index),
      Managed::Auto { .. } => None,
    };
    let filtered = mcap.cap.clone();
    self.state.caps.managed.push(mcap);
    let i = self.state.caps.managed.len() - 1;
    if autonomous {
      if let Some(index) = filtered_index {
        let signed = self
          .signed_caps()
          .any(|c| c.name == filtered.name && crate::compare::values_eq(&without(&c.args, index), &filtered.args));
        if signed {
          return self.fail(span, EvalError::CapAlreadyInstalled(qual));
        }
      }
      self.state.caps.autonomous.push(qual);
    }
    Ok(i)
  }

  /// Emits an event without checking the caller, applying the legacy-hash
  /// and disabled-events flags.
  pub(crate) fn emit_event_unchecked(&mut self, span: &Span, mut e: PactEvent) -> Result<()> {
    if self.flag(Flag::EnableLegacyEventHashes) {
      e.module_hash = self.get_module(span, &e.module)?.hash.clone();
    }
    if !self.flag(Flag::DisablePactEvents) {
      self.state.events.push(e);
    }
    Ok(())
  }

  /// `emitEvent`: the calling module must be the event's.
  pub(crate) fn emit_event_checked(&mut self, span: &Span, e: PactEvent) -> Result<()> {
    match self.calling_module() {
      Some(m) if m == e.module => {
        if !self.flag(Flag::DisablePactEvents) {
          self.state.events.push(e);
        }
        Ok(())
      },
      Some(m) => self.fail(span, EvalError::EventDoesNotMatchModule(m)),
      None => self.fail(span, EvalError::EventDoesNotMatchModule(e.module)),
    }
  }

  /// Runs `f` with the reserved `pact.<name>` capability granted, which
  /// signers can scope signatures to.
  pub(crate) fn with_magic_cap<T>(
    &mut self,
    span: &Span,
    name: &str,
    param: &str,
    f: impl FnOnce(&mut Self) -> Result<T>,
  ) -> Result<T> {
    if self.flag(Flag::DisablePact52) {
      return f(self);
    }
    let cap = QualCap {
      name: QualifiedName {
        name: name.into(),
        module: ModuleName::new("pact", None),
      },
      args: vec![PactValue::String(Text::from(param))],
    };
    if self.state.caps.is_granted(&cap) {
      return self.fail(
        span,
        EvalError::Unhandled(format!("magic cap already acquired: {name}").into()),
      );
    }
    self.state.caps.slots.push(CapSlot {
      cap,
      composed: Vec::new(),
    });
    let v = f(self)?;
    self.state.caps.slots.pop();
    Ok(v)
  }

  /// `acquireModuleAdmin`: runs the module's governance and records admin.
  pub(crate) fn acquire_module_admin(
    &mut self,
    span: &Span,
    ctx: &Rc<Ctx>,
    module: &kda_pact_ir::Module,
  ) -> Result<()> {
    if self.state.caps.module_admin.contains(&module.name) {
      return Ok(());
    }
    match &module.governance {
      Governance::KeySet(ksn) => {
        self.enforce_keyset_name(span, ctx, ksn)?;
      },
      Governance::Capability(fqn) => {
        let token = CapToken {
          name: fqn.clone(),
          args: Vec::new(),
        };
        self.eval_cap(
          span,
          ctx,
          &token,
          Pop::Invoke,
          true,
          After::Value(Value::Pact(PactValue::Unit)),
        )?;
      },
    }
    self.state.caps.module_admin.insert(module.name.clone());
    Ok(())
  }
}

/// The event a capability emits, pinned to the hash its token carries.
fn event_of(token: &CapToken) -> PactEvent {
  PactEvent {
    name: token.name.name.clone(),
    args: token.args.clone(),
    module: token.name.module.clone(),
    module_hash: token.name.hash.clone(),
  }
}

/// The arguments without the one at `index`.
fn without(args: &[PactValue], index: usize) -> Vec<PactValue> {
  args
    .iter()
    .enumerate()
    .filter(|(i, _)| *i != index)
    .map(|(_, v)| v.clone())
    .collect()
}
