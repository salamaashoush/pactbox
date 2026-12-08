//! Shell environment setup (`pactup env --use-on-cd`), profile configuration,
//! and completion scripts.

use std::fs;
use std::path::{Path, PathBuf};

const BLOCK_START: &str = "# >>> pactup >>>";
const BLOCK_END: &str = "# <<< pactup <<<";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
  Bash,
  Zsh,
  Fish,
  Pwsh,
}

impl Shell {
  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    match name.trim().to_ascii_lowercase().as_str() {
      "bash" => Some(Self::Bash),
      "zsh" => Some(Self::Zsh),
      "fish" => Some(Self::Fish),
      "powershell" | "pwsh" => Some(Self::Pwsh),
      _ => None,
    }
  }

  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Bash => "bash",
      Self::Zsh => "zsh",
      Self::Fish => "fish",
      Self::Pwsh => "pwsh",
    }
  }

  #[must_use]
  pub fn detect() -> Self {
    if let Ok(shell) = std::env::var("SHELL") {
      if shell.ends_with("zsh") {
        return Self::Zsh;
      }
      if shell.ends_with("fish") {
        return Self::Fish;
      }
      if shell.ends_with("bash") {
        return Self::Bash;
      }
    }
    if cfg!(windows) { Self::Pwsh } else { Self::Bash }
  }

  /// Candidate shell profile files for this shell in the user's home directory.
  #[must_use]
  pub fn profile_paths(self) -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
      return Vec::new();
    };
    match self {
      Self::Zsh => {
        let base = std::env::var_os("ZDOTDIR").map_or(home, PathBuf::from);
        vec![base.join(".zshrc")]
      },
      Self::Bash => {
        let mut paths = vec![home.join(".bashrc")];
        if cfg!(target_os = "macos") {
          let bash_profile = home.join(".bash_profile");
          if bash_profile.exists() {
            paths.push(bash_profile);
          } else {
            paths.push(home.join(".profile"));
          }
        } else {
          let profile = home.join(".profile");
          if profile.exists() {
            paths.push(profile);
          }
        }
        paths
      },
      Self::Fish => {
        let config_home = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        vec![config_home.join("fish").join("config.fish")]
      },
      Self::Pwsh => {
        if let Ok(profile) = std::env::var("PROFILE")
          && !profile.trim().is_empty()
        {
          return vec![PathBuf::from(profile)];
        }
        vec![
          home
            .join("Documents")
            .join("PowerShell")
            .join("Microsoft.PowerShell_profile.ps1"),
        ]
      },
    }
  }

  /// Command the user can run in their current shell to activate `root` immediately.
  #[must_use]
  pub fn source_hint(self, root: &Path) -> String {
    match self {
      Self::Bash | Self::Zsh => format!(". \"{}/env\"", root.display()),
      Self::Fish => format!("source \"{}/env.fish\"", root.display()),
      Self::Pwsh => format!(". \"{}\\env.ps1\"", root.display()),
    }
  }
}

/// Emits shell initialization code putting `bin_dir` on `PATH` and optionally
/// installing a directory-change hook that runs `pactup use --silent-if-unchanged`.
#[must_use]
pub fn env_script(shell: Shell, root: &Path, bin_dir: &Path, use_on_cd: bool) -> String {
  let root_s = root.display();
  let bin_s = bin_dir.display();
  match shell {
    Shell::Bash => {
      let mut out = format!(
        "export PACTUP_DIR=\"{root_s}\"\n\
         case \":$PATH:\" in\n\
         \x20 *\":{bin_s}:\"*) ;;\n\
         \x20 *) export PATH=\"{bin_s}:$PATH\" ;;\n\
         esac\n"
      );
      if use_on_cd {
        out.push_str(
          "__pactup_use_if_file() {\n\
           \x20 if [[ -f pact.toml || -f .pact-version || -f .pactrc || -f package.json ]]; then\n\
           \x20   pactup use --silent-if-unchanged\n\
           \x20 fi\n\
           }\n\
           cd() {\n\
           \x20 builtin cd \"$@\" && __pactup_use_if_file\n\
           }\n\
           __pactup_use_if_file\n",
        );
      }
      out
    },
    Shell::Zsh => {
      let mut out = format!(
        "export PACTUP_DIR=\"{root_s}\"\n\
         case \":$PATH:\" in\n\
         \x20 *\":{bin_s}:\"*) ;;\n\
         \x20 *) export PATH=\"{bin_s}:$PATH\" ;;\n\
         esac\n"
      );
      if use_on_cd {
        out.push_str(
          "autoload -U add-zsh-hook\n\
           _pactup_autoload_hook() {\n\
           \x20 if [[ -f pact.toml || -f .pact-version || -f .pactrc || -f package.json ]]; then\n\
           \x20   pactup use --silent-if-unchanged\n\
           \x20 fi\n\
           }\n\
           add-zsh-hook chpwd _pactup_autoload_hook\n\
           _pactup_autoload_hook\n",
        );
      }
      out
    },
    Shell::Fish => {
      let mut out = format!("set -gx PACTUP_DIR \"{root_s}\"\nfish_add_path -p \"{bin_s}\"\n");
      if use_on_cd {
        out.push_str(
          "function _pactup_autoload_hook --on-variable PWD --description 'Switch pact version on directory change'\n\
           \x20 if test -f pact.toml -o -f .pact-version -o -f .pactrc -o -f package.json\n\
           \x20   pactup use --silent-if-unchanged\n\
           \x20 end\n\
           end\n\
           _pactup_autoload_hook\n",
        );
      }
      out
    },
    Shell::Pwsh => {
      let mut out = format!(
        "$env:PACTUP_DIR = \"{root_s}\"\n\
         if (-not ($env:PATH -split ';' | Where-Object {{ $_ -eq \"{bin_s}\" }})) {{\n\
         \x20 $env:PATH = \"{bin_s};$env:PATH\"\n\
         }}\n"
      );
      if use_on_cd {
        out.push_str(
          "function Set-LocationWithPactup {\n\
           \x20 param([string]$Path)\n\
           \x20 Microsoft.PowerShell.Management\\Set-Location $Path\n\
           \x20 if ((Test-Path pact.toml) -or (Test-Path .pact-version) -or (Test-Path .pactrc) -or (Test-Path package.json)) {\n\
           \x20   pactup use --silent-if-unchanged\n\
           \x20 }\n\
           }\n\
           Set-Alias -Name cd -Value Set-LocationWithPactup -Option AllScope -Force\n",
        );
      }
      out
    },
  }
}

/// Generates the universal POSIX `env` file (`~/.pactup/env`) compatible with
/// `sh`, `bash`, and `zsh` (similar to `~/.cargo/env`).
#[must_use]
pub fn posix_env_file(root: &Path, bin_dir: &Path, use_on_cd: bool) -> String {
  let root_s = root.display();
  let bin_s = bin_dir.display();
  let mut out = format!(
    "# PactBox shell setup (generated by pactup)\n\
     export PACTUP_DIR=\"{root_s}\"\n\
     case \":$PATH:\" in\n\
     \x20 *\":{bin_s}:\"*) ;;\n\
     \x20 *) export PATH=\"{bin_s}:$PATH\" ;;\n\
     esac\n"
  );
  if use_on_cd {
    out.push_str(
      "if [ -n \"${ZSH_VERSION:-}\" ]; then\n\
       \x20 autoload -U add-zsh-hook\n\
       \x20 _pactup_autoload_hook() {\n\
       \x20   if [ -f pact.toml ] || [ -f .pact-version ] || [ -f .pactrc ] || [ -f package.json ]; then\n\
       \x20     pactup use --silent-if-unchanged\n\
       \x20   fi\n\
       \x20 }\n\
       \x20 add-zsh-hook chpwd _pactup_autoload_hook\n\
       \x20 _pactup_autoload_hook\n\
       elif [ -n \"${BASH_VERSION:-}\" ]; then\n\
       \x20 __pactup_use_if_file() {\n\
       \x20   if [ -f pact.toml ] || [ -f .pact-version ] || [ -f .pactrc ] || [ -f package.json ]; then\n\
       \x20     pactup use --silent-if-unchanged\n\
       \x20   fi\n\
       \x20 }\n\
       \x20 cd() {\n\
       \x20   builtin cd \"$@\" && __pactup_use_if_file\n\
       \x20 }\n\
       \x20 __pactup_use_if_file\n\
       fi\n",
    );
  }
  out
}

/// Writes `<root>/env`, `<root>/env.fish`, and `<root>/env.ps1`.
///
/// # Errors
///
/// Filesystem error creating `root` or writing env files.
pub fn write_env_files(root: &Path, bin_dir: &Path, use_on_cd: bool) -> Result<(), String> {
  fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
  let posix_path = root.join("env");
  fs::write(&posix_path, posix_env_file(root, bin_dir, use_on_cd))
    .map_err(|e| format!("{}: {e}", posix_path.display()))?;

  let fish_path = root.join("env.fish");
  fs::write(&fish_path, env_script(Shell::Fish, root, bin_dir, use_on_cd))
    .map_err(|e| format!("{}: {e}", fish_path.display()))?;

  let pwsh_path = root.join("env.ps1");
  fs::write(&pwsh_path, env_script(Shell::Pwsh, root, bin_dir, use_on_cd))
    .map_err(|e| format!("{}: {e}", pwsh_path.display()))?;

  Ok(())
}

/// Returns the managed profile snippet for `shell` pointing to `root`.
#[must_use]
pub fn profile_snippet(shell: Shell, root: &Path) -> String {
  let root_s = root.display();
  let body = match shell {
    Shell::Bash | Shell::Zsh => format!("[ -f \"{root_s}/env\" ] && . \"{root_s}/env\""),
    Shell::Fish => format!("test -f \"{root_s}/env.fish\"; and source \"{root_s}/env.fish\""),
    Shell::Pwsh => format!("if (Test-Path \"{root_s}\\env.ps1\") {{ . \"{root_s}\\env.ps1\" }}"),
  };
  format!("{BLOCK_START}\n{body}\n{BLOCK_END}\n")
}

/// Idempotently inserts or replaces the managed `# >>> pactup >>>` block in `path`.
///
/// # Errors
///
/// Filesystem error reading or writing `path`.
pub fn upsert_profile_block(path: &Path, block: &str) -> Result<(), String> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
  }
  let existing = if path.is_file() {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
  } else {
    String::new()
  };

  let cleaned = strip_managed_block(&existing);
  let mut updated = cleaned;
  if !updated.is_empty() && !updated.ends_with('\n') {
    updated.push('\n');
  }
  if !updated.is_empty() && !updated.ends_with("\n\n") {
    updated.push('\n');
  }
  updated.push_str(block);

  fs::write(path, updated).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes the managed `# >>> pactup >>>` block from `path` if present.
/// Returns `Ok(true)` if the file was modified.
///
/// # Errors
///
/// Filesystem error reading or writing `path`.
pub fn remove_profile_block(path: &Path) -> Result<bool, String> {
  if !path.is_file() {
    return Ok(false);
  }
  let existing = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  if !existing.contains(BLOCK_START) {
    return Ok(false);
  }
  let cleaned = strip_managed_block(&existing);
  fs::write(path, cleaned).map_err(|e| format!("{}: {e}", path.display()))?;
  Ok(true)
}

fn strip_managed_block(content: &str) -> String {
  let mut out = Vec::new();
  let mut inside = false;
  for line in content.lines() {
    if line.trim() == BLOCK_START {
      inside = true;
      continue;
    }
    if inside {
      if line.trim() == BLOCK_END {
        inside = false;
      }
      continue;
    }
    out.push(line);
  }
  while out.last().is_some_and(|l| l.trim().is_empty()) {
    out.pop();
  }
  if out.is_empty() {
    String::new()
  } else {
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
  }
}

/// Writes env files and patches shell profile files for `shell`.
/// Returns the paths that were updated.
///
/// # Errors
///
/// Filesystem error writing env files or shell profiles.
pub fn configure_shell_profile(
  shell: Shell,
  root: &Path,
  bin_dir: &Path,
  use_on_cd: bool,
) -> Result<Vec<PathBuf>, String> {
  write_env_files(root, bin_dir, use_on_cd)?;
  let block = profile_snippet(shell, root);
  let mut touched = Vec::new();
  for path in shell.profile_paths() {
    upsert_profile_block(&path, &block)?;
    touched.push(path);
  }
  Ok(touched)
}

/// Removes managed `pactup` blocks from all standard shell profile locations.
///
/// # Errors
///
/// Filesystem error updating a shell profile.
pub fn remove_all_shell_profiles() -> Result<Vec<PathBuf>, String> {
  let mut touched = Vec::new();
  let mut seen = Vec::new();
  for shell in [Shell::Zsh, Shell::Bash, Shell::Fish, Shell::Pwsh] {
    for path in shell.profile_paths() {
      if seen.contains(&path) {
        continue;
      }
      seen.push(path.clone());
      if remove_profile_block(&path)? {
        touched.push(path);
      }
    }
  }
  Ok(touched)
}

/// Emits subcommand completion script for `shell`.
#[must_use]
pub fn completions_script(shell: Shell) -> &'static str {
  match shell {
    Shell::Bash => {
      "_pactup_completions() {\n\
       \x20 local cur=\"${COMP_WORDS[COMP_CWORD]}\"\n\
       \x20 if [[ $COMP_CWORD -eq 1 ]]; then\n\
       \x20   COMPREPLY=( $(compgen -W \"init setup install update upgrade show status use default alias unalias ls ls-remote current which exec env uninstall self completions\" -- \"$cur\") )\n\
       \x20 fi\n\
       }\n\
       complete -F _pactup_completions pactup\n"
    },
    Shell::Zsh => {
      "#compdef pactup\n\
       _pactup() {\n\
       \x20 local -a commands=(\n\
       \x20   'init:Run the interactive PactBox setup wizard'\n\
       \x20   'setup:Alias for init'\n\
       \x20   'install:Install a release version (one tool or --all)'\n\
       \x20   'update:Update installed tools and pactup to the latest release'\n\
       \x20   'upgrade:Alias for update'\n\
       \x20   'show:Show installed and active toolchain status'\n\
       \x20   'status:Alias for show'\n\
       \x20   'use:Switch active version'\n\
       \x20   'default:Set default version'\n\
       \x20   'alias:Create a version alias'\n\
       \x20   'unalias:Remove a version alias'\n\
       \x20   'ls:List installed versions'\n\
       \x20   'ls-remote:List available remote releases'\n\
       \x20   'current:Print active version'\n\
       \x20   'which:Print active binary path'\n\
       \x20   'exec:Run a command with a specific version'\n\
       \x20   'env:Print shell initialization script'\n\
       \x20   'uninstall:Remove an installed version'\n\
       \x20   'self:Update or uninstall pactup itself'\n\
       \x20   'completions:Print shell completion script'\n\
       \x20 )\n\
       \x20 _describe 'command' commands\n\
       }\n\
       compdef _pactup pactup\n"
    },
    Shell::Fish => {
      "complete -c pactup -f -n '__fish_use_subcommand' -a 'init setup install update upgrade show status use default alias unalias ls ls-remote current which exec env uninstall self completions'\n"
    },
    Shell::Pwsh => {
      "Register-ArgumentCompleter -Native -CommandName pactup -ScriptBlock {\n\
       \x20 param($wordToComplete)\n\
       \x20 @('init','setup','install','update','upgrade','show','status','use','default','alias','unalias','ls','ls-remote','current','which','exec','env','uninstall','self','completions') | Where-Object { $_ -like \"$wordToComplete*\" }\n\
       }\n"
    },
  }
}
