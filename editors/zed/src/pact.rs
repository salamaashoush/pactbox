use std::fs;

use zed_extension_api::{
  self as zed, CodeLabel, CodeLabelSpan, LanguageServerId, Result,
  lsp::{Completion, CompletionKind, Symbol, SymbolKind},
  serde_json,
  settings::LspSettings,
};

const SERVER: &str = "pact";
const RELEASES: &str = "salamaashoush/kadena-rs";

#[derive(Default)]
struct PactExtension {
  downloaded: Option<String>,
}

/// The release asset that carries `pact` for a platform: the contract in
/// `editors/README.md`.
fn asset_name(os: zed::Os, arch: zed::Architecture) -> Option<String> {
  let arch = match arch {
    zed::Architecture::Aarch64 => "aarch64",
    zed::Architecture::X8664 => "x86_64",
    zed::Architecture::X86 => return None,
  };
  Some(match os {
    zed::Os::Mac => format!("pact-{arch}-apple-darwin.tar.gz"),
    zed::Os::Linux => format!("pact-{arch}-unknown-linux-gnu.tar.gz"),
    zed::Os::Windows => format!("pact-{arch}-pc-windows-msvc.zip"),
  })
}

fn binary_name(os: zed::Os) -> &'static str {
  match os {
    zed::Os::Windows => "pact.exe",
    zed::Os::Mac | zed::Os::Linux => "pact",
  }
}

/// Candidate paths for a `cargo install`ed `pact` binary derived from the
/// user's shell environment (`$CARGO_HOME/bin`, `$HOME/.cargo/bin`,
/// `%USERPROFILE%\.cargo\bin`).
fn cargo_bin_candidates(env: &[(String, String)], os: zed::Os) -> Vec<String> {
  let bin = binary_name(os);
  let sep = if matches!(os, zed::Os::Windows) { "\\" } else { "/" };
  let find = |key: &str| {
    env
      .iter()
      .find(|(k, _)| k.eq_ignore_ascii_case(key))
      .map(|(_, v)| v.trim_end_matches(['/', '\\']).to_owned())
      .filter(|v| !v.is_empty())
  };
  let mut out = Vec::new();
  if let Some(cargo_home) = find("CARGO_HOME") {
    out.push(format!("{cargo_home}{sep}bin{sep}{bin}"));
  }
  if let Some(home) = find("HOME").or_else(|| find("USERPROFILE")) {
    let candidate = format!("{home}{sep}.cargo{sep}bin{sep}{bin}");
    if !out.contains(&candidate) {
      out.push(candidate);
    }
  }
  out
}

impl PactExtension {
  /// The configured binary, else `pact` on the worktree's `PATH`, else a
  /// `cargo install`ed binary in `$CARGO_HOME/bin` or `~/.cargo/bin`, else
  /// the latest release, downloaded once into the extension's directory.
  fn binary(&mut self, id: &LanguageServerId, worktree: &zed::Worktree, configured: Option<String>) -> Result<String> {
    if let Some(path) = configured {
      return Ok(path);
    }
    if let Some(path) = worktree.which("pact") {
      return Ok(path);
    }
    let (os, _) = zed::current_platform();
    for candidate in cargo_bin_candidates(&worktree.shell_env(), os) {
      if fs::metadata(&candidate).is_ok_and(|m| m.is_file()) {
        return Ok(candidate);
      }
    }
    if let Some(path) = &self.downloaded
      && fs::metadata(path).is_ok_and(|m| m.is_file())
    {
      return Ok(path.clone());
    }
    let path = download(id).map_err(|e| {
      format!(
        "`pact` is not on PATH and could not be downloaded ({e}). Install it with `cargo install --git https://github.com/{RELEASES} kda-pact-cli`, or set lsp.pact.binary.path."
      )
    })?;
    self.downloaded = Some(path.clone());
    Ok(path)
  }
}

fn download(id: &LanguageServerId) -> Result<String> {
  let (os, arch) = zed::current_platform();
  let name = asset_name(os, arch).ok_or("no release is built for this platform")?;
  zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::CheckingForUpdate);
  let release = zed::latest_github_release(
    RELEASES,
    zed::GithubReleaseOptions {
      require_assets: true,
      pre_release: false,
    },
  )?;
  let asset = release
    .assets
    .iter()
    .find(|a| a.name == name)
    .ok_or_else(|| format!("release {} has no asset {name}", release.version))?;
  let dir = format!("pact-{}", release.version);
  let binary = format!("{dir}/{}", binary_name(os));
  if !fs::metadata(&binary).is_ok_and(|m| m.is_file()) {
    zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::Downloading);
    let kind = match os {
      zed::Os::Windows => zed::DownloadedFileType::Zip,
      zed::Os::Mac | zed::Os::Linux => zed::DownloadedFileType::GzipTar,
    };
    zed::download_file(&asset.download_url, &dir, kind)?;
    zed::make_file_executable(&binary)?;
    // Earlier versions are no longer run.
    for entry in fs::read_dir(".").map_err(|e| e.to_string())?.flatten() {
      if entry.file_name().to_str() != Some(dir.as_str()) {
        fs::remove_dir_all(entry.path()).ok();
      }
    }
  }
  zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::None);
  Ok(binary)
}

fn completion_label(completion: Completion) -> Option<CodeLabel> {
  let name = &completion.label;
  let (prefix, code) = match completion.kind? {
    CompletionKind::Function | CompletionKind::Method => ("(defun ", format!("(defun {name} ())")),
    CompletionKind::Event => ("(defcap ", format!("(defcap {name} ())")),
    CompletionKind::Module => ("(module ", format!("(module {name} G)")),
    CompletionKind::Interface => ("(interface ", format!("(interface {name})")),
    CompletionKind::Struct | CompletionKind::TypeParameter => ("(defschema ", format!("(defschema {name})")),
    CompletionKind::Constant => ("(defconst ", format!("(defconst {name} 0)")),
    CompletionKind::Keyword => ("(", format!("({name})")),
    CompletionKind::Field => ("{ ", format!("{{ \"{name}\": 0 }}")),
    CompletionKind::Variable => ("(let ((", format!("(let (({name} 0)) {name})")),
    _ => return None,
  };
  let start = if matches!(completion.kind, Some(CompletionKind::Field)) {
    prefix.len() + 1
  } else {
    prefix.len()
  };
  let end = start + name.len();
  let mut spans = vec![CodeLabelSpan::code_range(start..end)];
  if let Some(detail) = completion.detail.as_deref().filter(|d| !d.is_empty()) {
    spans.push(CodeLabelSpan::literal("  ", None));
    spans.push(CodeLabelSpan::literal(detail, Some("comment".to_owned())));
  }
  Some(CodeLabel {
    code,
    spans,
    filter_range: (0..name.len()).into(),
  })
}

fn symbol_label(symbol: Symbol) -> Option<CodeLabel> {
  let name = &symbol.name;
  let (keyword, code) = match symbol.kind {
    SymbolKind::Module => ("module", format!("(module {name} G)")),
    SymbolKind::Interface => ("interface", format!("(interface {name})")),
    SymbolKind::Function | SymbolKind::Method => ("defun", format!("(defun {name} ())")),
    SymbolKind::Event => ("defcap", format!("(defcap {name} ())")),
    SymbolKind::Struct => ("defschema", format!("(defschema {name})")),
    SymbolKind::Constant => ("defconst", format!("(defconst {name} 0)")),
    SymbolKind::Variable => ("deftable", format!("(deftable {name})")),
    _ => return None,
  };
  let kw_start = 1;
  let kw_end = kw_start + keyword.len();
  let name_start = kw_end + 1;
  let name_end = name_start + name.len();
  Some(CodeLabel {
    code,
    spans: vec![
      CodeLabelSpan::code_range(kw_start..kw_end),
      CodeLabelSpan::literal(" ", None),
      CodeLabelSpan::code_range(name_start..name_end),
    ],
    filter_range: (keyword.len() + 1..keyword.len() + 1 + name.len()).into(),
  })
}

impl zed::Extension for PactExtension {
  fn new() -> Self {
    Self::default()
  }

  fn language_server_command(&mut self, id: &LanguageServerId, worktree: &zed::Worktree) -> Result<zed::Command> {
    let binary = LspSettings::for_worktree(SERVER, worktree)
      .ok()
      .and_then(|settings| settings.binary);
    let command = self.binary(id, worktree, binary.as_ref().and_then(|b| b.path.clone()))?;
    let args = binary
      .as_ref()
      .and_then(|b| b.arguments.clone())
      .unwrap_or_else(|| vec!["lsp".to_string()]);
    let mut env = worktree.shell_env();
    if let Some(extra) = binary.and_then(|b| b.env) {
      env.extend(extra);
    }
    Ok(zed::Command { command, args, env })
  }

  fn language_server_workspace_configuration(
    &mut self,
    _id: &LanguageServerId,
    worktree: &zed::Worktree,
  ) -> Result<Option<serde_json::Value>> {
    let settings = LspSettings::for_worktree(SERVER, worktree)
      .ok()
      .and_then(|s| s.settings)
      .unwrap_or_else(|| serde_json::json!({}));
    Ok(Some(serde_json::json!({ "pact": settings })))
  }

  fn label_for_completion(&self, _id: &LanguageServerId, completion: Completion) -> Option<CodeLabel> {
    completion_label(completion)
  }

  fn label_for_symbol(&self, _id: &LanguageServerId, symbol: Symbol) -> Option<CodeLabel> {
    symbol_label(symbol)
  }
}

zed::register_extension!(PactExtension);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn asset_names_follow_the_release_contract() {
    use zed::{Architecture as A, Os};
    assert_eq!(
      asset_name(Os::Mac, A::Aarch64).unwrap(),
      "pact-aarch64-apple-darwin.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Mac, A::X8664).unwrap(),
      "pact-x86_64-apple-darwin.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Linux, A::X8664).unwrap(),
      "pact-x86_64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Linux, A::Aarch64).unwrap(),
      "pact-aarch64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Windows, A::X8664).unwrap(),
      "pact-x86_64-pc-windows-msvc.zip"
    );
    assert_eq!(asset_name(Os::Linux, A::X86), None);
  }

  #[test]
  fn cargo_bin_candidates_checks_cargo_home_and_home() {
    let env = vec![
      ("CARGO_HOME".to_owned(), "/opt/cargo/".to_owned()),
      ("HOME".to_owned(), "/Users/dev".to_owned()),
    ];
    assert_eq!(
      cargo_bin_candidates(&env, zed::Os::Mac),
      vec!["/opt/cargo/bin/pact", "/Users/dev/.cargo/bin/pact"]
    );
    let win_env = vec![("USERPROFILE".to_owned(), r"C:\Users\dev".to_owned())];
    assert_eq!(
      cargo_bin_candidates(&win_env, zed::Os::Windows),
      vec![r"C:\Users\dev\.cargo\bin\pact.exe"]
    );
  }

  #[test]
  fn completion_and_symbol_labels_slice_valid_code_ranges() {
    let comp = completion_label(Completion {
      label: "transfer".to_owned(),
      label_details: None,
      detail: Some("(string, string, decimal) -> string".to_owned()),
      kind: Some(CompletionKind::Function),
      insert_text_format: None,
    })
    .unwrap();
    assert!(comp.code.contains("(defun transfer ())"));
    assert_eq!(comp.spans.len(), 3);

    let sym = symbol_label(Symbol {
      kind: SymbolKind::Module,
      name: "coin".to_owned(),
    })
    .unwrap();
    assert_eq!(sym.code, "(module coin G)");
    assert_eq!(sym.spans.len(), 3);
  }
}
