//! Target compatibility, constructor safety, and Midnight auth-footgun
//! validation for Pact modules.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use kda_pact_ir::{
  Body, Builtin, CapMeta, ConstValue, Def, Defun, Expr, ExprId, ExtType, Form, LedgerKind, Module, Name, NameKind,
  Span, Step,
};

use crate::meta::ModuleMeta;
use crate::profile::{
  DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_UNBOUNDED, NumericModel, TargetDiagnostic, TargetId, TargetProfile,
};
use crate::stdlib::is_zk_module;
use crate::taint::analyze_taint;

fn is_unbounded_scan_builtin(builtin: Builtin) -> bool {
  matches!(
    builtin,
    Builtin::FoldDb | Builtin::Select | Builtin::SelectWithFields | Builtin::Keys
  )
}

fn collect_body_callees(module: &Module, body: &Body, out: &mut BTreeSet<String>) {
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    if let Expr::Var(Name {
      text,
      kind: NameKind::TopLevel(mod_name, _),
    }) = body.expr(ExprId(idx))
      && mod_name == &module.name
    {
      out.insert(text.to_string());
    }
  }
}

/// Computes the set of intra-module `defun` and `defcap` names transitively
/// reachable from `@model [(zk)]` functions/caps/steps (or all defs on
/// `zk-circuit`) without passing through an explicit `(circuit-bound ...)`.
fn unbounded_zk_reachable(module: &Module, meta: &ModuleMeta, profile: &TargetProfile) -> BTreeSet<String> {
  if !profile.requires_bounded_loops {
    return BTreeSet::new();
  }
  let is_zk_circuit = profile.id.as_str() == TargetId::ZK_CIRCUIT;

  let mut call_graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  let mut def_has_bounds: BTreeMap<String, bool> = BTreeMap::new();
  let mut queue: VecDeque<String> = VecDeque::new();
  let mut reachable: BTreeSet<String> = BTreeSet::new();

  for def in &module.defs {
    match def {
      Def::Defun(d) => {
        let name = d.spec.name.to_string();
        let mut callees = BTreeSet::new();
        collect_body_callees(module, &d.body, &mut callees);
        call_graph.insert(name.clone(), callees);

        let fn_meta = meta.functions.get(name.as_str());
        let has_bounds = fn_meta.is_some_and(|m| m.circuit_bounds.is_some());
        def_has_bounds.insert(name.clone(), has_bounds);

        let is_root = is_zk_circuit || fn_meta.is_some_and(|m| m.is_zk);
        if is_root && !has_bounds && reachable.insert(name.clone()) {
          queue.push_back(name);
        }
      },
      Def::Cap(c) => {
        let name = c.spec.name.to_string();
        let mut callees = BTreeSet::new();
        collect_body_callees(module, &c.body, &mut callees);
        call_graph.insert(name.clone(), callees);

        let fn_meta = meta.functions.get(name.as_str());
        let has_bounds = fn_meta.is_some_and(|m| m.circuit_bounds.is_some());
        def_has_bounds.insert(name.clone(), has_bounds);

        let is_root = is_zk_circuit || fn_meta.is_some_and(|m| m.is_zk);
        if is_root && !has_bounds && reachable.insert(name.clone()) {
          queue.push_back(name);
        }
      },
      Def::Pact(p) => {
        let pact_meta = meta.functions.get(p.spec.name.as_ref());
        for (i, step) in p.steps.iter().enumerate() {
          let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
          let step_meta = meta.steps.get(&(p.spec.name.to_string(), step_idx));
          let is_root = is_zk_circuit || step_meta.is_some_and(|m| m.is_zk) || pact_meta.is_some_and(|m| m.is_zk);
          let has_bounds = step_meta.is_some_and(|m| m.circuit_bounds.is_some())
            || pact_meta.is_some_and(|m| m.circuit_bounds.is_some());
          if is_root && !has_bounds {
            let mut step_callees = BTreeSet::new();
            match step {
              Step::Plain(b) => collect_body_callees(module, b, &mut step_callees),
              Step::WithRollback(b, r) => {
                collect_body_callees(module, b, &mut step_callees);
                collect_body_callees(module, r, &mut step_callees);
              },
              Step::LegacyEntity { body, .. } => collect_body_callees(module, body, &mut step_callees),
              Step::LegacyEntityWithRollback { body, rollback, .. } => {
                collect_body_callees(module, body, &mut step_callees);
                collect_body_callees(module, rollback, &mut step_callees);
              },
            }
            for callee in step_callees {
              if !def_has_bounds.get(&callee).copied().unwrap_or(false) && reachable.insert(callee.clone()) {
                queue.push_back(callee);
              }
            }
          }
        }
      },
      Def::Const(_) | Def::Schema(_) | Def::Table(_) => {},
    }
  }

  // Filter out any pact-seeded callee that turned out to have its own
  // `circuit-bound` (when the pact appeared before the callee in source order).
  reachable.retain(|name| !def_has_bounds.get(name).copied().unwrap_or(false));
  queue.retain(|name| reachable.contains(name));

  while let Some(curr) = queue.pop_front() {
    if let Some(callees) = call_graph.get(&curr) {
      for callee in callees {
        if call_graph.contains_key(callee)
          && !def_has_bounds.get(callee).copied().unwrap_or(false)
          && reachable.insert(callee.clone())
        {
          queue.push_back(callee.clone());
        }
      }
    }
  }

  reachable
}

fn validate_body(
  body: &Body,
  profile: &TargetProfile,
  check_unbounded: bool,
  has_bounds: bool,
  diags: &mut Vec<TargetDiagnostic>,
) {
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    let id = ExprId(idx);
    let Expr::Builtin(builtin) = body.expr(id) else {
      continue;
    };
    let name = builtin.name();
    let span = body.span(id).clone();
    if profile.is_builtin_unsupported(name) {
      let hint = match builtin {
        Builtin::HashPoseidon | Builtin::PoseidonHashHackachain if profile.id.as_str() == TargetId::MIDNIGHT => Some(
          "use `zk.persistent-hash` or `zk.transient-hash` for portable hashing across BLS12-381 and BN254 targets"
            .to_owned(),
        ),
        _ => None,
      };
      let mut diag = TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("builtin `{name}` is not supported on target `{}`", profile.id),
      )
      .with_span(span);
      if let Some(h) = hint {
        diag = diag.with_hint(h);
      }
      diags.push(diag);
    } else if check_unbounded && !has_bounds && is_unbounded_scan_builtin(*builtin) {
      diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_UNBOUNDED,
          format!(
            "unbounded table scan `{name}` is not allowed on target `{}` without a `(circuit-bound ...)`",
            profile.id
          ),
        )
        .with_span(span)
        .with_hint("add `(circuit-bound { 'max-loop-iters: N })` to this function's `@model`"),
      );
    }
  }

  if profile.id.as_str() == TargetId::MIDNIGHT {
    let mut locals_own_pk = Vec::new();
    check_own_pk_auth_footgun(body, body.root(), &mut locals_own_pk, diags);
  }
}

fn is_zk_call(body: &Body, id: ExprId, intrinsic: &str) -> bool {
  let Expr::App { func, .. } = body.expr(id) else {
    return false;
  };
  matches!(
    body.expr(*func),
    Expr::Var(Name {
      text,
      kind: NameKind::TopLevel(mod_name, _),
    }) if is_zk_module(mod_name) && text.as_ref() == intrinsic
  )
}

fn expr_is_own_pk(body: &Body, id: ExprId, locals: &[bool]) -> bool {
  if is_zk_call(body, id, "own-public-key") {
    return true;
  }
  match body.expr(id) {
    Expr::Var(Name {
      kind: NameKind::Bound(idx),
      ..
    }) => locals
      .len()
      .checked_sub(*idx as usize + 1)
      .is_some_and(|slot| locals[slot]),
    Expr::App { func, args } => {
      let is_disclose = matches!(
        body.expr(*func),
        Expr::Var(Name {
          text,
          kind: NameKind::TopLevel(mod_name, _),
        }) if is_zk_module(mod_name) && text.as_ref() == "disclose"
      );
      if is_disclose || matches!(body.expr(*func), Expr::Builtin(Builtin::Identity)) {
        return args.first().is_some_and(|&a| expr_is_own_pk(body, a, locals));
      }
      if matches!(body.expr(*func), Expr::Builtin(Builtin::At)) {
        return args.get(1).is_some_and(|&a| expr_is_own_pk(body, a, locals));
      }
      false
    },
    Expr::Form(Form::Pure(inner)) => expr_is_own_pk(body, *inner, locals),
    Expr::Let { value, body: inner, .. } => {
      let v = expr_is_own_pk(body, *value, locals);
      let mut next = locals.to_vec();
      next.push(v);
      expr_is_own_pk(body, *inner, &next)
    },
    _ => false,
  }
}

fn expr_uses_own_pk_in_auth(body: &Body, id: ExprId, locals: &[bool]) -> bool {
  if expr_is_own_pk(body, id, locals) {
    return true;
  }
  match body.expr(id) {
    Expr::App { func, args } => {
      // Signature verification over a message containing own-public-key is legitimate.
      if matches!(
        body.expr(*func),
        Expr::Var(Name {
          text,
          kind: NameKind::TopLevel(mod_name, _),
        }) if is_zk_module(mod_name)
          && matches!(text.as_ref(), "verify-ed25519" | "verify-p256" | "verify-secp256k1")
      ) {
        return false;
      }
      expr_uses_own_pk_in_auth(body, *func, locals) || args.iter().any(|&a| expr_uses_own_pk_in_auth(body, a, locals))
    },
    Expr::Form(form) => match *form {
      Form::And(a, b) | Form::Or(a, b) | Form::Try(a, b) => {
        expr_uses_own_pk_in_auth(body, a, locals) || expr_uses_own_pk_in_auth(body, b, locals)
      },
      Form::If(c, t, e) => {
        expr_uses_own_pk_in_auth(body, c, locals)
          || expr_uses_own_pk_in_auth(body, t, locals)
          || expr_uses_own_pk_in_auth(body, e, locals)
      },
      Form::Pure(inner)
      | Form::CreateUserGuard(inner)
      | Form::WithCapability(_, inner)
      | Form::Enforce(inner, _)
      | Form::EnforceOne(_, inner) => expr_uses_own_pk_in_auth(body, inner, locals),
      Form::Error(_) => false,
    },
    Expr::Sequence(a, b) => expr_uses_own_pk_in_auth(body, *a, locals) || expr_uses_own_pk_in_auth(body, *b, locals),
    Expr::List(items) => items.iter().any(|&item| expr_uses_own_pk_in_auth(body, item, locals)),
    Expr::Let { value, body: inner, .. } => {
      if expr_uses_own_pk_in_auth(body, *value, locals) {
        return true;
      }
      let v = expr_is_own_pk(body, *value, locals);
      let mut next = locals.to_vec();
      next.push(v);
      expr_uses_own_pk_in_auth(body, *inner, &next)
    },
    _ => false,
  }
}

fn check_own_pk_auth_footgun(body: &Body, id: ExprId, locals: &mut Vec<bool>, diags: &mut Vec<TargetDiagnostic>) {
  match body.expr(id) {
    Expr::Lam { args, body: inner } => {
      let saved = locals.len();
      locals.resize(saved + args.len(), false);
      check_own_pk_auth_footgun(body, *inner, locals, diags);
      locals.truncate(saved);
    },
    Expr::Nullary(inner) => check_own_pk_auth_footgun(body, *inner, locals, diags),
    Expr::Let { value, body: inner, .. } => {
      check_own_pk_auth_footgun(body, *value, locals, diags);
      let is_own = expr_is_own_pk(body, *value, locals);
      locals.push(is_own);
      check_own_pk_auth_footgun(body, *inner, locals, diags);
      locals.pop();
    },
    Expr::Sequence(a, b) => {
      check_own_pk_auth_footgun(body, *a, locals, diags);
      check_own_pk_auth_footgun(body, *b, locals, diags);
    },
    Expr::List(items) => {
      for &item in items {
        check_own_pk_auth_footgun(body, item, locals, diags);
      }
    },
    Expr::Object(fields) => {
      for (_, expr_id) in fields {
        check_own_pk_auth_footgun(body, *expr_id, locals, diags);
      }
    },
    Expr::App { func, args } => {
      check_own_pk_auth_footgun(body, *func, locals, diags);
      for &a in args {
        check_own_pk_auth_footgun(body, a, locals, diags);
      }
    },
    Expr::Form(form) => match *form {
      Form::Enforce(cond, msg) => {
        if expr_uses_own_pk_in_auth(body, cond, locals) {
          diags.push(
            TargetDiagnostic::warning(
              DIAG_TARGET_INCOMPATIBLE,
              "`zk.own-public-key` is used inside an `enforce` condition on Midnight: `ownPublicKey()` is an unauthenticated prover-supplied witness and MUST NOT be used for authorization",
            )
            .with_span(body.span(id).clone())
            .with_hint(
              "use `enforce-guard`, `enforce-keyset`, a `zk.account-id` secret-key preimage proof, or `zk.verify-ed25519` instead",
            ),
          );
        }
        check_own_pk_auth_footgun(body, cond, locals, diags);
        check_own_pk_auth_footgun(body, msg, locals, diags);
      },
      Form::EnforceOne(msg, tests) => {
        if expr_uses_own_pk_in_auth(body, tests, locals) {
          diags.push(
            TargetDiagnostic::warning(
              DIAG_TARGET_INCOMPATIBLE,
              "`zk.own-public-key` is used inside an `enforce-one` condition on Midnight: `ownPublicKey()` is an unauthenticated prover-supplied witness and MUST NOT be used for authorization",
            )
            .with_span(body.span(id).clone())
            .with_hint(
              "use `enforce-guard`, `enforce-keyset`, a `zk.account-id` secret-key preimage proof, or `zk.verify-ed25519` instead",
            ),
          );
        }
        check_own_pk_auth_footgun(body, msg, locals, diags);
        check_own_pk_auth_footgun(body, tests, locals, diags);
      },
      Form::If(c, t, e) => {
        check_own_pk_auth_footgun(body, c, locals, diags);
        check_own_pk_auth_footgun(body, t, locals, diags);
        check_own_pk_auth_footgun(body, e, locals, diags);
      },
      Form::And(a, b) | Form::Or(a, b) | Form::Try(a, b) | Form::WithCapability(a, b) => {
        check_own_pk_auth_footgun(body, a, locals, diags);
        check_own_pk_auth_footgun(body, b, locals, diags);
      },
      Form::Error(e) | Form::CreateUserGuard(e) | Form::Pure(e) => {
        check_own_pk_auth_footgun(body, e, locals, diags);
      },
    },
    Expr::Var(_) | Expr::Const(_) | Expr::Value(_) | Expr::Builtin(_) | Expr::HostNative(_) => {},
  }
}

fn validate_constructor_expr(
  module: &Module,
  ctor_name: &str,
  body: &Body,
  id: ExprId,
  event_caps: &BTreeSet<&str>,
  diags: &mut Vec<TargetDiagnostic>,
) {
  let span = body.span(id).clone();
  match body.expr(id) {
    Expr::Var(Name {
      text,
      kind: NameKind::Dynamic { member, .. },
    }) => {
      diags.push(
        TargetDiagnostic::error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("dynamic `ModRef` call `{text}::{member}` is not allowed inside constructor `{ctor_name}`"),
        )
        .with_span(span),
      );
    },
    Expr::Builtin(Builtin::EmitEvent) => {
      diags.push(
        TargetDiagnostic::error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("`emit-event` is not allowed inside constructor `{ctor_name}`"),
        )
        .with_span(span),
      );
    },
    Expr::Builtin(Builtin::CreateTable) => {
      diags.push(
        TargetDiagnostic::error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("`create-table` is not allowed inside constructor `{ctor_name}`"),
        )
        .with_span(span)
        .with_hint("declare tables at module top level; deployment creates tables before running the constructor"),
      );
    },
    Expr::Form(Form::WithCapability(cap_app, _)) => {
      let cap_target = match body.expr(*cap_app) {
        Expr::App { func, .. } => *func,
        _ => *cap_app,
      };
      if let Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(mod_name, _),
      }) = body.expr(cap_target)
        && mod_name == &module.name
        && event_caps.contains(text.as_ref())
      {
        diags.push(
          TargetDiagnostic::error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("`@event` capability `{text}` cannot be acquired inside constructor `{ctor_name}`"),
          )
          .with_span(span),
        );
      }
    },
    Expr::Var(Name {
      text,
      kind: NameKind::TopLevel(mod_name, _),
    }) if is_zk_module(mod_name) => match text.as_ref() {
      "caller-contract" => {
        diags.push(
          TargetDiagnostic::error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("`zk.caller-contract` is not allowed inside constructor `{ctor_name}`"),
          )
          .with_span(span),
        );
      },
      "witness" => {
        diags.push(
          TargetDiagnostic::warning(
            DIAG_TARGET_INCOMPATIBLE,
            format!(
              "`zk.witness` inside constructor `{ctor_name}` executes off-chain in plaintext without a ZK proof on Midnight and reads plaintext `env-data` on Kadena L1"
            ),
          )
          .with_span(span)
          .with_hint("pass deployment configuration as explicit constructor parameters when possible"),
        );
      },
      _ => {},
    },
    _ => {},
  }
}

fn validate_constructor(
  module: &Module,
  ctor: &Defun,
  event_caps: &BTreeSet<&str>,
  profile: &TargetProfile,
  diags: &mut Vec<TargetDiagnostic>,
) {
  let ctor_name = ctor.spec.name.as_ref();

  if matches!(profile.id.as_str(), TargetId::KADENA | TargetId::KADENA_ZK) {
    for arg in &ctor.args {
      if arg.name.as_ref() == "upgrade" {
        diags.push(
          TargetDiagnostic::error(
            DIAG_TARGET_INCOMPATIBLE,
            format!(
              "constructor `{ctor_name}` parameter `upgrade` collides with `pact deploy`'s reserved `upgrade-key` on target `{}`",
              profile.id
            ),
          )
          .with_span(arg.span.clone())
          .with_hint("rename the constructor parameter (e.g. `upgrade-guard` or `admin-key`)"),
        );
      }
    }
  }

  for raw in 0..ctor.body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    validate_constructor_expr(module, ctor_name, &ctor.body, ExprId(idx), event_caps, diags);
  }
}

fn validate_def(
  def: &Def,
  meta: &ModuleMeta,
  profile: &TargetProfile,
  unbounded_zk_defs: &BTreeSet<String>,
  diags: &mut Vec<TargetDiagnostic>,
) {
  match def {
    Def::Defun(d) => {
      let check_unbounded = unbounded_zk_defs.contains(d.spec.name.as_ref());
      validate_body(&d.body, profile, check_unbounded, false, diags);
    },
    Def::Cap(c) => {
      let check_unbounded = unbounded_zk_defs.contains(c.spec.name.as_ref());
      validate_body(&c.body, profile, check_unbounded, false, diags);
    },
    Def::Pact(p) => {
      let pact_meta = meta.functions.get(p.spec.name.as_ref());
      for (i, step) in p.steps.iter().enumerate() {
        let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
        let step_meta = meta.steps.get(&(p.spec.name.to_string(), step_idx));
        let check_unbounded = profile.requires_bounded_loops
          && (step_meta.is_some_and(|m| m.is_zk)
            || pact_meta.is_some_and(|m| m.is_zk)
            || profile.id.as_str() == TargetId::ZK_CIRCUIT);
        let has_bounds = step_meta.is_some_and(|m| m.circuit_bounds.is_some())
          || pact_meta.is_some_and(|m| m.circuit_bounds.is_some());
        match step {
          Step::Plain(b) => validate_body(b, profile, check_unbounded, has_bounds, diags),
          Step::WithRollback(b, r) => {
            validate_body(b, profile, check_unbounded, has_bounds, diags);
            validate_body(r, profile, check_unbounded, has_bounds, diags);
          },
          Step::LegacyEntity { entity, body } => {
            validate_body(entity, profile, false, false, diags);
            validate_body(body, profile, check_unbounded, has_bounds, diags);
          },
          Step::LegacyEntityWithRollback { entity, body, rollback } => {
            validate_body(entity, profile, false, false, diags);
            validate_body(body, profile, check_unbounded, has_bounds, diags);
            validate_body(rollback, profile, check_unbounded, has_bounds, diags);
          },
        }
      }
    },
    Def::Const(c) => {
      if let ConstValue::Term(body) = &c.value {
        validate_body(body, profile, false, false, diags);
      }
    },
    Def::Schema(_) | Def::Table(_) => {},
  }
}

/// The target check: [`validate_module_for_target`], then [`analyze_taint`].
/// Every path that hands a module to a target runs it and refuses its
/// errors.
#[must_use]
pub fn check_target(module: &Module, meta: &ModuleMeta, profile: &TargetProfile) -> Vec<TargetDiagnostic> {
  let mut diags = validate_module_for_target(module, meta, profile);
  diags.extend(analyze_taint(module, meta, profile));
  diags
}

/// One error per group of mutually recursive definitions, unless `profile`
/// allows recursion. Lowering already refuses them without
/// `LowerOptions::allow_recursion`; this holds for a module lowered with it
/// and handed to a target that cannot run it.
#[must_use]
fn recursion_diagnostics(module: &Module, profile: &TargetProfile) -> Vec<TargetDiagnostic> {
  if profile.allow_recursion {
    return Vec::new();
  }
  module
    .recursive_defs()
    .into_iter()
    .map(|cycle| {
      let names = cycle.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("recursive functions {names} are not allowed on target `{}`", profile.id),
      )
      .with_span(module.span.clone())
    })
    .collect()
}

fn proof_only_type(ty: &ExtType) -> Option<&'static str> {
  match ty {
    ExtType::Field => Some("field"),
    ExtType::JubjubPoint => Some("jubjub-point"),
    ExtType::Vec(_, inner) | ExtType::Maybe(inner) | ExtType::List(inner) => proof_only_type(inner),
    ExtType::Either(a, b) => proof_only_type(a).or_else(|| proof_only_type(b)),
    _ => None,
  }
}

fn def_span(module: &Module, name: &str) -> Span {
  module.defs.iter().find(|def| def.name() == name).map_or_else(
    || module.span.clone(),
    |def| match def {
      Def::Defun(d) => d.span.clone(),
      Def::Const(d) => d.span.clone(),
      Def::Cap(d) => d.span.clone(),
      Def::Schema(d) => d.span.clone(),
      Def::Table(d) => d.span.clone(),
      Def::Pact(d) => d.span.clone(),
    },
  )
}

/// Errors for the extended constructs that only mean something under a
/// proving system: witness parameters, Merkle and private-tree ledgers, and
/// the `field` and `jubjub-point` types. A target without ZK support would
/// otherwise run them as public parameters, plain tables and unchecked
/// integers, keeping the secrets in the clear.
#[must_use]
fn proof_only_diagnostics(module: &Module, profile: &TargetProfile) -> Vec<TargetDiagnostic> {
  if profile.supports_zk() {
    return Vec::new();
  }
  let ext = &module.extended;
  let target = &profile.id;
  let refuse = |message: String, span: Span| {
    TargetDiagnostic::error(DIAG_TARGET_INCOMPATIBLE, message)
      .with_span(span)
      .with_hint("compile this module for `kadena-zk` or `midnight`")
  };
  let mut diags = Vec::new();
  for (name, circuit) in &ext.circuits {
    if !circuit.witness_params.is_empty() {
      let params = circuit
        .witness_params
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(", ");
      diags.push(refuse(
        format!("`{name}` has witness parameters {params}, which target `{target}` would make public"),
        def_span(module, name),
      ));
    }
  }
  for (name, kind) in &ext.ledger_decls {
    let ledger = match kind {
      LedgerKind::MerkleTree { .. } => "merkle-tree",
      LedgerKind::HistoricMerkleTree { .. } => "historic-merkle-tree",
      LedgerKind::PrivateTree { .. } => "private-tree",
      LedgerKind::Counter
      | LedgerKind::Cell(_)
      | LedgerKind::Map { .. }
      | LedgerKind::Set(_)
      | LedgerKind::Nullifier(_)
      | LedgerKind::List(_) => continue,
    };
    diags.push(refuse(
      format!("ledger `{name}` is a `{ledger}`, which target `{target}` cannot represent"),
      def_span(module, name),
    ));
  }
  let type_error = |what: String, ty: &'static str, span: Span| {
    refuse(
      format!("{what} has type `{ty}`, which target `{target}` does not support"),
      span,
    )
  };
  for (name, fn_types) in &ext.fn_types {
    for (param, ty) in &fn_types.params {
      if let Some(ty) = ty.as_ref().and_then(proof_only_type) {
        diags.push(type_error(
          format!("parameter `{param}` of `{name}`"),
          ty,
          def_span(module, name),
        ));
      }
    }
    if let Some(ty) = fn_types.ret.as_ref().and_then(proof_only_type) {
      diags.push(type_error(
        format!("the result of `{name}`"),
        ty,
        def_span(module, name),
      ));
    }
  }
  let ledger_spans: Vec<Span> = ext.ledger_decls.keys().map(|name| def_span(module, name)).collect();
  for ((schema, field), ty) in &ext.schema_field_types {
    let span = def_span(module, schema);
    // A ledger's value schema shares its span; the ledger reports it below.
    if ledger_spans.contains(&span) {
      continue;
    }
    if let Some(ty) = proof_only_type(ty) {
      diags.push(type_error(format!("field `{field}` of schema `{schema}`"), ty, span));
    }
  }
  for (name, kind) in &ext.ledger_decls {
    let found = match kind {
      LedgerKind::Map { key, value } => proof_only_type(key).or_else(|| proof_only_type(value)),
      LedgerKind::Cell(t)
      | LedgerKind::Set(t)
      | LedgerKind::Nullifier(t)
      | LedgerKind::List(t)
      | LedgerKind::MerkleTree { value: t, .. }
      | LedgerKind::HistoricMerkleTree { value: t, .. }
      | LedgerKind::PrivateTree { value: t, .. } => proof_only_type(t),
      LedgerKind::Counter => None,
    };
    if let Some(ty) = found {
      diags.push(type_error(format!("ledger `{name}`"), ty, def_span(module, name)));
    }
  }
  for (name, ty, span) in &ext.binder_types {
    if let Some(ty) = proof_only_type(ty) {
      diags.push(type_error(format!("`{name}`"), ty, span.clone()));
    }
  }
  diags
}

/// Validates that `module` and its parsed `meta` are compatible with `profile`.
///
/// Checks declared `(target ...)` / `(targets ...)` compatibility, proving
/// system curve compatibility, unsupported builtins (such as `hash-poseidon` on
/// `midnight`), unbounded scans over the transitive call graph reachable from
/// `@model [(zk)]` functions on targets requiring bounded loops, constructor
/// safety rules, recursion the profile does not allow, constructs that need a
/// proving system on a target without one ([`proof_only_diagnostics`]), and
/// Midnight `zk.own-public-key` authorization footguns.
#[must_use]
pub fn validate_module_for_target(
  module: &Module,
  meta: &ModuleMeta,
  profile: &TargetProfile,
) -> Vec<TargetDiagnostic> {
  let mut diags = recursion_diagnostics(module, profile);
  diags.extend(proof_only_diagnostics(module, profile));

  if !meta.supports_target(&profile.id) {
    let declared = meta.targets.iter().map(TargetId::as_str).collect::<Vec<_>>().join(", ");
    diags.push(
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "module `{}` declares targets [{declared}], which does not include `{}`",
          module.name, profile.id
        ),
      )
      .with_span(module.span.clone())
      .with_hint(format!(
        "add `'{}` to the module's `@model [(targets [...])]` or select a declared target",
        profile.id
      )),
    );
  }

  if let (Some(sys), NumericModel::FixedField { curve, .. }) = (meta.zk_system, profile.numeric_model)
    && sys.curve() != curve
  {
    diags.push(
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "`zk-system` `{sys}` uses curve `{}` which is incompatible with target `{}` (curve `{curve}`)",
          sys.curve(),
          profile.id
        ),
      )
      .with_span(module.span.clone()),
    );
  }

  let event_caps: BTreeSet<&str> = module
    .defs
    .iter()
    .filter_map(|def| match def {
      Def::Cap(c) if c.meta == CapMeta::Event => Some(c.spec.name.as_ref()),
      _ => None,
    })
    .collect();

  if let Some(ctor_name) = meta.constructor.as_deref()
    && let Some(ctor) = module.defs.iter().find_map(|def| match def {
      Def::Defun(d) if d.spec.name.as_ref() == ctor_name => Some(d),
      _ => None,
    })
  {
    validate_constructor(module, ctor, &event_caps, profile, &mut diags);
  }

  let unbounded_zk_defs = unbounded_zk_reachable(module, meta, profile);
  for def in &module.defs {
    validate_def(def, meta, profile, &unbounded_zk_defs, &mut diags);
  }

  diags
}
