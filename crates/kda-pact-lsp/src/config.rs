//! The settings under the client's `pact` section, read from the
//! initialization options, `workspace/didChangeConfiguration`, or a
//! `workspace/configuration` reply. A setting the client leaves out keeps
//! its default.

use kda_pact_target::{TargetId, TargetProfile, TargetRegistry, kadena_profile};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
  clippy::struct_excessive_bools,
  reason = "each lint is switched on and off on its own"
)]
pub(crate) struct Lints {
  pub(crate) unused_locals: bool,
  pub(crate) unused_imports: bool,
  pub(crate) unused_definitions: bool,
  pub(crate) shadowing: bool,
  pub(crate) unreachable: bool,
  pub(crate) missing_docs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InlayHints {
  pub(crate) parameter_names: bool,
  pub(crate) types: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CodeLens {
  pub(crate) references: bool,
  pub(crate) run: bool,
  /// Off where no solver can run, as in the browser.
  pub(crate) verify: bool,
}

/// How `pact.verify` runs the solver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verify {
  pub(crate) solver: kda_pact_verify::SolverKind,
  /// The solver's executable; empty for the solver's name on `PATH`.
  pub(crate) solver_path: String,
  pub(crate) timeout_ms: u64,
}

impl Verify {
  pub(crate) fn options(&self) -> kda_pact_verify::VerifyOptions {
    let mut solver = match self.solver {
      kda_pact_verify::SolverKind::Z3 => kda_pact_verify::SolverConfig::z3(),
      kda_pact_verify::SolverKind::Cvc5 => kda_pact_verify::SolverConfig::cvc5(),
    };
    if !self.solver_path.is_empty() {
      solver.program = self.solver_path.clone().into();
    }
    solver.timeout_ms = self.timeout_ms;
    kda_pact_verify::VerifyOptions {
      solver,
      ..kda_pact_verify::VerifyOptions::default()
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
  pub(crate) lints: Lints,
  pub(crate) inlay_hints: InlayHints,
  pub(crate) code_lens: CodeLens,
  pub(crate) verify: Verify,
  /// Active compilation/analysis target (`None` means `"kadena"`).
  pub(crate) target: Option<String>,
}

impl Default for Config {
  fn default() -> Self {
    Self {
      lints: Lints {
        unused_locals: true,
        unused_imports: true,
        unused_definitions: true,
        shadowing: true,
        unreachable: true,
        missing_docs: false,
      },
      inlay_hints: InlayHints {
        parameter_names: true,
        types: true,
      },
      code_lens: CodeLens {
        references: true,
        run: true,
        verify: true,
      },
      verify: Verify {
        solver: kda_pact_verify::SolverKind::Z3,
        solver_path: String::new(),
        timeout_ms: kda_pact_verify::SolverConfig::z3().timeout_ms,
      },
      target: None,
    }
  }
}

fn set(target: &mut bool, section: Option<&Value>, key: &str) {
  if let Some(v) = section.and_then(|s| s.get(key)).and_then(Value::as_bool) {
    *target = v;
  }
}

impl Config {
  /// Applies the `pact` section's settings, given either nested
  /// (`{"lints": {"unusedLocals": false}}`) or with dotted keys
  /// (`{"lints.unusedLocals": false}`) as some clients send them.
  pub(crate) fn update(&mut self, pact: &Value) {
    let expanded = expand(pact);
    let lints = expanded.get("lints");
    let l = &mut self.lints;
    set(&mut l.unused_locals, lints, "unusedLocals");
    set(&mut l.unused_imports, lints, "unusedImports");
    set(&mut l.unused_definitions, lints, "unusedDefinitions");
    set(&mut l.shadowing, lints, "shadowing");
    set(&mut l.unreachable, lints, "unreachable");
    set(&mut l.missing_docs, lints, "missingDocs");
    let hints = expanded.get("inlayHints");
    set(&mut self.inlay_hints.parameter_names, hints, "parameterNames");
    set(&mut self.inlay_hints.types, hints, "types");
    let lens = expanded.get("codeLens");
    set(&mut self.code_lens.references, lens, "references");
    set(&mut self.code_lens.run, lens, "run");
    set(&mut self.code_lens.verify, lens, "verify");
    let verify = expanded.get("verify");
    match verify.and_then(|v| v.get("solver")).and_then(Value::as_str) {
      Some("z3") => self.verify.solver = kda_pact_verify::SolverKind::Z3,
      Some("cvc5") => self.verify.solver = kda_pact_verify::SolverKind::Cvc5,
      _ => {},
    }
    if let Some(path) = verify.and_then(|v| v.get("solverPath")).and_then(Value::as_str) {
      path.trim().clone_into(&mut self.verify.solver_path);
    }
    if let Some(ms) = verify.and_then(|v| v.get("timeout")).and_then(Value::as_u64) {
      self.verify.timeout_ms = ms;
    }
    if let Some(target) = expanded.get("target") {
      match target {
        Value::Null => self.target = None,
        Value::String(s) => {
          let trimmed = s.trim();
          self.target = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        },
        _ => {},
      }
    }
  }

  /// Active target identifier, defaulting to [`TargetId::kadena`].
  pub(crate) fn resolved_target_id(&self) -> TargetId {
    match self.target.as_deref().map(str::trim) {
      Some(s) if !s.is_empty() => {
        let reg = TargetRegistry::with_builtins();
        reg.resolve(s).map_or_else(|| TargetId::from(s), |p| p.id.clone())
      },
      _ => TargetId::kadena(),
    }
  }

  /// Active [`TargetProfile`] resolved via [`TargetRegistry::with_builtins`].
  pub(crate) fn target_profile(&self) -> TargetProfile {
    let id = self.resolved_target_id();
    TargetRegistry::with_builtins()
      .resolve(id.as_str())
      .cloned()
      .unwrap_or_else(|| {
        let mut profile = kadena_profile();
        profile.id = id;
        profile
      })
  }
}

/// `{"a.b": v}` as `{"a": {"b": v}}`, merged with what is already nested.
fn expand(value: &Value) -> Value {
  let Value::Object(map) = value else {
    return Value::Null;
  };
  let mut out = Value::Object(serde_json::Map::new());
  for (key, v) in map {
    let mut node = &mut out;
    for part in key.split('.') {
      if !node.is_object() {
        *node = Value::Object(serde_json::Map::new());
      }
      let Value::Object(fields) = node else { break };
      node = fields.entry(part.to_owned()).or_insert(Value::Null);
    }
    match (node, expand(v)) {
      (Value::Object(existing), Value::Object(nested)) => existing.extend(nested),
      (slot, Value::Object(nested)) => *slot = Value::Object(nested),
      (slot, _) => *slot = v.clone(),
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn nested_and_dotted_settings_apply() {
    let mut c = Config::default();
    c.update(&serde_json::json!({"lints": {"missingDocs": true}, "inlayHints.parameterNames": false}));
    assert!(c.lints.missing_docs);
    assert!(!c.inlay_hints.parameter_names);
    assert!(c.inlay_hints.types);
    c.update(&serde_json::json!({"codeLens": {"run": false}}));
    assert!(!c.code_lens.run && c.code_lens.verify && c.lints.missing_docs);
    c.update(&serde_json::json!({"codeLens.verify": false}));
    assert!(!c.code_lens.verify);
  }

  #[test]
  fn verify_settings_reach_the_solver() {
    let mut c = Config::default();
    c.update(&serde_json::json!({"verify": {"solver": "cvc5", "solverPath": "/opt/cvc5", "timeout": 500}}));
    let options = c.verify.options();
    assert_eq!(options.solver.kind, kda_pact_verify::SolverKind::Cvc5);
    assert_eq!(options.solver.program, std::path::PathBuf::from("/opt/cvc5"));
    assert_eq!(options.solver.timeout_ms, 500);
    c.update(&serde_json::json!({"verify.solverPath": ""}));
    assert_eq!(c.verify.options().solver.program, std::path::PathBuf::from("cvc5"));
  }

  #[test]
  fn target_setting_defaults_to_kadena_and_updates() {
    let mut c = Config::default();
    assert_eq!(c.target, None);
    assert_eq!(c.resolved_target_id(), TargetId::kadena());
    assert_eq!(c.target_profile().id, TargetId::kadena());

    c.update(&serde_json::json!({"target": "midnight"}));
    assert_eq!(c.target.as_deref(), Some("midnight"));
    assert_eq!(c.resolved_target_id(), TargetId::midnight());
    assert!(c.target_profile().privacy_taint);

    c.update(&serde_json::json!({"target": ""}));
    assert_eq!(c.target, None);
    assert_eq!(c.resolved_target_id(), TargetId::kadena());

    c.update(&serde_json::json!({"target": "kadena-zk"}));
    assert_eq!(c.resolved_target_id(), TargetId::kadena_zk());

    c.update(&serde_json::json!({"target": null}));
    assert_eq!(c.target, None);
    assert_eq!(c.resolved_target_id(), TargetId::kadena());
  }
}
