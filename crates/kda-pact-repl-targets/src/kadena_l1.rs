//! Kadena L1 target runtime (`--target kadena`).
//!
//! Zero overhead for standard Pact 5.4.1 `.pact` files (`LoadAction::Standard`).
//! Extended `.pact` files (`defcircuit`, `defledger`, `definit`, `defenum`,
//! extended types, syntax sugars) are lowered via [`kda_pact_target::emit_kadena`]
//! into strict Pact 5.4.1 so `pact test --target kadena` exercises the exact
//! mainnet-deployable bytecode, boundary guards, and `__pact_init` sentinel.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use kda_pact_ir::{Def, LowerOptions, ModuleData, SourceName, SourceText};
use kda_pact_repl::{
  AuditPolicy, AuditSummary, LoadAction, ReplTargetRuntime, TargetErrorKind, TargetRuntimeError, TargetRuntimeOptions,
};
use kda_pact_syntax::ast::SourceFile;
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse};
use kda_pact_target::emit_kadena::{DeployFooterMode, emit_kadena_module_with_footer, parse_and_detect_extended};
use kda_pact_target::{ArtifactContent, TargetId};
use kda_pact_value::{Field, ModuleName, Object, PactValue};
use kda_pact_vm::Machine;

use crate::lower_util::lower_pact_file;

/// Kadena L1 REPL target runtime.
#[derive(Debug)]
pub struct KadenaL1Runtime {
  target: TargetId,
  options: TargetRuntimeOptions,
  env_data: PactValue,
  init_data: Option<PactValue>,
}

impl KadenaL1Runtime {
  /// Creates a new Kadena L1 runtime configured with `options`.
  #[must_use]
  pub fn new(options: TargetRuntimeOptions) -> Self {
    Self {
      target: TargetId::kadena(),
      options,
      env_data: PactValue::Object(Arc::new(Object::default())),
      init_data: None,
    }
  }

  fn choose_footer_mode(m: &Machine, module: &kda_pact_ir::Module) -> DeployFooterMode {
    let data = &m.tx_env().data;
    let obj = match data {
      PactValue::Object(o) => Some(o.as_ref()),
      _ => None,
    };
    let has_upgrade = obj.is_some_and(|o| o.get("upgrade").is_some());
    let init_params = module
      .extended
      .constructor
      .as_deref()
      .and_then(|name| module.extended.fn_types.get(name))
      .map(|ft| ft.params.as_slice())
      .unwrap_or_default();
    let all_params_present = init_params
      .iter()
      .all(|(param, _)| obj.is_some_and(|o| o.get(param.as_ref()).is_some()));

    if !all_params_present {
      DeployFooterMode::ReplTablesOnly
    } else if has_upgrade {
      DeployFooterMode::Standard
    } else {
      DeployFooterMode::ReplAutoInit
    }
  }
}

impl ReplTargetRuntime for KadenaL1Runtime {
  fn target_id(&self) -> &TargetId {
    &self.target
  }

  fn on_load_pact(&mut self, m: &mut Machine, path: &str, source: &str) -> Result<LoadAction, TargetRuntimeError> {
    if self.options.language == ParseOptions::default() {
      return Ok(LoadAction::Standard);
    }
    let (parsed, uses_extended) = parse_and_detect_extended(source, Entry::Program);
    if !uses_extended {
      return Ok(LoadAction::Standard);
    }

    let lowered = lower_pact_file(m, path, source, &parsed, LowerOptions::extended(), &BTreeMap::new())?;
    if lowered.modules.is_empty() {
      return Ok(LoadAction::Standard);
    }

    let mut emitted_chunks = Vec::with_capacity(lowered.modules.len());
    for module in &lowered.modules {
      let mode = Self::choose_footer_mode(m, module);
      let artifact = emit_kadena_module_with_footer(source, &parsed, module, mode).map_err(|diags| {
        let msg = diags
          .iter()
          .map(|d| format!("[{}] {}", d.code, d.message))
          .collect::<Vec<_>>()
          .join("; ");
        TargetRuntimeError::new(TargetErrorKind::Execution, msg)
      })?;
      if let ArtifactContent::Text(text) = artifact.content {
        emitted_chunks.push(text);
      }
    }

    Ok(LoadAction::RewriteSource {
      source: emitted_chunks.join("\n\n"),
      virtual_name: format!("{path}#kadena-l1"),
    })
  }

  fn deploy_contract(
    &mut self,
    m: &mut Machine,
    module: &ModuleName,
    args: &[PactValue],
  ) -> Result<PactValue, TargetRuntimeError> {
    let has_init = module_has_init(m, module)?;
    if !has_init {
      return Ok(PactValue::String(format!("Deployed {module}").into()));
    }
    let mut call_src = format!("({module}.init");
    for arg in args {
      call_src.push(' ');
      render_pact_literal(arg, &mut call_src)?;
    }
    call_src.push(')');

    let parsed = parse(&call_src, Entry::Repl);
    if let Some(err) = parsed.consensus_error() {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!(
          "deploy-contract failed to build init call: {}",
          err.message(&call_src, &parsed.tokens)
        ),
      ));
    }
    let lines = LineIndex::new(&call_src);
    let src_name = SourceName::new("(deploy-contract)");
    let src_text = SourceText {
      name: &src_name,
      text: &call_src,
      lines: &lines,
    };
    let mut last = PactValue::Unit;
    for item in SourceFile::new(&call_src, &parsed).items() {
      let val = m
        .run_item(item, src_text)
        .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;
      last = val.to_pact_value();
    }
    Ok(last)
  }

  fn on_env_data(&mut self, data: &PactValue) {
    self.env_data = data.clone();
  }

  fn set_init_data(&mut self, data: &PactValue) -> Result<(), TargetRuntimeError> {
    self.init_data = Some(data.clone());
    Ok(())
  }

  fn set_caller(&mut self, _caller_hex: &str) -> Result<(), TargetRuntimeError> {
    Ok(())
  }

  fn set_privacy_audit(&mut self, policy: AuditPolicy) -> Result<(), TargetRuntimeError> {
    self.options.privacy_audit = policy;
    Ok(())
  }

  fn audit_module(&self, module: &ModuleName, _fn_name: Option<&str>) -> Result<AuditSummary, TargetRuntimeError> {
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("clean".into()), PactValue::Bool(true)),
      (Field("findings".into()), PactValue::List(Arc::from([]))),
    ])));
    Ok(AuditSummary {
      target: self.target.to_string(),
      module: module.to_string(),
      clean: true,
      findings: Vec::new(),
      raw,
    })
  }

  fn reset(&mut self) {
    self.env_data = PactValue::Object(Arc::new(Object::default()));
    self.init_data = None;
  }
}

fn module_has_init(m: &mut Machine, module: &ModuleName) -> Result<bool, TargetRuntimeError> {
  let stored = if let Some(s) = m.state().loaded.modules.get(module) {
    Some(Arc::clone(s))
  } else {
    m.db_mut()
      .read_module(module)
      .map_err(|e| TargetRuntimeError::new(TargetErrorKind::Execution, format!("database error: {e:?}")))?
      .map(|(s, _)| s)
  };
  let Some(stored) = stored else {
    return Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("module `{module}` is not loaded"),
    ));
  };
  let ModuleData::Module(ir) = &stored.module else {
    return Ok(false);
  };
  Ok(
    ir.defs
      .iter()
      .any(|d| matches!(d, Def::Defun(f) if f.spec.name.as_ref() == "init")),
  )
}

fn render_pact_literal(val: &PactValue, out: &mut String) -> Result<(), TargetRuntimeError> {
  match val {
    PactValue::String(s) => {
      out.push('"');
      for ch in s.chars() {
        match ch {
          '\\' => out.push_str("\\\\"),
          '"' => out.push_str("\\\""),
          '\n' => out.push_str("\\n"),
          '\t' => out.push_str("\\t"),
          '\r' => out.push_str("\\r"),
          other => out.push(other),
        }
      }
      out.push('"');
      Ok(())
    },
    PactValue::Integer(i) => {
      let _ = write!(out, "{i}");
      Ok(())
    },
    PactValue::Decimal(d) => {
      let _ = write!(out, "{d}");
      Ok(())
    },
    PactValue::Bool(b) => {
      out.push_str(if *b { "true" } else { "false" });
      Ok(())
    },
    PactValue::List(items) => {
      out.push('[');
      for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
          out.push(' ');
        }
        render_pact_literal(item, out)?;
      }
      out.push(']');
      Ok(())
    },
    PactValue::Object(obj) => {
      out.push('{');
      for (idx, (Field(k), v)) in obj.iter().enumerate() {
        if idx > 0 {
          out.push_str(", ");
        }
        render_pact_literal(&PactValue::String(k.clone()), out)?;
        out.push_str(": ");
        render_pact_literal(v, out)?;
      }
      out.push('}');
      Ok(())
    },
    PactValue::ModRef(mr) => {
      let _ = write!(out, "{}", mr.module);
      Ok(())
    },
    PactValue::Time(t) => {
      let _ = write!(out, "(time \"{}\")", t.format("%Y-%m-%dT%H:%M:%SZ"));
      Ok(())
    },
    PactValue::Unit => {
      out.push_str("()");
      Ok(())
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("cannot pass `{other}` to deploy-contract on kadena target"),
    )),
  }
}
