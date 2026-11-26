use zed_extension_api::{self as zed, LanguageServerId, Result, serde_json, settings::LspSettings};

const SERVER: &str = "pact";

struct PactExtension;

impl zed::Extension for PactExtension {
  fn new() -> Self {
    Self
  }

  fn language_server_command(&mut self, _id: &LanguageServerId, worktree: &zed::Worktree) -> Result<zed::Command> {
    let binary = LspSettings::for_worktree(SERVER, worktree)
      .ok()
      .and_then(|settings| settings.binary);
    let configured = binary.as_ref().and_then(|b| b.path.clone());
    let command = configured
      .or_else(|| worktree.which("pact"))
      .ok_or("`pact` was not found on PATH. Install it with `cargo install --path crates/kda-pact-cli`, or set lsp.pact.binary.path.")?;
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
}

zed::register_extension!(PactExtension);
