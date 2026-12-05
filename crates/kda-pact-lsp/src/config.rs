//! The settings under the client's `pact` section, read from the
//! initialization options, `workspace/didChangeConfiguration`, or a
//! `workspace/configuration` reply. A setting the client leaves out keeps
//! its default.

use std::path::PathBuf;

use kda_pact_ir::LowerOptions;
use kda_pact_syntax::ParseOptions;
use kda_pact_target::{TargetId, TargetProfile, TargetRegistry, kadena_profile};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lint {
  UnusedLocals,
  UnusedImports,
  UnusedDefinitions,
  Shadowing,
  Unreachable,
  MissingDocs,
}

impl Lint {
  const ALL: [Self; 6] = [
    Self::UnusedLocals,
    Self::UnusedImports,
    Self::UnusedDefinitions,
    Self::Shadowing,
    Self::Unreachable,
    Self::MissingDocs,
  ];

  /// The lint's key under the `lints` setting.
  fn key(self) -> &'static str {
    match self {
      Self::UnusedLocals => "unusedLocals",
      Self::UnusedImports => "unusedImports",
      Self::UnusedDefinitions => "unusedDefinitions",
      Self::Shadowing => "shadowing",
      Self::Unreachable => "unreachable",
      Self::MissingDocs => "missingDocs",
    }
  }

  fn bit(self) -> u8 {
    1 << self as u8
  }
}

/// The lints switched on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lints(u8);

impl Default for Lints {
  fn default() -> Self {
    let mut on = Self(0);
    for lint in Lint::ALL {
      on.set(lint, lint != Lint::MissingDocs);
    }
    on
  }
}

impl Lints {
  pub(crate) fn is_on(self, lint: Lint) -> bool {
    self.0 & lint.bit() != 0
  }

  fn set(&mut self, lint: Lint, on: bool) {
    if on {
      self.0 |= lint.bit();
    } else {
      self.0 &= !lint.bit();
    }
  }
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

/// Opt-in Pact language extensions (`[language]` in `pact.toml` or client settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Language {
  pub(crate) extended_types: Option<bool>,
  pub(crate) syntax_sugars: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
  pub(crate) lints: Lints,
  pub(crate) inlay_hints: InlayHints,
  pub(crate) code_lens: CodeLens,
  pub(crate) verify: Verify,
  /// Active compilation/analysis target (`None` means manifest target or `"kadena"`).
  pub(crate) target: Option<String>,
  /// Client-supplied opt-in language extension overrides.
  pub(crate) language: Language,
  /// Target read from workspace `pact.toml` `[project].target`, if any.
  pub(crate) manifest_target: Option<String>,
  /// Language extension settings read from workspace `pact.toml` `[language]`, if any.
  pub(crate) manifest_language: Language,
}

impl Default for Config {
  fn default() -> Self {
    Self {
      lints: Lints::default(),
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
      language: Language::default(),
      manifest_target: None,
      manifest_language: Language::default(),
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
    for lint in Lint::ALL {
      if let Some(on) = lints.and_then(|l| l.get(lint.key())).and_then(Value::as_bool) {
        self.lints.set(lint, on);
      }
    }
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
    if let Some(lang) = expanded.get("language") {
      set_opt_bool(
        &mut self.language.extended_types,
        lang,
        &["extendedTypes", "extended-types"],
      );
      set_opt_bool(
        &mut self.language.syntax_sugars,
        lang,
        &["syntaxSugars", "syntax-sugars"],
      );
    }
  }

  /// Loads `[project].target` and `[language]` hints from the first
  /// `pact.toml` found in `roots`.
  pub(crate) fn load_manifest_from_roots(&mut self, roots: &[PathBuf]) {
    for root in roots {
      let manifest = root.join("pact.toml");
      if let Ok(text) = std::fs::read_to_string(&manifest) {
        let (target, language) = parse_manifest_hints(&text);
        self.manifest_target = target;
        self.manifest_language = language;
        return;
      }
    }
    self.manifest_target = None;
    self.manifest_language = Language::default();
  }

  /// Active target identifier, defaulting to [`TargetId::kadena`].
  pub(crate) fn resolved_target_id(&self) -> TargetId {
    let raw = self.target.as_deref().or(self.manifest_target.as_deref());
    match raw.map(str::trim) {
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

  /// Active [`ParseOptions`] derived from target and `[language]` settings.
  pub(crate) fn parse_options(&self) -> ParseOptions {
    let target = self.resolved_target_id();
    let default = matches!(target.as_str(), TargetId::MIDNIGHT | TargetId::KADENA_ZK);
    ParseOptions {
      extended_types: self
        .language
        .extended_types
        .or(self.manifest_language.extended_types)
        .unwrap_or(default),
      syntax_sugars: self
        .language
        .syntax_sugars
        .or(self.manifest_language.syntax_sugars)
        .unwrap_or(default),
    }
  }

  /// Active [`LowerOptions`] derived from target profile and `[language]` settings.
  pub(crate) fn lower_options(&self) -> LowerOptions {
    let parse = self.parse_options();
    let profile = self.target_profile();
    LowerOptions {
      allow_recursion: profile.allow_recursion,
      extended_types: parse.extended_types,
      syntax_sugars: parse.syntax_sugars,
    }
  }
}

fn set_opt_bool(slot: &mut Option<bool>, section: &Value, keys: &[&str]) {
  for key in keys {
    if let Some(val) = section.get(*key) {
      match val {
        Value::Null => *slot = None,
        Value::Bool(b) => *slot = Some(*b),
        _ => {},
      }
      return;
    }
  }
}

/// Lightweight, dependency-free reader for `[project].target` and `[language]`
/// booleans in `pact.toml`.
fn parse_manifest_hints(text: &str) -> (Option<String>, Language) {
  let mut section = "";
  let mut target = None;
  let mut language = Language::default();
  for raw_line in text.lines() {
    let line = strip_toml_comment(raw_line).trim();
    if line.is_empty() {
      continue;
    }
    if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
      section = header.trim();
      continue;
    }
    let Some((key, val)) = line.split_once('=') else {
      continue;
    };
    let key = key.trim();
    let val = val.trim();
    match (section, key) {
      ("project", "target") => {
        if let Some(s) = val.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
          && !s.is_empty()
        {
          target = Some(s.to_owned());
        }
      },
      ("language", "extended-types") => {
        if let Some(b) = parse_toml_bool(val) {
          language.extended_types = Some(b);
        }
      },
      ("language", "syntax-sugars") => {
        if let Some(b) = parse_toml_bool(val) {
          language.syntax_sugars = Some(b);
        }
      },
      _ => {},
    }
  }
  (target, language)
}

fn parse_toml_bool(val: &str) -> Option<bool> {
  match val {
    "true" => Some(true),
    "false" => Some(false),
    _ => None,
  }
}

fn strip_toml_comment(line: &str) -> &str {
  let mut in_quotes = false;
  let mut escaped = false;
  for (idx, ch) in line.char_indices() {
    if in_quotes {
      if escaped {
        escaped = false;
      } else if ch == '\\' {
        escaped = true;
      } else if ch == '"' {
        in_quotes = false;
      }
    } else if ch == '"' {
      in_quotes = true;
    } else if ch == '#' {
      return &line[..idx];
    }
  }
  line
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
    assert!(c.lints.is_on(Lint::MissingDocs));
    assert!(!c.inlay_hints.parameter_names);
    assert!(c.inlay_hints.types);
    c.update(&serde_json::json!({"codeLens": {"run": false}}));
    assert!(!c.code_lens.run && c.code_lens.verify && c.lints.is_on(Lint::MissingDocs));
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
