//! Project scaffolding from the embedded `templates/` layers:
//! - `base/`: contracts-only project (`pact.toml`, `pact/<name>.pact`,
//!   `pact/<name>.repl`, `.gitignore`).
//! - `app/<framework>-<bundler>/`: React+Vite, React+Rsbuild, Next.js, or
//!   Vanilla TypeScript+Vite app layer.
//! - `app/react/`: the todo UI every React app layer shares.
//! - `test/<runner>/`: Vitest or Rstest layer.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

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
  pub framework: Framework,
  pub bundler: Option<Bundler>,
  pub test_runner: TestRunner,
  pub version: String,
}

impl Default for ScaffoldOptions {
  fn default() -> Self {
    Self {
      kind: ProjectKind::Contracts,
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

const BASE_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "pact.toml",
    contents: include_str!("../../../templates/base/pact.toml"),
  },
  TemplateEntry {
    path: "pact/__name__.pact",
    contents: include_str!("../../../templates/base/pact/__name__.pact"),
  },
  TemplateEntry {
    path: "pact/__name__.repl",
    contents: include_str!("../../../templates/base/pact/__name__.repl"),
  },
  TemplateEntry {
    path: ".gitignore",
    contents: include_str!("../../../templates/base/.gitignore"),
  },
];

const APP_REACT_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "src/todos/TodoApp.tsx",
    contents: include_str!("../../../templates/app/react/src/todos/TodoApp.tsx"),
  },
  TemplateEntry {
    path: "src/todos/TodoForm.tsx",
    contents: include_str!("../../../templates/app/react/src/todos/TodoForm.tsx"),
  },
  TemplateEntry {
    path: "src/todos/TodoItem.tsx",
    contents: include_str!("../../../templates/app/react/src/todos/TodoItem.tsx"),
  },
  TemplateEntry {
    path: "src/todos/useTodos.ts",
    contents: include_str!("../../../templates/app/react/src/todos/useTodos.ts"),
  },
  TemplateEntry {
    path: "src/todos/styles.ts",
    contents: include_str!("../../../templates/app/react/src/todos/styles.ts"),
  },
];

const APP_REACT_VITE_LAYER: &str = include_str!("../../../templates/app/react-vite/layer.toml");
const APP_REACT_VITE_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "index.html",
    contents: include_str!("../../../templates/app/react-vite/index.html"),
  },
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/app/react-vite/tsconfig.json"),
  },
  TemplateEntry {
    path: "vite.config.ts",
    contents: include_str!("../../../templates/app/react-vite/vite.config.ts"),
  },
  TemplateEntry {
    path: "src/main.tsx",
    contents: include_str!("../../../templates/app/react-vite/src/main.tsx"),
  },
  TemplateEntry {
    path: "src/App.tsx",
    contents: include_str!("../../../templates/app/react-vite/src/App.tsx"),
  },
];

const APP_REACT_RSBUILD_LAYER: &str = include_str!("../../../templates/app/react-rsbuild/layer.toml");
const APP_REACT_RSBUILD_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/app/react-rsbuild/tsconfig.json"),
  },
  TemplateEntry {
    path: "rsbuild.config.ts",
    contents: include_str!("../../../templates/app/react-rsbuild/rsbuild.config.ts"),
  },
  TemplateEntry {
    path: "src/index.tsx",
    contents: include_str!("../../../templates/app/react-rsbuild/src/index.tsx"),
  },
  TemplateEntry {
    path: "src/App.tsx",
    contents: include_str!("../../../templates/app/react-rsbuild/src/App.tsx"),
  },
];

const APP_NEXT_LAYER: &str = include_str!("../../../templates/app/next/layer.toml");
const APP_NEXT_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/app/next/tsconfig.json"),
  },
  TemplateEntry {
    path: "next.config.ts",
    contents: include_str!("../../../templates/app/next/next.config.ts"),
  },
  TemplateEntry {
    path: "src/app/layout.tsx",
    contents: include_str!("../../../templates/app/next/src/app/layout.tsx"),
  },
  TemplateEntry {
    path: "src/app/page.tsx",
    contents: include_str!("../../../templates/app/next/src/app/page.tsx"),
  },
];

const APP_VANILLA_VITE_LAYER: &str = include_str!("../../../templates/app/vanilla-vite/layer.toml");
const APP_VANILLA_VITE_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "index.html",
    contents: include_str!("../../../templates/app/vanilla-vite/index.html"),
  },
  TemplateEntry {
    path: "tsconfig.json",
    contents: include_str!("../../../templates/app/vanilla-vite/tsconfig.json"),
  },
  TemplateEntry {
    path: "vite.config.ts",
    contents: include_str!("../../../templates/app/vanilla-vite/vite.config.ts"),
  },
  TemplateEntry {
    path: "src/main.ts",
    contents: include_str!("../../../templates/app/vanilla-vite/src/main.ts"),
  },
  TemplateEntry {
    path: "src/todos.ts",
    contents: include_str!("../../../templates/app/vanilla-vite/src/todos.ts"),
  },
  TemplateEntry {
    path: "src/view.ts",
    contents: include_str!("../../../templates/app/vanilla-vite/src/view.ts"),
  },
];

const TEST_VITEST_LAYER: &str = include_str!("../../../templates/test/vitest/layer.toml");
const TEST_VITEST_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "vitest.config.ts",
    contents: include_str!("../../../templates/test/vitest/vitest.config.ts"),
  },
  TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/test/vitest/tests/__name__.test.ts"),
  },
];

const TEST_RSTEST_LAYER: &str = include_str!("../../../templates/test/rstest/layer.toml");
const TEST_RSTEST_FILES: &[TemplateEntry] = &[
  TemplateEntry {
    path: "rstest.config.ts",
    contents: include_str!("../../../templates/test/rstest/rstest.config.ts"),
  },
  TemplateEntry {
    path: "tests/__name__.test.ts",
    contents: include_str!("../../../templates/test/rstest/tests/__name__.test.ts"),
  },
];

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
/// An invalid project name or a contradictory framework/bundler combination.
pub fn scaffold_with(name: &str, opts: &ScaffoldOptions) -> Result<Vec<ScaffoldFile>, ScaffoldError> {
  validate_name(name)?;
  let camel = to_camel_case(name);
  let render = |s: &str| {
    s.replace("{{name}}", name)
      .replace("{{namespace}}", name)
      .replace("{{version}}", &opts.version)
      .replace("{{camel_name}}", &camel)
  };
  let render_path = |p: &str| p.replace("__name__", name);

  let mut files: Vec<ScaffoldFile> = BASE_FILES
    .iter()
    .map(|e| ScaffoldFile {
      path: render_path(e.path),
      contents: render(e.contents),
    })
    .collect();

  if opts.kind == ProjectKind::Contracts {
    return Ok(files);
  }

  let (app_layer, app_files) = resolve_app_layer(opts.framework, opts.bundler)?;
  let shared: &[TemplateEntry] = match opts.framework {
    Framework::React | Framework::Next => APP_REACT_FILES,
    Framework::Vanilla => &[],
  };
  let mut pkg = PackageMerge::default();
  let mut gitignore_extra = BTreeSet::new();
  apply_layer_toml(&render(app_layer), &mut pkg, &mut gitignore_extra);

  for entry in app_files.iter().chain(shared) {
    files.push(ScaffoldFile {
      path: render_path(entry.path),
      contents: render(entry.contents),
    });
  }

  let test_layer = match opts.test_runner {
    TestRunner::Vitest => Some((TEST_VITEST_LAYER, TEST_VITEST_FILES)),
    TestRunner::Rstest => Some((TEST_RSTEST_LAYER, TEST_RSTEST_FILES)),
    TestRunner::None => None,
  };
  if let Some((layer_toml, test_files)) = test_layer {
    apply_layer_toml(&render(layer_toml), &mut pkg, &mut gitignore_extra);
    for entry in test_files {
      files.push(ScaffoldFile {
        path: render_path(entry.path),
        contents: render(entry.contents),
      });
    }
  }

  // Augment `pact.toml` with `[codegen]` and `[test]` for app projects.
  if let Some(manifest) = files.iter_mut().find(|f| f.path == "pact.toml") {
    let test_js = match opts.test_runner {
      TestRunner::Vitest => "\"vitest\"",
      TestRunner::Rstest => "\"rstest\"",
      TestRunner::None => "false",
    };
    let addon =
      format!("\n[codegen]\nout = \"src/pact\"\nruntime = \"wasm\"\nmodules = [\"coin\"]\n\n[test]\njs = {test_js}\n");
    if let Some(idx) = manifest.contents.find("\n[keysets.admin]") {
      manifest.contents.insert_str(idx, &addon);
    } else {
      manifest.contents.push_str(&addon);
    }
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

  files.push(ScaffoldFile {
    path: "package.json".to_owned(),
    contents: render_package_json(name, &pkg),
  });

  Ok(files)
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
  framework: Framework,
  bundler: Option<Bundler>,
) -> Result<(&'static str, &'static [TemplateEntry]), ScaffoldError> {
  match (framework, bundler) {
    (Framework::Next, Some(b)) => Err(ScaffoldError::InvalidCombination(format!(
      "`--framework next` cannot be combined with `--bundler {}`: Next.js brings its own bundler",
      b.as_str()
    ))),
    (Framework::Next, None) => Ok((APP_NEXT_LAYER, APP_NEXT_FILES)),
    (Framework::React, None | Some(Bundler::Vite)) => Ok((APP_REACT_VITE_LAYER, APP_REACT_VITE_FILES)),
    (Framework::React, Some(Bundler::Rsbuild)) => Ok((APP_REACT_RSBUILD_LAYER, APP_REACT_RSBUILD_FILES)),
    (Framework::Vanilla, None | Some(Bundler::Vite)) => Ok((APP_VANILLA_VITE_LAYER, APP_VANILLA_VITE_FILES)),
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
  use super::to_camel_case;

  #[test]
  fn camel_case_matches_codegen_rules() {
    assert_eq!(to_camel_case("hello-dapp"), "helloDapp");
    assert_eq!(to_camel_case("hello_world"), "hello_world");
    assert_eq!(to_camel_case("my_app-v2"), "my_appV2");
  }
}
