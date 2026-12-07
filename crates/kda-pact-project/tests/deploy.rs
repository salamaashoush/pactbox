//! Deploys on the in-process network, served as `pact server --chains`
//! serves it and reached over loopback through `NodeApi`, the path every
//! deploy takes: install, skip what is unchanged, upgrade what changed,
//! refuse a changed interface before sending anything, dry runs, and
//! principal namespaces.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kda_pact_network::{ChainGraph, Miner, MiningPolicy};
use kda_pact_project::{
  Chains, Code, Data, DataSource, DependencyUnit, DeployOptions, DeployStep, PlanInput, PlanOptions, ProjectFiles,
  Report, Secrets, Status, TargetModules, When, deploy, scaffold,
};
use kda_pact_server::{AccessLog, MiningMode, NodeConfig, spawn_node};
use kda_pact_value::json::Json;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// What a local network with the prelude has, and no dependencies.
fn input() -> Fallible<PlanInput> {
  Ok(PlanInput {
    target: TargetModules::development(&kda_pact_network::prelude())?,
    dependencies: Vec::new(),
  })
}

/// A network of two chains with the development genesis; its URL.
fn serve() -> Fallible<String> {
  serve_with(false)
}

/// [`serve`], with the post-quantum fork from genesis where asked.
fn serve_with(post_quantum: bool) -> Fallible<String> {
  let config = NodeConfig {
    port: 0,
    graph: ChainGraph::parse("2").ok_or("no graph of two chains")?,
    network_id: "development".to_owned(),
    genesis: true,
    mining: MiningMode::OnDemand(MiningPolicy::devnet()),
    miner: Miner::none(),
    packages: kda_pact_network::prelude(),
    indexer: None,
    header_stream: false,
    persist_dir: None,
    post_quantum,
  };
  Ok(format!("http://{}", spawn_node(&config, AccessLog::Stdout)?))
}

/// A new project, `pact new todos` on two chains, in a fresh directory.
fn project(name: &str) -> Fallible<PathBuf> {
  let dir = std::env::temp_dir().join(format!("kda-pact-project-{}-{name}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  for file in scaffold("todos")? {
    let path = dir.join(&file.path);
    std::fs::create_dir_all(path.parent().ok_or("a file at the root")?)?;
    std::fs::write(path, file.contents.replace("chains = \"petersen\"", "chains = 2"))?;
  }
  Ok(dir)
}

fn run(root: &Path, url: &str, dry_run: bool, plan: PlanOptions) -> Fallible<Report> {
  let files = ProjectFiles::load(root)?;
  let options = DeployOptions {
    dry_run,
    plan,
    url: Some(url.to_owned()),
    ..DeployOptions::default()
  };
  let secrets = Secrets {
    env: &|_| None,
    keystore: &|name, _| Err(format!("no keystore key {name} in tests")),
  };
  Ok(deploy(&files, "local", &options, &secrets, input()?)?)
}

/// Each step's status on each chain, as `step chain status action`.
fn summary(report: &Report) -> Vec<String> {
  report
    .outcomes
    .iter()
    .map(|o| format!("{} {} {:?} {}", o.step, o.chain, o.status, o.action))
    .collect()
}

fn edit(root: &Path, path: &str, from: &str, to: &str) -> Fallible<()> {
  let file = root.join(path);
  let text = std::fs::read_to_string(&file)?;
  if !text.contains(from) {
    return Err(format!("{path} has no {from:?}").into());
  }
  Ok(std::fs::write(file, text.replace(from, to))?)
}

#[test]
fn an_slh_dsa_deployer_deploys_to_a_post_quantum_network_and_nowhere_else() {
  let root = project("post-quantum").unwrap();
  edit(
    &root,
    "pact.toml",
    "accounts = [\"alice\", \"bob\"]",
    "post-quantum = true\naccounts = [\"alice\", { name = \"carol\", scheme = \"SLH-DSA-SHA2-128s\" }]",
  )
  .unwrap();
  edit(
    &root,
    "pact.toml",
    "deployer = { dev = \"alice\" }",
    "deployer = { dev = \"carol\" }",
  )
  .unwrap();

  let url = serve_with(true).unwrap();
  let report = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(report.ok(), "{:#?}", report.outcomes);
  assert!(
    summary(&report).contains(&"pact/todos.pact 1 Done install".to_owned()),
    "{:#?}",
    report.outcomes
  );
  let carol = report
    .outcomes
    .iter()
    .find(|o| o.step == "fund carol")
    .map(|o| o.detail.clone())
    .unwrap_or_default();
  assert!(carol.contains("q:"), "{carol}");

  // A network without the fork refuses the deployer's key with the node's
  // own text, at the first step that names it.
  let released = serve_with(false).unwrap();
  let refused = run(&root, &released, false, PlanOptions::default()).unwrap();
  assert!(!refused.ok());
  let detail = refused
    .outcomes
    .iter()
    .find(|o| o.status == Status::Failed || o.status == Status::Refused)
    .map(|o| o.detail.clone())
    .unwrap_or_default();
  assert!(detail.contains("Invalid keyset format"), "{detail}");
}

#[test]
fn deploys_skips_upgrades_and_refuses() {
  let url = serve().unwrap();
  let root = project("lifecycle").unwrap();

  let first = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(first.ok(), "{:#?}", first.outcomes);
  assert_eq!(
    summary(&first),
    [
      "namespace 0 Done define",
      "namespace 1 Done define",
      "keyset admin 0 Done define",
      "keyset admin 1 Done define",
      "fund alice 0 Done fund",
      "fund alice 1 Done fund",
      "fund bob 0 Done fund",
      "fund bob 1 Done fund",
      "pact/todos.pact 0 Done install",
      "pact/todos.pact 1 Done install",
    ]
  );
  assert_eq!(first.namespace.as_deref(), Some("todos"));
  let journal = std::fs::read_to_string(root.join(".pact/deployments/local/journal.jsonl")).unwrap();
  assert!(journal.lines().next().unwrap().contains("\"type\":\"network\""));
  assert_eq!(journal.matches("\"type\":\"prepared\"").count(), 10);
  assert_eq!(journal.matches("\"type\":\"result\"").count(), 10);
  assert!(!root.join(".pact/deployments/local/journal.lock").exists());

  let again = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(again.ok());
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
  assert!(again.outcomes.iter().all(|o| o.status == Status::Skipped));

  let defun = "  (defun get-todos:[object{todo}]";
  let added = "  (defun count-todos:integer ()\n    (length (keys todos)))\n\n  (defun get-todos:[object{todo}]";
  edit(&root, "pact/todos.pact", defun, added).unwrap();
  let planned = run(&root, &url, true, PlanOptions::default()).unwrap();
  let file: Vec<&_> = planned
    .outcomes
    .iter()
    .filter(|o| o.step == "pact/todos.pact")
    .collect();
  assert_eq!(file.len(), 2);
  assert!(
    file
      .iter()
      .all(|o| o.status == Status::Planned && o.action == "upgrade" && o.gas.is_some())
  );
  assert!(file[0].detail.starts_with("todos.todos: "), "{}", file[0].detail);
  assert_eq!(planned.sent(), 0);

  let upgraded = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(upgraded.ok(), "{:#?}", upgraded.outcomes);
  assert_eq!(upgraded.sent(), 2);
  assert!(
    upgraded
      .outcomes
      .iter()
      .filter(|o| o.status == Status::Done)
      .all(|o| o.step == "pact/todos.pact" && o.action == "upgrade")
  );
  assert_eq!(run(&root, &url, false, PlanOptions::default()).unwrap().sent(), 0);

  let interface = "(namespace \"todos\")\n\n(interface greeter\n  (defun greet:string (name:string)))\n";
  std::fs::write(root.join("pact/greeter.pact"), interface).unwrap();
  let installed = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(installed.ok(), "{:#?}", installed.outcomes);
  assert_eq!(installed.sent(), 2);

  edit(
    &root,
    "pact/greeter.pact",
    "(name:string)",
    "(name:string greeting:string)",
  )
  .unwrap();
  edit(&root, "pact/todos.pact", "count-todos", "todo-count").unwrap();
  let refused = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(!refused.ok());
  assert_eq!(refused.sent(), 0, "{:#?}", refused.outcomes);
  let refusal = &refused.outcomes[0];
  assert_eq!(
    (refusal.step.as_str(), refusal.status),
    ("pact/greeter.pact", Status::Refused)
  );
  assert!(
    refusal.detail.starts_with("interface todos.greeter changed"),
    "{}",
    refusal.detail
  );
}

#[test]
fn a_principal_namespace_is_derived_and_defined_once() {
  let url = serve().unwrap();
  let root = project("principal").unwrap();
  std::fs::remove_file(root.join("pact/todos.pact")).unwrap();
  edit(
    &root,
    "pact.toml",
    "accounts = [\"alice\", \"bob\"]\nnamespace = \"todos\"",
    "accounts = [\"alice\"]\nnamespace = { principal = \"admin\" }",
  )
  .unwrap();

  let first = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(first.ok(), "{:#?}", first.outcomes);
  let namespace = first.namespace.clone().unwrap();
  assert!(namespace.starts_with("n_") && namespace.len() == 42, "{namespace}");
  let define: Vec<&_> = first.outcomes.iter().filter(|o| o.step == "namespace").collect();
  assert!(define.iter().all(|o| o.status == Status::Done && o.action == "define"));
  let keyset = first.outcomes.iter().find(|o| o.step == "keyset admin").unwrap();
  assert_eq!(keyset.detail, format!("{namespace}.admin"));

  let again = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
  assert_eq!(again.namespace, Some(namespace));
}

#[test]
fn a_once_step_runs_once_with_its_scoped_signature() {
  let url = serve().unwrap();
  let root = project("transfer").unwrap();
  std::fs::remove_file(root.join("pact/todos.pact")).unwrap();
  let alice = kda_pact_project::DevAccount::project(
    "todos",
    &kda_pact_project::LocalAccount {
      name: "alice".to_owned(),
      scheme: kda_pact_api::Scheme::Ed25519,
    },
  )
  .account;
  let transfer = format!("(coin.TRANSFER \\\"{alice}\\\" \\\"sender01\\\" 1.0)");
  let step = format!(
    "\n[[deploy]]\nname = \"pay\"\ncode = \"(coin.transfer \\\"{alice}\\\" \\\"sender01\\\" 1.0)\"\nsigners = [{{ name = \"deployer\", caps = [\"{transfer}\"] }}]\n"
  );
  let manifest = root.join("pact.toml");
  let text = std::fs::read_to_string(&manifest).unwrap() + &step;
  std::fs::write(&manifest, text).unwrap();

  let first = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(first.ok(), "{:#?}", first.outcomes);
  let paid: Vec<&_> = first.outcomes.iter().filter(|o| o.step == "pay").collect();
  assert_eq!(paid.len(), 2);
  assert!(paid.iter().all(|o| o.status == Status::Done && o.action == "run"));

  let again = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
  let skipped = again.outcomes.iter().find(|o| o.step == "pay").unwrap();
  assert_eq!(skipped.detail, "ran in an earlier deploy");
}

#[test]
fn an_upgrade_that_breaks_callers_needs_accepting() {
  let url = serve().unwrap();
  let root = project("breaking").unwrap();
  assert!(run(&root, &url, false, PlanOptions::default()).unwrap().ok());
  edit(
    &root,
    "pact/todos.pact",
    "(defun get-todos:[object{todo}] (owner:string)",
    "(defun get-todos:[object{todo}] (owner:string limit:integer)",
  )
  .unwrap();
  let broken = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert_eq!(broken.sent(), 0);
  let refusal = &broken.outcomes[0];
  assert_eq!(
    (refusal.step.as_str(), refusal.status),
    ("pact/todos.pact", Status::Refused)
  );
  assert_eq!(
    refusal.detail,
    "upgrading todos.todos would break its callers: it gives defun get-todos 2 arguments rather than 1; pass --accept-breaking todos.todos if that is intended"
  );
  let accepted = PlanOptions {
    accept_breaking: vec!["todos".to_owned()],
    ..PlanOptions::default()
  };
  let forced = run(&root, &url, false, accepted).unwrap();
  assert!(forced.ok(), "{:#?}", forced.outcomes);
  assert_eq!(forced.sent(), 2);
}

#[test]
fn accept_all_breaking_allows_breaking_upgrades_on_local_network() {
  let url = serve().unwrap();
  let root = project("accept-all-breaking").unwrap();
  assert!(run(&root, &url, false, PlanOptions::default()).unwrap().ok());
  edit(
    &root,
    "pact/todos.pact",
    "(defun get-todos:[object{todo}] (owner:string)",
    "(defun get-todos:[object{todo}] (owner:string limit:integer)",
  )
  .unwrap();
  // Strict by default.
  let strict = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert_eq!(strict.sent(), 0);
  assert_eq!(strict.outcomes[0].status, Status::Refused);

  // `accept_all_breaking: true` (as `pact dev` sets) succeeds on local networks.
  let files = ProjectFiles::load(&root).unwrap();
  let options = DeployOptions {
    url: Some(url),
    accept_all_breaking: true,
    ..DeployOptions::default()
  };
  let secrets = Secrets {
    env: &|_| None,
    keystore: &|_, _| Err("no keystore".to_owned()),
  };
  let input = PlanInput {
    target: TargetModules::development(&kda_pact_network::prelude()).unwrap(),
    dependencies: Vec::new(),
  };
  let dev_upgrade = deploy(&files, "local", &options, &secrets, input).unwrap();
  assert!(dev_upgrade.ok(), "{:#?}", dev_upgrade.outcomes);
  assert_eq!(dev_upgrade.sent(), 2);
}

#[test]
fn a_project_is_bound_into_its_principal_namespace() {
  let url = serve().unwrap();
  let root = project("bound").unwrap();
  edit(
    &root,
    "pact.toml",
    "accounts = [\"alice\", \"bob\"]\nnamespace = \"todos\"",
    "accounts = [\"alice\"]\nnamespace = { principal = \"admin\" }",
  )
  .unwrap();
  let first = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(first.complete(), "{:#?}", first.outcomes);
  let ns = first.namespace.clone().unwrap();
  assert!(ns.starts_with("n_"), "{ns}");
  let install = first.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!((install.status, install.action), (Status::Done, "install"));
  assert_eq!(install.detail, format!("{ns}.todos"));

  edit(
    &root,
    "pact/todos.pact",
    "  (defun get-todos:[object{todo}]",
    "  (defun count-todos:integer ()\n    (length (keys todos)))\n\n  (defun get-todos:[object{todo}]",
  )
  .unwrap();
  let upgraded = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert!(upgraded.complete(), "{:#?}", upgraded.outcomes);
  assert_eq!(upgraded.sent(), 2);
  let upgrade = upgraded.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!(upgrade.action, "upgrade");
  assert!(
    upgrade.detail.starts_with(&format!("{ns}.todos: ")),
    "{}",
    upgrade.detail
  );
  assert_eq!(run(&root, &url, false, PlanOptions::default()).unwrap().sent(), 0);
}

#[test]
fn an_upgrade_using_an_unbound_name_is_refused() {
  let url = serve().unwrap();
  let root = project("unbound").unwrap();
  assert!(run(&root, &url, false, PlanOptions::default()).unwrap().complete());
  edit(
    &root,
    "pact/todos.pact",
    "  (defun get-todos:[object{todo}]",
    "  (defun extra:integer () (undefined-thing 1))\n\n  (defun get-todos:[object{todo}]",
  )
  .unwrap();
  let refused = run(&root, &url, false, PlanOptions::default()).unwrap();
  assert_eq!(refused.sent(), 0, "{:#?}", refused.outcomes);
  let outcome = refused.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!(outcome.status, Status::Refused);
  assert!(outcome.detail.contains("undefined-thing"), "{}", outcome.detail);
}

#[test]
fn a_contract_without_a_module_is_refused_before_anything_runs() -> Fallible<()> {
  let url = serve()?;
  let root = project("moduleless")?;
  std::fs::write(root.join("pact/setup.pact"), "(+ 1 2)\n")?;
  let refused = run(&root, &url, false, PlanOptions::default())
    .err()
    .ok_or("the plan built")?;
  assert!(
    refused
      .to_string()
      .contains("pact/setup.pact defines no module or interface"),
    "{refused}"
  );
  Ok(())
}

fn run_with_input(root: &Path, url: &str, input: PlanInput) -> Fallible<Report> {
  let files = ProjectFiles::load(root)?;
  let options = DeployOptions {
    url: Some(url.to_owned()),
    ..DeployOptions::default()
  };
  let secrets = Secrets {
    env: &|_| None,
    keystore: &|name, _| Err(format!("no keystore key {name} in tests")),
  };
  Ok(deploy(&files, "local", &options, &secrets, input)?)
}

#[test]
fn package_data_upgrade_false_does_not_clobber_upgrade_true() -> Fallible<()> {
  let url = serve()?;
  let root = project("upgrade-data")?;
  std::fs::remove_file(root.join("pact/todos.pact"))?;
  edit(
    &root,
    "pact.toml",
    "accounts = [\"alice\", \"bob\"]\nnamespace = \"todos\"",
    "accounts = [\"alice\"]\nnamespace = { principal = \"admin\" }\nbind = { \"dep\" = { principal = \"admin\" } }",
  )?;

  let make_input = |extra_defun: &str| -> Fallible<PlanInput> {
    let source = format!(
      "(namespace (read-msg 'ns))\n\
       (module ledger \"dep.dep-admin\"\n\
         (defschema item name:string)\n\
         (deftable items:{{item}})\n\
         (defun count:integer () (length (keys items)))\n\
         {extra_defun}\n\
       )\n\
       (if (read-msg 'upgrade)\n\
         [\"upgraded\"]\n\
         [(create-table items)])\n"
    );
    Ok(PlanInput {
      target: TargetModules::development(&kda_pact_network::prelude())?,
      dependencies: vec![DependencyUnit {
        package: "dep".to_owned(),
        home: "dep".to_owned(),
        path: "ledger.pact".to_owned(),
        text: source,
        data: BTreeMap::from([
          ("ns".to_owned(), DataSource::Namespace),
          // Explicitly declaring `upgrade = false` in `[package.data]` must NOT
          // override `upgrade = true` when upgrading!
          ("upgrade".to_owned(), DataSource::Value(Json::Bool(false))),
        ]),
        keysets: BTreeMap::from([("dep-admin".to_owned(), "admin".to_owned())]),
        names: vec!["dep-admin".to_owned(), "ledger".to_owned()],
        deploy: Vec::new(),
      }],
    })
  };

  let installed = run_with_input(&root, &url, make_input("")?)?;
  assert!(installed.complete(), "{:#?}", installed.outcomes);
  assert!(
    installed
      .outcomes
      .iter()
      .any(|o| o.step == "dep/ledger.pact" && o.status == Status::Done && o.action == "install"),
    "{:#?}",
    installed.outcomes
  );

  // Upgrading runs `(if (read-msg 'upgrade) ... (create-table items))`. If
  // `[package.data]`'s `upgrade = false` clobbered `upgrade = true`,
  // `(create-table items)` would fail with "Table already exists".
  let upgraded = run_with_input(&root, &url, make_input("(defun version:integer () 2)")?)?;
  assert!(upgraded.complete(), "{:#?}", upgraded.outcomes);
  assert!(
    upgraded
      .outcomes
      .iter()
      .any(|o| o.step == "dep/ledger.pact" && o.status == Status::Done && o.action == "upgrade"),
    "{:#?}",
    upgraded.outcomes
  );
  Ok(())
}

fn bound_dep_input() -> Fallible<PlanInput> {
  let data = BTreeMap::from([
    ("ns".to_owned(), DataSource::Namespace),
    ("dep_ks".to_owned(), DataSource::Keyset("dep-admin".to_owned())),
  ]);
  let keysets = BTreeMap::from([("dep-admin".to_owned(), "admin".to_owned())]);
  let names = vec!["dep-admin".to_owned(), "a".to_owned(), "b".to_owned()];
  Ok(PlanInput {
    target: TargetModules::development(&kda_pact_network::prelude())?,
    dependencies: vec![
      // Intentionally list `a.pact` before `b.pact` (which `a` uses) to ensure
      // topological sorting keeps all of `dep`'s files before `dep`'s deploy steps.
      DependencyUnit {
        package: "dep".to_owned(),
        home: "dep".to_owned(),
        path: "a.pact".to_owned(),
        text: "(namespace (read-msg 'ns))\n\
               (module a GOVERNANCE\n\
                 (use dep.b)\n\
                 (defcap GOVERNANCE () (enforce-guard \"dep.dep-admin\"))\n\
                 (defschema state ready:bool)\n\
                 (deftable states:{state})\n\
                 (defun init:string (flag:bool)\n\
                   (with-capability (GOVERNANCE)\n\
                     (insert states \"init\" { \"ready\": (and flag (dep.b.yes)) })))\n\
                 (defun is-init:bool () (at 'ready (read states \"init\"))))\n\
               (if (read-msg 'upgrade) [\"up\"] [(create-table states)])\n"
          .to_owned(),
        data: data.clone(),
        keysets: keysets.clone(),
        names: names.clone(),
        deploy: Vec::new(),
      },
      DependencyUnit {
        package: "dep".to_owned(),
        home: "dep".to_owned(),
        path: "b.pact".to_owned(),
        text: "(namespace (read-msg 'ns))\n\
               (module b \"dep.dep-admin\"\n\
                 (defun yes:bool () true))\n"
          .to_owned(),
        data,
        keysets,
        names,
        deploy: vec![
          DeployStep {
            name: "manager-init".to_owned(),
            code: Code::Inline(
              ";; Initialize manager\n(namespace (read-string 'ns))\n(dep.a.init (read-msg 'flag))\n".to_owned(),
            ),
            data: Some(Data::Inline(Json::Object(BTreeMap::from([(
              "flag".to_owned(),
              Json::Bool(true),
            )])))),
            after: Vec::new(),
            when: When::Once,
            chains: Chains::All,
            check: None,
            signers: Vec::new(),
          },
          DeployStep {
            name: "post-check".to_owned(),
            code: Code::Inline("(enforce (a.is-init) \"not initialized\")".to_owned()),
            data: None,
            after: Vec::new(),
            when: When::Once,
            chains: Chains::All,
            check: None,
            signers: Vec::new(),
          },
          DeployStep {
            name: "upgrade-only".to_owned(),
            code: Code::Inline("(enforce false \"must not run\")".to_owned()),
            data: None,
            after: Vec::new(),
            when: When::Upgrade,
            chains: Chains::All,
            check: None,
            signers: Vec::new(),
          },
        ],
      },
    ],
  })
}

#[test]
fn bound_dependency_deploy_steps_run_after_its_modules_and_skip_upgrades() -> Fallible<()> {
  let url = serve()?;
  let root = project("bound-dep-steps")?;
  std::fs::remove_file(root.join("pact/todos.pact"))?;
  edit(
    &root,
    "pact.toml",
    "accounts = [\"alice\", \"bob\"]\nnamespace = \"todos\"",
    "accounts = [\"alice\"]\nnamespace = { principal = \"admin\" }\nbind = { \"dep\" = { principal = \"admin\" } }",
  )?;
  std::fs::write(
    root.join("pact/app.pact"),
    "(namespace \"todos\")\n\
     (module app \"todos.admin\"\n\
       (use dep.a)\n\
       (defun check:bool () (dep.a.is-init)))\n",
  )?;

  let first = run_with_input(&root, &url, bound_dep_input()?)?;
  assert!(first.complete(), "{:#?}", first.outcomes);
  let step_order: Vec<&str> = first
    .outcomes
    .iter()
    .filter(|o| o.chain == kda_pact_network::ChainId(0))
    .map(|o| o.step.as_str())
    .collect();
  let b_pos = step_order.iter().position(|&s| s == "dep/b.pact").ok_or("missing b")?;
  let a_pos = step_order.iter().position(|&s| s == "dep/a.pact").ok_or("missing a")?;
  let init_pos = step_order
    .iter()
    .position(|&s| s == "dep/manager-init")
    .ok_or("missing manager-init")?;
  let check_pos = step_order
    .iter()
    .position(|&s| s == "dep/post-check")
    .ok_or("missing post-check")?;
  let app_pos = step_order
    .iter()
    .position(|&s| s == "pact/app.pact")
    .ok_or("missing app")?;
  assert!(b_pos < a_pos, "{step_order:?}");
  assert!(a_pos < init_pos, "{step_order:?}");
  assert!(init_pos < check_pos, "{step_order:?}");
  assert!(check_pos < app_pos, "{step_order:?}");
  assert!(!step_order.contains(&"dep/upgrade-only"), "{step_order:?}");

  // Second deploy skips everything (including `dep/manager-init` and `dep/post-check`).
  let again = run_with_input(&root, &url, bound_dep_input()?)?;
  assert!(again.complete(), "{:#?}", again.outcomes);
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
  assert!(
    again
      .outcomes
      .iter()
      .any(|o| o.step == "dep/manager-init" && o.status == Status::Skipped && o.detail == "ran in an earlier deploy")
  );
  Ok(())
}
