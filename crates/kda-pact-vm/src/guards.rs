//! Guard enforcement: keysets and signature scoping, keyset references,
//! user, capability, module and defpact guards.

use std::rc::Rc;

use kda_pact_db::DefView;
use kda_pact_ir::Span;
use kda_pact_num::Integer;
use kda_pact_value::{Guard, KeySet, KeySetName, KeySetPredicate, PactValue};

use crate::env::Flag;
use crate::error::{EvalError, Result, UserError};
use crate::machine::{Machine, builtin_by_name};
use crate::state::QualCap;
use crate::value::{Args, Ctx, NativeFn, Purity, Value};

impl Machine {
  /// `enforceGuard`; `true` on success.
  pub(crate) fn enforce_guard(&mut self, span: &Span, ctx: &Rc<Ctx>, g: &Guard) -> Result<()> {
    match g {
      Guard::KeySet(ks) => self.enforce_keyset(span, ctx, ks),
      Guard::KeySetRef(ksn) => self.enforce_keyset_name(span, ctx, ksn),
      Guard::User(ug) => {
        let (def, fqn) = self.module_member(span, &ug.function)?;
        let DefView::Defun(d) = def.view() else {
          let kind = crate::machine::def_kind(def.view());
          return self.fail(span, EvalError::UserGuardMustBeADefun(ug.function.clone(), kind));
        };
        if d.args.len() != ug.args.len() {
          return self.fail(span, EvalError::CannotApplyPartialClosure);
        }
        let purity = if self.flag(Flag::DisablePact53) {
          Purity::SysOnly
        } else {
          Purity::ReadOnly
        };
        let ctx = ctx.narrowed(purity);
        let args = ug.args.iter().cloned().map(Value::Pact).collect();
        self.call_defun(span, def, fqn, &ctx, args)?;
        Ok(())
      },
      Guard::Capability(cg) => {
        if let Some(pid) = &cg.pact_id {
          let current = self.defpact_id(span)?;
          if current != *pid {
            return self.fail_user(
              span,
              UserError::CapabilityPactGuardInvalidPactId {
                current,
                expected: pid.clone(),
              },
            );
          }
        }
        let cap = QualCap {
          name: cg.name.clone(),
          args: cg.args.clone(),
        };
        if self.state.caps.is_granted(&cap) {
          Ok(())
        } else {
          self.fail_user(span, UserError::CapabilityGuardNotAcquired(cg.clone()))
        }
      },
      Guard::Module(mg) => {
        self.warn(
          span,
          "Module guard enforce detected. Module guards are known to be unsafe, and will be removed in a future version of pact",
        );
        if self.state.stack.iter().any(|f| f.name.module == mg.module) {
          return Ok(());
        }
        let m = self.get_module(span, &mg.module)?;
        self.acquire_module_admin(span, ctx, &m)
      },
      Guard::DefPact(dg) => {
        let current = self.defpact_id(span)?;
        if current == dg.pact_id {
          Ok(())
        } else {
          self.fail_user(
            span,
            UserError::CapabilityPactGuardInvalidPactId {
              current,
              expected: dg.pact_id.clone(),
            },
          )
        }
      },
    }
  }

  pub(crate) fn enforce_keyset_name(&mut self, span: &Span, ctx: &Rc<Ctx>, ksn: &KeySetName) -> Result<()> {
    match self.db.read_keyset(ksn) {
      Ok(Some(ks)) => self.enforce_keyset(span, ctx, &ks),
      Ok(None) => self.fail(span, EvalError::NoSuchKeySet(ksn.clone())),
      Err(e) => self.fail(span, EvalError::from(e)),
    }
  }

  /// `isKeysetInSigs`: counts the signers whose key is in the keyset and
  /// whose signature scope admits the capabilities in force.
  pub(crate) fn enforce_keyset(&mut self, span: &Span, ctx: &Rc<Ctx>, ks: &KeySet) -> Result<()> {
    let caps = &self.state.caps;
    let granted: Vec<&QualCap> = if caps.being_evaluated.is_empty() {
      caps.granted().collect()
    } else {
      caps.being_evaluated.iter().collect()
    };
    let allow_unscoped = caps.autonomous.is_empty();
    let matched = self
      .env
      .signers
      .iter()
      .filter(|(k, _)| ks.keys.contains(*k))
      .filter(|(_, sig_caps)| (sig_caps.is_empty() && allow_unscoped) || sig_caps.iter().any(|c| granted.contains(&c)))
      .count();
    let count = ks.keys.len();
    let passed = match &ks.predicate {
      KeySetPredicate::KeysAll => matched >= count,
      KeySetPredicate::KeysAny => matched >= 1,
      KeySetPredicate::Keys2 => matched >= 2,
      KeySetPredicate::Custom(qn) => {
        let (def, fqn) = self.module_member(span, qn)?;
        if !matches!(def.view(), DefView::Defun(_)) {
          return self.fail(span, EvalError::InvalidCustomKeysetPredicate("expected defun"));
        }
        let r = self.call_defun(span, def, fqn, ctx, counts(count, matched))?;
        self.predicate_result(span, &r)?
      },
      KeySetPredicate::CustomBare(name) => {
        let Some(b) = builtin_by_name(name, self.env.flags) else {
          return self.fail(span, EvalError::InvalidCustomKeysetPredicate("expected native"));
        };
        let r = self.call_native(&NativeFn::Core(b), counts(count, matched), ctx, span)?;
        self.predicate_result(span, &r)?
      },
    };
    if passed {
      return Ok(());
    }
    let slh_dsa = self.slh_dsa();
    let keys = ks
      .keys
      .iter()
      .map(|k| {
        // Upstream quirk, reproduced only here: pact-5's
        // `renderPublicKeyText` drops a leading `q` from every key in this
        // error's text, an SLH-DSA key's or not (`quux` shows as `uux`).
        // Upstream does it whatever the flags; here it waits for SLH-DSA,
        // which keeps the text of transactions before it Pact 5.4.1's.
        match k.strip_prefix('q') {
          Some(rest) if slh_dsa => rest.into(),
          _ => k.clone(),
        }
      })
      .collect();
    self.fail_user(span, UserError::KeysetPredicateFailure(ks.predicate.clone(), keys))
  }

  fn predicate_result(&self, span: &Span, v: &Value) -> Result<bool> {
    match v {
      Value::Pact(PactValue::Bool(b)) => Ok(*b),
      Value::Pact(p) => self.fail(span, EvalError::ExpectedBoolValue(p.clone())),
      Value::Closure(_) => self.fail(span, EvalError::ExpectedPactValue),
    }
  }

  pub(crate) fn defpact_id(&self, span: &Span) -> Result<kda_pact_value::DefPactId> {
    match &self.state.defpact {
      Some(e) => Ok(e.id.clone()),
      None => self.fail(span, EvalError::NotInDefPactExecution),
    }
  }
}

fn counts(count: usize, matched: usize) -> Args {
  [count, matched]
    .into_iter()
    .map(|n| Value::Pact(PactValue::Integer(Integer::from(i64::try_from(n).unwrap_or(i64::MAX)))))
    .collect()
}
