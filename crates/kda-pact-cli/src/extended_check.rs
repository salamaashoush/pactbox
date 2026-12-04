//! The check pipeline under the extended language, for `pact check`,
//! `pact build` and `pact zk`.

use std::path::Path;

use kda_pact_ir::LowerOptions;
use kda_pact_repl::check::{CheckOptions, Host, TargetAnalysis, ZkStdlibMode, analyze_parsed_with_target};
use kda_pact_syntax::{Entry, Parse, ParseOptions, parse_with};
use kda_pact_target::TargetId;

pub(crate) use kda_pact_target::emit_kadena::parse_and_detect_extended;

fn options(target: &TargetId, zk_stdlib_mode: ZkStdlibMode) -> CheckOptions {
  CheckOptions {
    target: target.clone(),
    lower: LowerOptions::extended(),
    zk_stdlib: false,
    zk_stdlib_mode: Some(zk_stdlib_mode),
  }
}

pub(crate) fn analyze_extended(
  file_name: &str,
  source: &str,
  host: &dyn Host,
  target: &TargetId,
  zk_stdlib_mode: ZkStdlibMode,
) -> (Parse, TargetAnalysis) {
  let entry = if Path::new(file_name).extension().is_some_and(|e| e == "pact") {
    Entry::Program
  } else {
    Entry::Repl
  };
  let parsed = parse_with(source, entry, ParseOptions::extended());
  let analysis = analyze_extended_parsed(file_name, source, &parsed, host, target, zk_stdlib_mode);
  (parsed, analysis)
}

pub(crate) fn analyze_extended_parsed(
  file_name: &str,
  source: &str,
  parsed: &Parse,
  host: &dyn Host,
  target: &TargetId,
  zk_stdlib_mode: ZkStdlibMode,
) -> TargetAnalysis {
  analyze_parsed_with_target(file_name, source, parsed, host, None, &options(target, zk_stdlib_mode))
}
