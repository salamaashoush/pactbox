//! Generated TypeScript for real contracts, compared with the files in
//! `tests/golden` (`UPDATE_SNAPSHOTS=1` rewrites them), and type-checked
//! with `tsc --strict` against the client's declarations together with
//! `tests/ts/usage.ts`, which uses them as an application would.

#[cfg(test)]
mod golden {
  use std::collections::BTreeMap;
  use std::path::{Path, PathBuf};
  use std::process::Command;
  use std::sync::Arc;

  use kda_pact_api::DescribedNamespace;
  use kda_pact_codegen::{Options, index, module};
  use kda_pact_ir::ModuleData;
  use kda_pact_project::TargetModules;
  use kda_pact_repl::check::{Host, analyze_in};
  use kda_pact_typecheck::ModuleInterface;
  use kda_pact_value::{ModuleName, NamespaceName};

  fn here() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
  }

  fn refs() -> Option<PathBuf> {
    let dir = std::env::var_os("KADENA_REFS").map_or_else(|| here().join("../../../kadena-refs"), PathBuf::from);
    dir.join("marmalade").is_dir().then_some(dir)
  }

  /// Every Chainweb network's modules, then the files loaded so far.
  struct Loaded {
    base: TargetModules,
    modules: BTreeMap<ModuleName, ModuleData>,
    interfaces: BTreeMap<ModuleName, ModuleInterface>,
  }

  impl Host for Loaded {
    fn module(&self, name: &ModuleName) -> Option<ModuleData> {
      self.modules.get(name).cloned().or_else(|| self.base.module(name))
    }

    fn read(&self, _: &str) -> Option<Arc<str>> {
      None
    }
  }

  impl Loaded {
    fn new() -> Self {
      Self {
        base: TargetModules::development(&kda_pact_network::prelude()).unwrap(),
        modules: BTreeMap::new(),
        interfaces: BTreeMap::new(),
      }
    }

    fn load(&mut self, name: &str, text: &str, namespace: &str) {
      let ns = NamespaceName(namespace.into());
      let analysis = analyze_in(name, text, self, Some(&ns));
      let errors: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| format!("{name}:{}: {}", d.span.start.line + 1, d.message))
        .collect();
      assert!(errors.is_empty(), "{errors:#?}");
      for m in analysis.modules {
        self.modules.insert(m.data.name().clone(), m.data);
        self.interfaces.insert(m.interface.name.clone(), m.interface);
      }
    }

    fn interface(&self, name: &str) -> ModuleInterface {
      let name = match name.rsplit_once('.') {
        Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(ns.into()))),
        None => ModuleName::new(name, None),
      };
      self
        .interfaces
        .get(&name)
        .cloned()
        .or_else(|| self.base.interface(&name))
        .unwrap_or_else(|| panic!("no module {name}"))
    }
  }

  /// Each golden file's name, interface and namespace.
  fn goldens() -> Vec<(&'static str, ModuleInterface, DescribedNamespace)> {
    let mut loaded = Loaded::new();
    let escrow = std::fs::read_to_string(here().join("tests/fixtures/escrow.pact")).unwrap();
    loaded.load("escrow.pact", &escrow, "app");
    let mut out = vec![
      ("coin", loaded.interface("coin"), DescribedNamespace::Root),
      ("fungible-v2", loaded.interface("fungible-v2"), DescribedNamespace::Root),
      (
        "guards",
        loaded.interface("util.guards"),
        DescribedNamespace::Fixed("util".into()),
      ),
      (
        "escrow",
        loaded.interface("app.escrow"),
        DescribedNamespace::Bound("app".into()),
      ),
    ];
    match refs() {
      Some(refs) => {
        let pact = refs.join("marmalade/pact");
        for (file, ns) in MARMALADE {
          let text = std::fs::read_to_string(pact.join(file)).unwrap();
          loaded.load(file, &text, ns);
        }
        out.push((
          "ledger",
          loaded.interface("marmalade-v2.ledger"),
          DescribedNamespace::Bound("marmalade-v2".into()),
        ));
        out.push((
          "poly-fungible-v3",
          loaded.interface("kip.poly-fungible-v3"),
          DescribedNamespace::Fixed("kip".into()),
        ));
      },
      None => eprintln!("no kadena-refs checkout with marmalade: the marmalade goldens are not checked"),
    }
    out
  }

  /// Marmalade's files in deploy order (`kda-community/marmalade`), as far
  /// as the ledger needs them.
  const MARMALADE: [(&str, &str); 9] = [
    ("kip/token-policy-v2.pact", "kip"),
    ("kip/poly-fungible-v3.pact", "kip"),
    ("kip/updatable-uri-policy-v1.pact", "kip"),
    ("marmalade-ns/ns-contract-admin.pact", "marmalade-v2"),
    ("ledger/ledger.interface.pact", "marmalade-v2"),
    ("ledger/ledger-v2.interface.pact", "marmalade-v2"),
    ("policy-manager/sale.interface.pact", "marmalade-v2"),
    ("policy-manager/policy-manager.pact", "marmalade-v2"),
    ("ledger/ledger.pact", "marmalade-v2"),
  ];

  fn generated() -> Vec<(String, String, String)> {
    let goldens = goldens();
    goldens
      .into_iter()
      .map(|(name, interface, ns)| {
        let g = module(&interface, ns, Options::default()).unwrap();
        (name.to_owned(), g.export, g.text)
      })
      .collect()
  }

  #[test]
  fn generated_modules_match_their_goldens() {
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some();
    let mut failed = Vec::new();
    for (name, _, text) in generated() {
      let path = here().join(format!("tests/golden/{name}.ts"));
      if update {
        std::fs::write(&path, &text).unwrap();
      } else if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        failed.push(name);
      }
    }
    assert!(
      failed.is_empty(),
      "out of date (UPDATE_SNAPSHOTS=1 rewrites them): {failed:?}"
    );
  }

  /// `tsc` from `TSC`, a `node_modules` in the repository, or the path.
  fn tsc() -> Option<PathBuf> {
    if let Some(t) = std::env::var_os("TSC") {
      return Some(PathBuf::from(t));
    }
    let local = here().join("../../playground/node_modules/.bin/tsc");
    if local.is_file() {
      return Some(local);
    }
    Command::new("tsc").arg("--version").output().ok()?;
    Some(PathBuf::from("tsc"))
  }

  fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
  }

  #[test]
  fn generated_modules_type_check() {
    let Some(tsc) = tsc() else {
      eprintln!("no tsc (set TSC): generated TypeScript is not type-checked");
      return;
    };
    let marmalade = refs().is_some();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("codegen-tsc");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let generated = generated();
    let mut exports = Vec::new();
    for (name, export, text) in &generated {
      write(&dir, &format!("{name}.ts"), text);
      exports.push((export.clone(), name.clone()));
    }
    write(&dir, "index.ts", &index(&exports).unwrap());
    let ts = here().join("tests/ts");
    write(&dir, "usage.ts", &std::fs::read_to_string(ts.join("usage.ts")).unwrap());
    if marmalade {
      write(
        &dir,
        "usage-marmalade.ts",
        &std::fs::read_to_string(ts.join("usage-marmalade.ts")).unwrap(),
      );
    }
    let runtime = here().join("../../packages/runtime/src");
    let path = |file: &str| runtime.join(file).display().to_string();
    let tsconfig = format!(
      r#"{{
  "compilerOptions": {{
    "strict": true,
    "noEmit": true,
    "target": "es2022",
    "module": "esnext",
    "moduleResolution": "bundler",
    "noUnusedLocals": true,
    "exactOptionalPropertyTypes": true,
    "lib": ["esnext", "dom"],
    "types": [],
    "paths": {{ "@pact-toolbox/wasm": [{}], "\u0023native": [{}] }}
  }},
  "include": ["*.ts"]
}}
"#,
      kda_pact_value::json::Json::String(path("index.ts")).encode(),
      kda_pact_value::json::Json::String(path("native-module.d.ts")).encode(),
    );
    write(&dir, "tsconfig.json", &tsconfig);
    let out = Command::new(&tsc)
      .arg("-p")
      .arg(dir.join("tsconfig.json"))
      .output()
      .unwrap();
    assert!(
      out.status.success(),
      "tsc failed:\n{}{}",
      String::from_utf8_lossy(&out.stdout),
      String::from_utf8_lossy(&out.stderr)
    );
  }
}
