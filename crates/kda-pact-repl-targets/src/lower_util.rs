//! Checking `.pact` sources inside target runtimes against a live
//! [`Machine`]'s modules and the virtual `zk` standard library.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{Interface, LowerOptions, ModuleData};
use kda_pact_num::Integer;
use kda_pact_repl::check::{
  CheckOptions, DiagnosticKind, Host, Severity, TargetAnalysis, ZkStdlibMode, analyze_with_target,
};
use kda_pact_repl::{TargetErrorKind, TargetRuntimeError};
use kda_pact_target::{DIAG_ZK_TAINT_LEAK, DiagnosticSeverity, TargetId};
use kda_pact_value::ModuleName;
use kda_pact_vm::Machine;

pub(crate) fn int_from_u64(n: u64) -> Integer {
  i64::try_from(n).map_or_else(
    |_| Integer::parse(&n.to_string()).unwrap_or(Integer::ZERO),
    Integer::from,
  )
}

pub(crate) fn int_from_usize(n: usize) -> Integer {
  int_from_u64(u64::try_from(n).unwrap_or(u64::MAX))
}

pub(crate) fn int_from_i128(n: i128) -> Integer {
  i64::try_from(n).map_or_else(
    |_| Integer::parse(&n.to_string()).unwrap_or(Integer::ZERO),
    Integer::from,
  )
}

/// What a target runtime's check of a loaded file sees: the interfaces the
/// runtime itself keeps, then the machine's loaded and stored modules.
struct MachineHost<'m> {
  machine: RefCell<&'m mut Machine>,
  interfaces: &'m BTreeMap<ModuleName, Arc<Interface>>,
}

impl Host for MachineHost<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    if let Some(iface) = self.interfaces.get(name) {
      return Some(ModuleData::Interface(Arc::clone(iface)));
    }
    let mut machine = self.machine.borrow_mut();
    if let Some(stored) = machine.state().loaded.modules.get(name) {
      return Some(stored.module.clone());
    }
    machine
      .db_mut()
      .read_module(name)
      .ok()
      .flatten()
      .map(|(stored, _)| stored.module.clone())
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

/// Checks a `.pact` file a target runtime loads, under the extended
/// language and `target`, the way `pact check --target` does: lowering,
/// type checking, and for targets other than Kadena the target check.
/// Any error refuses the load; privacy leaks refuse it as such.
pub(crate) fn check_pact_file(
  machine: &mut Machine,
  path: &str,
  source: &str,
  target: TargetId,
  interfaces: &BTreeMap<ModuleName, Arc<Interface>>,
) -> Result<TargetAnalysis, TargetRuntimeError> {
  let namespace = machine.state().loaded.namespace.as_ref().map(|ns| ns.name.clone());
  let options = CheckOptions {
    target,
    lower: LowerOptions::extended(),
    zk_stdlib: false,
    zk_stdlib_mode: Some(ZkStdlibMode::Enabled),
  };
  let host = MachineHost {
    machine: RefCell::new(machine),
    interfaces,
  };
  let checked = analyze_with_target(path, source, &host, namespace.as_ref(), &options);
  let errors: Vec<String> = checked
    .analysis
    .diagnostics
    .iter()
    .filter(|d| d.severity == Severity::Error || matches!(d.kind, DiagnosticKind::NotChecked(_)))
    .map(|d| {
      format!(
        "{path}:{}:{}: {}",
        d.span.start.line + 1,
        d.span.start.col + 1,
        d.message
      )
    })
    .collect();
  if !errors.is_empty() {
    return Err(TargetRuntimeError::new(TargetErrorKind::Execution, errors.join("; ")));
  }
  let target_errors = |leaks: bool| -> Vec<String> {
    checked
      .target_diagnostics
      .iter()
      .filter(|d| d.severity == DiagnosticSeverity::Error && (d.code == DIAG_ZK_TAINT_LEAK) == leaks)
      .map(|d| format!("[{}] {}", d.code, d.message))
      .collect()
  };
  let errors = target_errors(false);
  if !errors.is_empty() {
    return Err(TargetRuntimeError::new(TargetErrorKind::Execution, errors.join("; ")));
  }
  let leaks = target_errors(true);
  if !leaks.is_empty() {
    return Err(TargetRuntimeError::new(TargetErrorKind::TaintLeak, leaks.join("; ")));
  }
  Ok(checked)
}
