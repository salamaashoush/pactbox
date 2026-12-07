//! A project's generated files (`pact codegen`, and the bundler plugins
//! through the native addon): each module of its contracts, checked as
//! `pact check` checks them against what every Chainweb network has and
//! the packages it depends on, and each dependency module `[codegen]`
//! lists, under `[codegen] out`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use kda_pact_api::DescribedNamespace;
use kda_pact_ir::ModuleData;
use kda_pact_project::{ProjectFiles, TargetId, TargetModules};
use kda_pact_repl::check::{CheckOptions, Host, Severity, analyze_with_target};
use kda_pact_typecheck::ModuleInterface;
use kda_pact_value::{ModuleName, NamespaceName, Text};

use crate::{CodegenError, Options, index_with_types, module};

/// What generation found wrong, each located where it can be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectError {
  NoProject,
  /// A diagnostic of a contract, which stops its module's generation.
  Source {
    file: String,
    line: u32,
    col: u32,
    message: String,
  },
  /// A module `[codegen] modules` lists that neither a network nor a
  /// package has.
  NoModule(String),
  Codegen(CodegenError),
  Target(String),
}

impl fmt::Display for ProjectError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NoProject => write!(f, "pact.toml has no [project]"),
      Self::Source {
        file,
        line,
        col,
        message,
      } => write!(f, "{file}:{line}:{col}: {message}"),
      Self::NoModule(m) => write!(
        f,
        "[codegen] modules lists `{m}`, which no package and no network module defines"
      ),
      Self::Codegen(e) => write!(f, "{e}"),
      Self::Target(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for ProjectError {}

/// The generated files of `project`, by path relative to `[codegen] out`,
/// and every error; a module with an error is left out. `packages` holds
/// the modules of the project's dependencies, and `bound` the home
/// namespaces each network binds to its own (the packages' declared
/// namespaces; the project's own is added).
#[must_use]
pub fn generate(
  project: &ProjectFiles,
  packages: &dyn Host,
  bound: &BTreeSet<String>,
  options: Options,
) -> (BTreeMap<String, String>, Vec<ProjectError>) {
  let mut errors = Vec::new();
  let Some(config) = project.manifest.project.as_ref() else {
    return (BTreeMap::new(), vec![ProjectError::NoProject]);
  };
  let target = match TargetModules::development(&kda_pact_network::prelude()) {
    Ok(t) => t,
    Err(e) => return (BTreeMap::new(), vec![ProjectError::Target(e)]),
  };
  let mut bound = bound.clone();
  bound.insert(config.namespace.clone());
  let mut host = Hosts {
    target: &target,
    packages,
    own: BTreeMap::new(),
  };
  let home = (!config.namespace.is_empty()).then(|| NamespaceName(Text::from(config.namespace.as_str())));
  let mut interfaces: Vec<(String, ModuleInterface)> = Vec::new();
  analyze_contracts(
    project,
    &config.namespace,
    home.as_ref(),
    &mut host,
    &mut interfaces,
    &mut errors,
  );
  for name in &project.manifest.codegen.modules {
    let parsed = module_name(name);
    let found = target.interface(&parsed).or_else(|| {
      packages
        .module(&parsed)
        .map(|data| ModuleInterface::new(&data, &[], None))
    });
    match found {
      Some(i) => interfaces.push((format!("deps/{}", name.replace('.', "/")), i)),
      None => errors.push(ProjectError::NoModule(name.clone())),
    }
  }

  let mut files = BTreeMap::new();
  let mut exports = Vec::new();
  for (path, interface) in &interfaces {
    let namespace = match &interface.name.namespace {
      None => DescribedNamespace::Root,
      Some(ns) if bound.contains(&*ns.0) => DescribedNamespace::Bound(ns.0.clone()),
      Some(ns) => DescribedNamespace::Fixed(ns.0.clone()),
    };
    match module(interface, namespace, options) {
      Ok(g) => {
        files.insert(format!("{path}.ts"), g.text);
        exports.push((g.export, path.clone(), g.schemas));
      },
      Err(e) => errors.push(ProjectError::Codegen(e)),
    }
  }
  exports.sort_by(|a, b| a.1.cmp(&b.1));
  match index_with_types(&exports) {
    Ok(text) => {
      files.insert("index.ts".to_owned(), text);
    },
    Err(e) => errors.push(ProjectError::Codegen(e)),
  }
  (files, errors)
}

fn contract_output_path(namespace: &str, name: &ModuleName) -> String {
  match &name.namespace {
    Some(ns) if *ns.0 == *namespace => name.name.to_string(),
    Some(ns) => format!("{}/{}", ns.0, name.name),
    None => name.name.to_string(),
  }
}

/// Iterative fixed-point pass so contracts referencing sibling contracts
/// resolve cleanly regardless of alphabetical file order.
fn analyze_contracts(
  project: &ProjectFiles,
  namespace: &str,
  home: Option<&NamespaceName>,
  host: &mut Hosts<'_>,
  interfaces: &mut Vec<(String, ModuleInterface)>,
  errors: &mut Vec<ProjectError>,
) {
  let target = project
    .manifest
    .project
    .as_ref()
    .map_or_else(TargetId::kadena, |p| p.target.clone());
  let mut check_options = CheckOptions::for_target(target);
  check_options.lower = project.manifest.lower_options();

  let mut pending: Vec<usize> = (0..project.contracts.len()).collect();
  while !pending.is_empty() {
    let mut deferred = Vec::new();
    let mut progressed = false;
    for &idx in &pending {
      let file = &project.contracts[idx];
      let analysis = analyze_with_target(&file.path, &file.text, host, home, &check_options).analysis;
      let has_error = analysis.diagnostics.iter().any(|d| d.severity == Severity::Error);
      if has_error {
        deferred.push(idx);
        continue;
      }
      progressed = true;
      for m in analysis.modules {
        host.own.insert(m.data.name().clone(), m.data.clone());
        interfaces.push((contract_output_path(namespace, &m.interface.name), m.interface));
      }
    }
    if !progressed {
      for idx in deferred {
        let file = &project.contracts[idx];
        let analysis = analyze_with_target(&file.path, &file.text, host, home, &check_options).analysis;
        let mut failed = Vec::new();
        for d in &analysis.diagnostics {
          if d.severity == Severity::Error {
            failed.push(d.span.clone());
            errors.push(ProjectError::Source {
              file: file.path.clone(),
              line: d.span.start.line + 1,
              col: d.span.start.col + 1,
              message: d.message.clone(),
            });
          }
        }
        for m in analysis.modules {
          let span = match &m.data {
            ModuleData::Module(x) => x.span.clone(),
            ModuleData::Interface(x) => x.span.clone(),
          };
          let clean = !failed.iter().any(|s| s.start >= span.start && s.end <= span.end);
          host.own.insert(m.data.name().clone(), m.data.clone());
          if clean {
            interfaces.push((contract_output_path(namespace, &m.interface.name), m.interface));
          }
        }
      }
      break;
    }
    pending = deferred;
  }
}

fn module_name(name: &str) -> ModuleName {
  match name.rsplit_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(Text::from(ns)))),
    None => ModuleName::new(name, None),
  }
}

/// The project's own modules so far, then the packages', then what every
/// network has.
struct Hosts<'a> {
  target: &'a TargetModules,
  packages: &'a dyn Host,
  own: BTreeMap<ModuleName, ModuleData>,
}

impl Host for Hosts<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self
      .own
      .get(name)
      .cloned()
      .or_else(|| self.packages.module(name))
      .or_else(|| self.target.module(name))
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    self.packages.read(path)
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    self.packages.packages()
  }
}

#[cfg(test)]
mod tests {
  use std::collections::{BTreeMap, BTreeSet};

  use kda_pact_project::ProjectFiles;
  use kda_pact_repl::check::Disk;

  use super::generate;
  use crate::Options;

  #[test]
  fn generate_honors_manifest_language_options() {
    let mut files = BTreeMap::new();
    files.insert(
      "pact.toml".to_owned(),
      r#"
[project]
name = "sugared"
namespace = "free"
contracts = ["pact/*.pact"]

[language]
extended-types = true
syntax-sugars = true
"#
      .to_owned(),
    );
    files.insert(
      "pact/vault.pact".to_owned(),
      r"
(module vault G
  (defcap G () true)
  (defschema entry
    owner:string
    amount:decimal)
  (defun make-entry:object{entry} (owner:string amount:decimal)
    { 'owner, 'amount })
)
"
      .to_owned(),
    );
    let project = ProjectFiles::from_memory(&files).unwrap();
    let (generated, errors) = generate(&project, &Disk, &BTreeSet::new(), Options::default());
    assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
    let vault = generated.get("vault.ts").expect("vault.ts should be generated");
    assert!(vault.contains("export interface Entry"), "{vault}");
    assert!(
      vault.contains("makeEntry(owner: string, amount: P.PactDecimal): Entry;"),
      "{vault}"
    );
  }
}
