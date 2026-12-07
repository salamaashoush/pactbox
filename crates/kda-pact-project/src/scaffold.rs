//! Project scaffolding from the embedded `templates/` layers:
//! - `base/`: shared files (`.gitignore`).
//! - `starters/<template>/`: domain contracts, REPL tests, JS tests, and React dApp view.
//! - `shells/<framework>-<bundler>/`: React+Vite, React+Rsbuild, Next.js, or Vanilla+Vite shell.
//! - `shells/react/`: shared `App.tsx` provider wrapper and `dapp/ui.tsx` primitives.
//! - `test/<runner>/`: Vitest or Rstest config and devDependencies.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use kda_pact_value::json::Json;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldFile {
  /// Relative to the project's directory.
  pub path: String,
  pub contents: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScaffoldError {
  InvalidName(String),
  InvalidCombination(String),
}

impl fmt::Display for ScaffoldError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidName(name) => write!(
        f,
        "`{name}` cannot name a project: start with a letter, then use letters, digits, `-` or `_`"
      ),
      Self::InvalidCombination(msg) => f.write_str(msg),
    }
  }
}

impl std::error::Error for ScaffoldError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectKind {
  #[default]
  Contracts,
  App,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Template {
  #[default]
  Todo,
  Token,
  Nft,
  Escrow,
  Crowdfund,
  Multisig,
  Amm,
}

impl Template {
  /// Every built-in starter template, in display order.
  #[must_use]
  pub const fn all() -> &'static [Self] {
    &[
      Self::Todo,
      Self::Token,
      Self::Nft,
      Self::Escrow,
      Self::Crowdfund,
      Self::Multisig,
      Self::Amm,
    ]
  }

  /// Parses a CLI or API template identifier.
  #[must_use]
  pub fn parse(id: &str) -> Option<Self> {
    match id {
      "todo" => Some(Self::Todo),
      "token" => Some(Self::Token),
      "nft" => Some(Self::Nft),
      "escrow" => Some(Self::Escrow),
      "crowdfund" => Some(Self::Crowdfund),
      "multisig" => Some(Self::Multisig),
      "amm" => Some(Self::Amm),
      _ => None,
    }
  }

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Todo => "todo",
      Self::Token => "token",
      Self::Nft => "nft",
      Self::Escrow => "escrow",
      Self::Crowdfund => "crowdfund",
      Self::Multisig => "multisig",
      Self::Amm => "amm",
    }
  }

  #[must_use]
  pub const fn title(self) -> &'static str {
    match self {
      Self::Todo => "Todo List",
      Self::Token => "Fungible Token (KIP-5)",
      Self::Nft => "Marmalade v2 NFTs",
      Self::Escrow => "Defpact Escrow",
      Self::Crowdfund => "Crowdfunding Vault",
      Self::Multisig => "Multisig Treasury",
      Self::Amm => "Constant-Product AMM",
    }
  }

  #[must_use]
  pub const fn description(self) -> &'static str {
    match self {
      Self::Todo => "Per-account on-chain todo list with capability-scoped writes, filters, and events.",
      Self::Token => "KIP-5 fungible-v2 & fungible-xchain-v1 token with mint, burn, transfer, and cross-chain SPV.",
      Self::Nft => "NFT studio & fixed-price marketplace powered by the real Marmalade v2 package.",
      Self::Escrow => "Two-step Pact defpact KDA escrow with buyer release and time-locked rollback refund.",
      Self::Crowdfund => "Time-locked crowdfunding vault with KDA pledges, goal claim, and expired backer refunds.",
      Self::Multisig => "M-of-N DAO treasury with owner proposals, approvals, revocations, and KDA execution.",
      Self::Amm => "Constant-product x*y=k DEX pool pairing KDA and a demo token with 0.3% fees and LP shares.",
    }
  }

  #[must_use]
  pub const fn default_name(self) -> &'static str {
    match self {
      Self::Todo => "todos",
      Self::Token => "token",
      Self::Nft => "nft_studio",
      Self::Escrow => "escrow",
      Self::Crowdfund => "crowdfund",
      Self::Multisig => "treasury",
      Self::Amm => "dex_pool",
    }
  }

  #[must_use]
  pub const fn tags(self) -> &'static [&'static str] {
    match self {
      Self::Todo => &["beginner", "crud", "events"],
      Self::Token => &["kip-5", "fungible-v2", "cross-chain"],
      Self::Nft => &["marmalade-v2", "nft", "marketplace"],
      Self::Escrow => &["defpact", "escrow", "rollback"],
      Self::Crowdfund => &["defi", "vault", "time-lock"],
      Self::Multisig => &["dao", "treasury", "governance"],
      Self::Amm => &["defi", "dex", "amm"],
    }
  }

  #[must_use]
  pub const fn has_dependencies(self) -> bool {
    matches!(self, Self::Nft)
  }

  /// Modules beyond the project's own contract that `[codegen]` generates bindings for.
  #[must_use]
  pub const fn codegen_modules(self) -> &'static [&'static str] {
    match self {
      Self::Nft => &[
        "coin",
        "marmalade-v2.ledger",
        "marmalade-v2.policy-manager",
        "marmalade-v2.collection-policy-v1",
        "marmalade-v2.royalty-policy-v1",
      ],
      Self::Todo | Self::Token | Self::Escrow | Self::Crowdfund | Self::Multisig | Self::Amm => &["coin"],
    }
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framework {
  #[default]
  React,
  Vanilla,
  Next,
}

impl Framework {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::React => "react",
      Self::Vanilla => "vanilla",
      Self::Next => "next",
    }
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bundler {
  #[default]
  Vite,
  Rsbuild,
}

impl Bundler {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Vite => "vite",
      Self::Rsbuild => "rsbuild",
    }
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TestRunner {
  #[default]
  Vitest,
  Rstest,
  None,
}

impl TestRunner {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Vitest => "vitest",
      Self::Rstest => "rstest",
      Self::None => "none",
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldOptions {
  pub kind: ProjectKind,
  pub template: Template,
  pub framework: Framework,
  pub bundler: Option<Bundler>,
  pub test_runner: TestRunner,
  pub version: String,
}

impl Default for ScaffoldOptions {
  fn default() -> Self {
    Self {
      kind: ProjectKind::Contracts,
      template: Template::Todo,
      framework: Framework::React,
      bundler: None,
      test_runner: TestRunner::Vitest,
      version: env!("CARGO_PKG_VERSION").to_owned(),
    }
  }
}

struct TemplateEntry {
  path: &'static str,
  contents: &'static str,
}

struct StarterBundle {
  contracts: &'static [TemplateEntry],
  react_ui: &'static [TemplateEntry],
  js_test: TemplateEntry,
}

const BASE_GITIGNORE: TemplateEntry = TemplateEntry {
  path: ".gitignore",
  contents: include_str!("../../../templates/base/.gitignore"),
};

const STARTER_TODO: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/todo/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/todo/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/todo/pact/__name__.repl"),
    },
  ],
  react_ui: &[
    TemplateEntry {
      path: "src/dapp/AppView.tsx",
      contents: include_str!("../../../templates/starters/todo/src/dapp/AppView.tsx"),
    },
    TemplateEntry {
      path: "src/dapp/useTodos.ts",
      contents: include_str!("../../../templates/starters/todo/src/dapp/useTodos.ts"),
    },
  ],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/todo/tests/__name__.test.ts"),
  },
};

const STARTER_TOKEN: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/token/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/token/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/token/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/token/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/token/tests/__name__.test.ts"),
  },
};

const STARTER_NFT: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/nft/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/nft/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/nft/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/nft/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/nft/tests/__name__.test.ts"),
  },
};

const STARTER_ESCROW: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/escrow/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/escrow/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/escrow/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/escrow/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/escrow/tests/__name__.test.ts"),
  },
};

const STARTER_CROWDFUND: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/crowdfund/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/crowdfund/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/crowdfund/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/crowdfund/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/crowdfund/tests/__name__.test.ts"),
  },
};

const STARTER_MULTISIG: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/multisig/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/multisig/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/multisig/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/multisig/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/multisig/tests/__name__.test.ts"),
  },
};

const STARTER_AMM: StarterBundle = StarterBundle {
  contracts: &[
    TemplateEntry {
      path: "pact.toml",
      contents: include_str!("../../../templates/starters/amm/pact.toml"),
    },
    TemplateEntry {
      path: "pact/__name__.pact",
      contents: include_str!("../../../templates/starters/amm/pact/__name__.pact"),
    },
    TemplateEntry {
      path: "pact/__name__.repl",
      contents: include_str!("../../../templates/starters/amm/pact/__name__.repl"),
    },
  ],
  react_ui: &[TemplateEntry {
    path: "src/dapp/AppView.tsx",
    contents: include_str!("../../../templates/starters/amm/src/dapp/AppView.tsx"),
  }],
  js_test: TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/starters/amm/tests/__name__.test.ts"),
  },
};

const SHELL_REACT_UI: &[TemplateEntry] = &[TemplateEntry {
  path: "src/dapp/ui.tsx",
  contents: include_str!("../../../templates/shells/react/src/dapp/ui.tsx"),
}];

const SHELL_REACT_VITE_LAYER: &str = include_str!("../../../templates/shells/react-vite/layer.toml");
const SHELL_REACT_VITE_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "index.html",
    contents: include_str!("../../../templates/shells/react-vite/index.html"),
  },
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/shells/react-vite/tsconfig.json"),
  },
  TemplateEntry {
    path: "vite.config.ts",
    contents: include_str!("../../../templates/shells/react-vite/vite.config.ts"),
  },
  TemplateEntry {
    path: "src/main.tsx",
    contents: include_str!("../../../templates/shells/react-vite/src/main.tsx"),
  },
  TemplateEntry {
    path: "src/App.tsx",
    contents: include_str!("../../../templates/shells/react/src/App.tsx"),
  },
];

const SHELL_REACT_RSBUILD_LAYER: &str = include_str!("../../../templates/shells/react-rsbuild/layer.toml");
const SHELL_REACT_RSBUILD_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/shells/react-rsbuild/tsconfig.json"),
  },
  TemplateEntry {
    path: "rsbuild.config.ts",
    contents: include_str!("../../../templates/shells/react-rsbuild/rsbuild.config.ts"),
  },
  TemplateEntry {
    path: "src/index.tsx",
    contents: include_str!("../../../templates/shells/react-rsbuild/src/index.tsx"),
  },
  TemplateEntry {
    path: "src/App.tsx",
    contents: include_str!("../../../templates/shells/react/src/App.tsx"),
  },
];

const SHELL_NEXT_LAYER: &str = include_str!("../../../templates/shells/next/layer.toml");
const SHELL_NEXT_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/shells/next/tsconfig.json"),
  },
  TemplateEntry {
    path: "next.config.ts",
    contents: include_str!("../../../templates/shells/next/next.config.ts"),
  },
  TemplateEntry {
    path: "src/app/layout.tsx",
    contents: include_str!("../../../templates/shells/next/src/app/layout.tsx"),
  },
  TemplateEntry {
    path: "src/app/page.tsx",
    contents: include_str!("../../../templates/shells/next/src/app/page.tsx"),
  },
];

const SHELL_VANILLA_VITE_LAYER: &str = include_str!("../../../templates/shells/vanilla-vite/layer.toml");
const SHELL_VANILLA_VITE_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "index.html",
    contents: include_str!("../../../templates/shells/vanilla-vite/index.html"),
  },
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/shells/vanilla-vite/tsconfig.json"),
  },
  TemplateEntry {
    path: "vite.config.ts",
    contents: include_str!("../../../templates/shells/vanilla-vite/vite.config.ts"),
  },
  TemplateEntry {
    path: "src/main.ts",
    contents: include_str!("../../../templates/shells/vanilla-vite/src/main.ts"),
  },
  TemplateEntry {
    path: "src/todos.ts",
    contents: include_str!("../../../templates/shells/vanilla-vite/src/todos.ts"),
  },
  TemplateEntry {
    path: "src/view.ts",
    contents: include_str!("../../../templates/shells/vanilla-vite/src/view.ts"),
  },
];

const TEST_VITEST_LAYER: &str = include_str!("../../../templates/test/vitest/layer.toml");
const TEST_VITEST_FILES: &[TemplateEntry] = &[TemplateEntry {
  path: "vitest.config.ts",
  contents: include_str!("../../../templates/test/vitest/vitest.config.ts"),
}];

const TEST_RSTEST_LAYER: &str = include_str!("../../../templates/test/rstest/layer.toml");
const TEST_RSTEST_FILES: &[TemplateEntry] = &[TemplateEntry {
  path: "rstest.config.ts",
  contents: include_str!("../../../templates/test/rstest/rstest.config.ts"),
}];

const fn starter_bundle(template: Template) -> &'static StarterBundle {
  match template {
    Template::Todo => &STARTER_TODO,
    Template::Token => &STARTER_TOKEN,
    Template::Nft => &STARTER_NFT,
    Template::Escrow => &STARTER_ESCROW,
    Template::Crowdfund => &STARTER_CROWDFUND,
    Template::Multisig => &STARTER_MULTISIG,
    Template::Amm => &STARTER_AMM,
  }
}

/// The files of a contracts-only project called `name`, which is also its
/// home namespace and its module's name.
///
/// # Errors
///
/// A name that is not a letter followed by letters, digits, `-` or `_`.
pub fn scaffold(name: &str) -> Result<Vec<ScaffoldFile>, ScaffoldError> {
  scaffold_with(name, &ScaffoldOptions::default())
}

/// The files of a project called `name`, optionally layered with an app
/// template and a JS test runner template.
///
/// # Errors
///
/// An invalid project name or a contradictory template/framework/bundler combination.
pub fn scaffold_with(name: &str, opts: &ScaffoldOptions) -> Result<Vec<ScaffoldFile>, ScaffoldError> {
  validate_name(name)?;
  let camel = to_camel_case(name);
  let test_runner_pkg = match opts.test_runner {
    TestRunner::Vitest | TestRunner::None => "@pact-toolbox/vitest",
    TestRunner::Rstest => "@pact-toolbox/rstest",
  };
  let test_framework_pkg = match opts.test_runner {
    TestRunner::Vitest | TestRunner::None => "vitest",
    TestRunner::Rstest => "@rstest/core",
  };
  let render = |s: &str| {
    s.replace("{{name}}", name)
      .replace("{{namespace}}", name)
      .replace("{{version}}", &opts.version)
      .replace("{{camel_name}}", &camel)
      .replace("{{test_runner_pkg}}", test_runner_pkg)
      .replace("{{test_framework_pkg}}", test_framework_pkg)
  };
  let render_path = |p: &str| p.replace("__name__", name);

  let starter = starter_bundle(opts.template);
  let mut files = Vec::<ScaffoldFile>::new();
  for entry in starter.contracts {
    upsert_file(&mut files, render_path(entry.path), render(entry.contents));
  }
  upsert_file(
    &mut files,
    render_path(BASE_GITIGNORE.path),
    render(BASE_GITIGNORE.contents),
  );

  if opts.kind == ProjectKind::Contracts {
    return Ok(files);
  }

  let (app_layer, app_files) = resolve_app_layer(opts.template, opts.framework, opts.bundler)?;
  let mut pkg = PackageMerge::default();
  let mut gitignore_extra = BTreeSet::new();
  apply_layer_toml(&render(app_layer), &mut pkg, &mut gitignore_extra);

  for entry in app_files {
    upsert_file(&mut files, render_path(entry.path), render(entry.contents));
  }
  if matches!(opts.framework, Framework::React | Framework::Next) {
    for entry in SHELL_REACT_UI.iter().chain(starter.react_ui) {
      upsert_file(&mut files, render_path(entry.path), render(entry.contents));
    }
  }

  let test_layer = match opts.test_runner {
    TestRunner::Vitest => Some((TEST_VITEST_LAYER, TEST_VITEST_FILES)),
    TestRunner::Rstest => Some((TEST_RSTEST_LAYER, TEST_RSTEST_FILES)),
    TestRunner::None => None,
  };
  if let Some((layer_toml, test_files)) = test_layer {
    apply_layer_toml(&render(layer_toml), &mut pkg, &mut gitignore_extra);
    for entry in test_files {
      upsert_file(&mut files, render_path(entry.path), render(entry.contents));
    }
    upsert_file(
      &mut files,
      render_path(starter.js_test.path),
      render(starter.js_test.contents),
    );
  }

  // Augment `pact.toml` with `[codegen]` and `[test]` for app projects.
  if let Some(manifest) = files.iter_mut().find(|f| f.path == "pact.toml") {
    manifest.contents = merge_app_manifest(&manifest.contents, opts.template, opts.test_runner);
  }

  // Augment `.gitignore` with merged layer entries.
  if let Some(gitignore) = files.iter_mut().find(|f| f.path == ".gitignore") {
    for line in gitignore_extra {
      if !gitignore.contents.lines().any(|l| l == line) {
        gitignore.contents.push_str(&line);
        gitignore.contents.push('\n');
      }
    }
  }

  upsert_file(&mut files, "package.json".to_owned(), render_package_json(name, &pkg));

  Ok(files)
}

fn upsert_file(files: &mut Vec<ScaffoldFile>, path: String, contents: String) {
  if let Some(existing) = files.iter_mut().find(|f| f.path == path) {
    existing.contents = contents;
  } else {
    files.push(ScaffoldFile { path, contents });
  }
}

fn merge_app_manifest(manifest: &str, template: Template, test_runner: TestRunner) -> String {
  let parsed = manifest.parse::<toml_edit::DocumentMut>().ok();
  let has_codegen = parsed.as_ref().is_some_and(|d| d.contains_key("codegen"));
  let has_test = parsed.as_ref().is_some_and(|d| d.contains_key("test"));

  let mut addon = String::new();
  if !has_codegen {
    let modules = template
      .codegen_modules()
      .iter()
      .map(|m| Json::String((*m).to_owned()).to_text())
      .collect::<Vec<_>>()
      .join(", ");
    let _ = write!(
      addon,
      "\n[codegen]\nout = \"src/pact\"\nruntime = \"wasm\"\nmodules = [{modules}]\n"
    );
  }
  if !has_test {
    let test_js = match test_runner {
      TestRunner::Vitest => "\"vitest\"",
      TestRunner::Rstest => "\"rstest\"",
      TestRunner::None => "false",
    };
    let _ = write!(addon, "\n[test]\njs = {test_js}\n");
  }
  if addon.is_empty() {
    return manifest.to_owned();
  }
  let mut out = manifest.to_owned();
  if let Some(idx) = out.find("\n[keysets.admin]") {
    out.insert_str(idx, &addon);
  } else {
    out.push_str(&addon);
  }
  out
}

fn validate_name(name: &str) -> Result<(), ScaffoldError> {
  let mut chars = name.chars();
  let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
  if valid {
    Ok(())
  } else {
    Err(ScaffoldError::InvalidName(name.to_owned()))
  }
}

fn resolve_app_layer(
  template: Template,
  framework: Framework,
  bundler: Option<Bundler>,
) -> Result<(&'static str, &'static [TemplateEntry]), ScaffoldError> {
  if framework == Framework::Vanilla && template != Template::Todo {
    return Err(ScaffoldError::InvalidCombination(format!(
      "`--framework vanilla` is only available for `--template todo`; use `--framework react` or `--framework next` for `--template {}`",
      template.as_str()
    )));
  }
  match (framework, bundler) {
    (Framework::Next, Some(b)) => Err(ScaffoldError::InvalidCombination(format!(
      "`--framework next` cannot be combined with `--bundler {}`: Next.js brings its own bundler",
      b.as_str()
    ))),
    (Framework::Next, None) => Ok((SHELL_NEXT_LAYER, SHELL_NEXT_FILES)),
    (Framework::React, None | Some(Bundler::Vite)) => Ok((SHELL_REACT_VITE_LAYER, SHELL_REACT_VITE_FILES)),
    (Framework::React, Some(Bundler::Rsbuild)) => Ok((SHELL_REACT_RSBUILD_LAYER, SHELL_REACT_RSBUILD_FILES)),
    (Framework::Vanilla, None | Some(Bundler::Vite)) => Ok((SHELL_VANILLA_VITE_LAYER, SHELL_VANILLA_VITE_FILES)),
    (Framework::Vanilla, Some(Bundler::Rsbuild)) => Err(ScaffoldError::InvalidCombination(
      "`--framework vanilla` currently supports `--bundler vite` only".to_owned(),
    )),
  }
}

#[derive(Default)]
struct PackageMerge {
  scripts: BTreeMap<String, String>,
  dependencies: BTreeMap<String, String>,
  dev_dependencies: BTreeMap<String, String>,
}

fn apply_layer_toml(text: &str, pkg: &mut PackageMerge, gitignore: &mut BTreeSet<String>) {
  let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
    return;
  };
  read_string_table(doc.get("scripts"), &mut pkg.scripts);
  read_string_table(doc.get("dependencies"), &mut pkg.dependencies);
  read_string_table(doc.get("devDependencies"), &mut pkg.dev_dependencies);
  if let Some(arr) = doc
    .get("gitignore")
    .and_then(toml_edit::Item::as_table)
    .and_then(|t| t.get("entries"))
    .and_then(toml_edit::Item::as_array)
  {
    for item in arr {
      if let Some(s) = item.as_str() {
        gitignore.insert(s.to_owned());
      }
    }
  }
}

fn read_string_table(item: Option<&toml_edit::Item>, out: &mut BTreeMap<String, String>) {
  let Some(table) = item.and_then(toml_edit::Item::as_table) else {
    return;
  };
  for (k, v) in table {
    if let Some(s) = v.as_str() {
      out.insert(k.to_owned(), s.to_owned());
    }
  }
}

fn render_package_json(name: &str, pkg: &PackageMerge) -> String {
  let mut lines = Vec::new();
  lines.push("{".to_owned());
  lines.push(format!("  \"name\": {},", Json::String(name.to_owned()).to_text()));
  lines.push("  \"private\": true,".to_owned());
  lines.push("  \"type\": \"module\",".to_owned());
  push_json_map(&mut lines, "scripts", &pkg.scripts, true);
  push_json_map(&mut lines, "dependencies", &pkg.dependencies, true);
  push_json_map(&mut lines, "devDependencies", &pkg.dev_dependencies, false);
  lines.push("}".to_owned());
  let mut out = lines.join("\n");
  out.push('\n');
  out
}

fn push_json_map(lines: &mut Vec<String>, key: &str, map: &BTreeMap<String, String>, trailing_comma: bool) {
  let comma = if trailing_comma { "," } else { "" };
  if map.is_empty() {
    lines.push(format!("  \"{key}\": {{}}{comma}"));
    return;
  }
  lines.push(format!("  \"{key}\": {{"));
  let len = map.len();
  for (i, (k, v)) in map.iter().enumerate() {
    let sep = if i + 1 < len { "," } else { "" };
    lines.push(format!(
      "    {}: {}{sep}",
      Json::String(k.clone()).to_text(),
      Json::String(v.clone()).to_text()
    ));
  }
  lines.push(format!("  }}{comma}"));
}

/// Matches `kda-pact-codegen`'s `camel()`: splits on characters outside
/// `[A-Za-z0-9_$]` (preserving `_` intact) and capitalises subsequent words.
fn to_camel_case(name: &str) -> String {
  let mut out = String::with_capacity(name.len());
  let mut first = true;
  for word in name
    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
    .filter(|w| !w.is_empty())
  {
    if first {
      out.push_str(word);
      first = false;
    } else {
      let mut chars = word.chars();
      if let Some(c) = chars.next() {
        out.extend(c.to_uppercase());
        out.push_str(chars.as_str());
      }
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::{Framework, ProjectKind, ScaffoldOptions, Template, scaffold, scaffold_with, to_camel_case};

  #[test]
  fn camel_case_matches_codegen_rules() {
    assert_eq!(to_camel_case("hello-dapp"), "helloDapp");
    assert_eq!(to_camel_case("hello_world"), "hello_world");
    assert_eq!(to_camel_case("my_app-v2"), "my_appV2");
  }

  #[test]
  fn every_template_scaffolds_valid_app_and_contracts_manifests() {
    for &template in Template::all() {
      let name = template.default_name();
      let contracts = scaffold_with(
        name,
        &ScaffoldOptions {
          kind: ProjectKind::Contracts,
          template,
          ..ScaffoldOptions::default()
        },
      )
      .expect("contracts scaffold");
      assert!(contracts.iter().any(|f| f.path == "pact.toml"));
      assert!(contracts.iter().any(|f| f.path == format!("pact/{name}.pact")));
      assert!(contracts.iter().any(|f| f.path == format!("pact/{name}.repl")));

      let app = scaffold_with(
        name,
        &ScaffoldOptions {
          kind: ProjectKind::App,
          template,
          framework: Framework::React,
          ..ScaffoldOptions::default()
        },
      )
      .expect("app scaffold");
      let manifest = app.iter().find(|f| f.path == "pact.toml").expect("pact.toml");
      crate::Manifest::parse("pact.toml", &manifest.contents).expect("valid manifest");
      assert!(app.iter().any(|f| f.path == "src/dapp/AppView.tsx"));
      assert!(app.iter().any(|f| f.path == "src/dapp/ui.tsx"));
      assert!(app.iter().any(|f| f.path == format!("tests/{name}.test.ts")));
    }
  }

  #[test]
  fn default_scaffold_stays_contracts_only_todo() {
    let files = scaffold("todos").unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
      paths,
      vec!["pact.toml", "pact/todos.pact", "pact/todos.repl", ".gitignore"]
    );
  }

  #[test]
  fn vanilla_refused_for_non_todo_templates() {
    let err = scaffold_with(
      "my_token",
      &ScaffoldOptions {
        kind: ProjectKind::App,
        template: Template::Token,
        framework: Framework::Vanilla,
        ..ScaffoldOptions::default()
      },
    )
    .unwrap_err();
    assert!(err.to_string().contains("--framework vanilla"));
  }
}
