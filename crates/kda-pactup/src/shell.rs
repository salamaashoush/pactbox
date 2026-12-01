//! Shell environment setup (`pactup env --use-on-cd`) and completion scripts.

use std::path::Path;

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
    match name.to_ascii_lowercase().as_str() {
      "bash" => Some(Self::Bash),
      "zsh" => Some(Self::Zsh),
      "fish" => Some(Self::Fish),
      "powershell" | "pwsh" => Some(Self::Pwsh),
      _ => None,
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
}

/// Emits shell initialization code putting `bin_dir` on `PATH` and optionally
/// installing a directory-change hook that runs `pactup use --silent-if-unchanged`.
#[must_use]
pub fn env_script(shell: Shell, root: &Path, bin_dir: &Path, use_on_cd: bool) -> String {
  let root_s = root.display();
  let bin_s = bin_dir.display();
  match shell {
    Shell::Bash => {
      let mut out = format!("export PACTUP_DIR=\"{root_s}\"\nexport PATH=\"{bin_s}:$PATH\"\n");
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
      let mut out = format!("export PACTUP_DIR=\"{root_s}\"\nexport PATH=\"{bin_s}:$PATH\"\n");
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
      let mut out = format!("$env:PACTUP_DIR = \"{root_s}\"\n$env:PATH = \"{bin_s};$env:PATH\"\n");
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

/// Emits basic subcommand completion script for `shell`.
#[must_use]
pub fn completions_script(shell: Shell) -> &'static str {
  match shell {
    Shell::Bash => {
      "_pactup_completions() {\n\
       \x20 local cur=\"${COMP_WORDS[COMP_CWORD]}\"\n\
       \x20 if [[ $COMP_CWORD -eq 1 ]]; then\n\
       \x20   COMPREPLY=( $(compgen -W \"install use default alias unalias ls ls-remote current which exec env uninstall completions\" -- \"$cur\") )\n\
       \x20 fi\n\
       }\n\
       complete -F _pactup_completions pactup\n"
    },
    Shell::Zsh => {
      "#compdef pactup\n\
       _pactup() {\n\
       \x20 local -a commands=(\n\
       \x20   'install:Install a release version'\n\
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
       \x20   'completions:Print shell completion script'\n\
       \x20 )\n\
       \x20 _describe 'command' commands\n\
       }\n\
       compdef _pactup pactup\n"
    },
    Shell::Fish => {
      "complete -c pactup -f -n '__fish_use_subcommand' -a 'install use default alias unalias ls ls-remote current which exec env uninstall completions'\n"
    },
    Shell::Pwsh => {
      "Register-ArgumentCompleter -Native -CommandName pactup -ScriptBlock {\n\
       \x20 param($wordToComplete)\n\
       \x20 @('install','use','default','alias','unalias','ls','ls-remote','current','which','exec','env','uninstall','completions') | Where-Object { $_ -like \"$wordToComplete*\" }\n\
       }\n"
    },
  }
}
