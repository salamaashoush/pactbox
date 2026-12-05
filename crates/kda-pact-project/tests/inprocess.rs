//! The engine on an in-process network, as the playground runs it: the
//! project held in memory, the network's own `/local`, mempool and results.

use std::collections::BTreeMap;

use kda_pact_api::UserSig;
use kda_pact_network::{ChainGraph, ChainwebVersion, Mining, Network, NetworkConfig};
use kda_pact_project::{
  Halt, Journal, KeyRing, Plan, PlanInput, PlanOptions, ProjectFiles, Run, Status, TargetModules, deploy_in_process,
  dev_accounts, scaffold,
};

#[test]
fn a_project_in_memory_deploys_to_an_in_process_network() {
  let files: BTreeMap<String, String> = scaffold("todos")
    .unwrap()
    .into_iter()
    .map(|f| (f.path, f.contents.replace("chains = \"petersen\"", "chains = 2")))
    .collect();
  let project = ProjectFiles::from_memory(&files).unwrap();
  let graph = ChainGraph::parse("2").unwrap();
  let mut network = Network::new(NetworkConfig {
    version: ChainwebVersion {
      name: "development".to_owned(),
      ..ChainwebVersion::development_with(graph)
    },
    mining: Mining::Manual,
    ..NetworkConfig::development()
  })
  .unwrap();
  let net = &project.manifest.networks["local"];
  let mut keys = KeyRing::load("todos", net, false, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })
  .unwrap();
  for a in dev_accounts("todos", net) {
    keys.insert(a.name.clone(), a.key());
  }
  let target = TargetModules::development(&kda_pact_network::prelude()).unwrap();
  let plan = || {
    let input = PlanInput {
      target: target.clone(),
      dependencies: Vec::new(),
    };
    Plan::build(&project, "local", &keys, PlanOptions::default(), input).unwrap()
  };

  let mut seen = Vec::new();
  let (report, records) = deploy_in_process(&mut network, plan(), Journal::default(), &keys, &mut |r| {
    seen.push(r.clone());
  });
  assert!(report.complete(), "{:#?}", report.outcomes);
  // Each record reaches the caller as it is written, in the journal's order.
  assert_eq!(seen, records[1..], "the network record comes first, from the caller");
  assert!(
    report
      .outcomes
      .iter()
      .any(|o| o.step == "pact/todos.pact" && o.status == Status::Done && o.action == "install")
  );
  let (again, more) = deploy_in_process(
    &mut network,
    plan(),
    Journal {
      records: records.clone(),
    },
    &keys,
    &mut |_| {},
  );
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
  assert!(more.iter().all(|r| matches!(r, kda_pact_project::Record::Plan { .. })));

  let mut edited = files.clone();
  let module = edited.get_mut("pact/todos.pact").unwrap();
  *module = module.replace(
    "  (defun get-todos:[object{todo}]",
    "  (defun extra:integer () (undefined-thing 1))\n\n  (defun get-todos:[object{todo}]",
  );
  let project = ProjectFiles::from_memory(&edited).unwrap();
  let input = PlanInput {
    target: target.clone(),
    dependencies: Vec::new(),
  };
  let plan = Plan::build(&project, "local", &keys, PlanOptions::default(), input).unwrap();
  let (refused, _) = deploy_in_process(&mut network, plan, Journal { records }, &keys, &mut |_| {});
  assert_eq!(refused.sent(), 0, "{:#?}", refused.outcomes);
  let outcome = refused.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!(outcome.status, Status::Refused, "{outcome:#?}");
  assert!(outcome.detail.contains("undefined-thing"), "{}", outcome.detail);
}

#[test]
fn a_run_hands_each_signature_to_its_caller() {
  let files: BTreeMap<String, String> = scaffold("todos")
    .unwrap()
    .into_iter()
    .map(|f| (f.path, f.contents.replace("chains = \"petersen\"", "chains = 2")))
    .collect();
  let project = ProjectFiles::from_memory(&files).unwrap();
  let mut network = Network::new(NetworkConfig {
    version: ChainwebVersion {
      name: "development".to_owned(),
      ..ChainwebVersion::development_with(ChainGraph::parse("2").unwrap())
    },
    mining: Mining::Manual,
    ..NetworkConfig::development()
  })
  .unwrap();
  let net = &project.manifest.networks["local"];
  let mut keys = KeyRing::load("todos", net, false, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })
  .unwrap();
  for a in dev_accounts("todos", net) {
    keys.insert(a.name.clone(), a.key());
  }
  let input = PlanInput {
    target: TargetModules::development(&kda_pact_network::prelude()).unwrap(),
    dependencies: Vec::new(),
  };
  let plan = Plan::build(&project, "local", &keys, PlanOptions::default(), input).unwrap();

  let mut run = Run::new(&network, plan, Journal::default(), false);
  let mut asked = 0;
  let mut refused_once = false;
  let report = loop {
    match run.resume(&mut network, &mut |_| {}) {
      Halt::Done(report) => break report,
      Halt::Sign { items, .. } => {
        asked += 1;
        // Every chain of a step is batched into a single sign halt.
        assert_eq!(items.len(), 2, "expected both chains in one batch");
        let answers = items
          .iter()
          .enumerate()
          .map(|(i, item)| {
            if !refused_once && i == 0 {
              refused_once = true;
              Err("declined in the wallet".to_owned())
            } else {
              Ok(
                item
                  .keys
                  .iter()
                  .map(|public| UserSig::Ed25519(keys.secret(public).unwrap().sign(&item.hash)))
                  .collect(),
              )
            }
          })
          .collect();
        run.answer(answers);
      },
    }
  };
  assert_eq!(asked, 1, "a failed first step stops before asking again");
  // The declined step fails with the signer's reason; the rest are signed and land.
  let failed: Vec<_> = report.outcomes.iter().filter(|o| o.status == Status::Failed).collect();
  assert_eq!(failed.len(), 1, "{:#?}", report.outcomes);
  assert!(
    failed[0].detail.contains("declined in the wallet"),
    "{}",
    failed[0].detail
  );
  assert!(report.outcomes.iter().any(|o| o.status == Status::Done));
}
