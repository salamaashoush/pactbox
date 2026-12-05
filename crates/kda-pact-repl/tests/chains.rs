//! Multi-chain sessions against the scripts under `tests/chains`, each run
//! on the network its test names.

#[cfg(test)]
mod tests {
  use std::path::{Path, PathBuf};

  use kda_pact_network::ChainGraph;
  use kda_pact_repl::{Capture, ChainsConfig, Channel, Repl, ReplConfig, ReplError};

  fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("tests")
      .join("chains")
      .join(name)
  }

  fn chains(graph: &str, genesis: bool) -> ReplConfig {
    let mut config = ChainsConfig::new(ChainGraph::parse(graph).unwrap());
    config.genesis = genesis;
    ReplConfig {
      chains: Some(config),
      ..ReplConfig::default()
    }
  }

  fn run(name: &str, config: ReplConfig) -> (Repl, Capture, Result<(), ReplError>) {
    let capture = Capture::default();
    let mut repl = Repl::new(config, capture.clone());
    let result = repl.run_file(&script(name).to_string_lossy());
    (repl, capture, result)
  }

  fn passes(name: &str, config: ReplConfig) -> Repl {
    let (repl, capture, result) = run(name, config);
    if let Err(e) = result {
      panic!("{name}: {e}\n{:?}", capture.texts(Channel::Trace));
    }
    let failures = repl.failures();
    assert!(failures.is_empty(), "{name}: {failures:?}");
    repl
  }

  /// pact#1179: a module deployed before any chain is selected is on every
  /// chain, and each chain keeps its own rows.
  #[test]
  fn tables_are_per_chain() {
    let repl = passes("tables-per-chain.repl", chains("triangle", false));
    let names: Vec<_> = repl.results().iter().map(|r| r.name.to_string()).collect();
    assert_eq!(names, ["Expect a to be found", "Expect a to not exist"]);
  }

  fn post_quantum(graph: &str) -> ReplConfig {
    let mut config = chains(graph, true);
    if let Some(c) = config.chains.as_mut() {
      c.post_quantum = true;
    }
    config
  }

  /// With `Chainweb33` a `q:` account is created and spent with its
  /// SLH-DSA key; without it `q:` is no principal.
  #[test]
  fn a_q_account_spends_with_its_slh_dsa_key_from_chainweb33() {
    passes("post-quantum-account.repl", post_quantum("pair"));
    passes("no-post-quantum.repl", chains("pair", true));
    let (_, _, result) = run("post-quantum-account.repl", chains("pair", true));
    let failed = result.expect_err("no q: accounts without Chainweb33").to_string();
    // coin v6 reserves every `x:` name that is not a principal.
    assert!(failed.contains("Reserved protocol guard violation: q"), "{failed}");
  }

  #[test]
  fn a_cross_chain_transfer_redeems_once_on_its_target_chain() {
    passes("crosschain-transfer.repl", chains("petersen", true));
  }

  #[test]
  fn twenty_chain_chainweb_mode_cross_chain_and_spv() {
    passes("twenty-chains-crosschain.repl", ReplConfig::default());
  }

  #[test]
  fn verify_spv_redeems_a_network_proof() {
    passes("spv.repl", chains("petersen", false));
  }

  #[test]
  fn chains_keep_their_own_blocks() {
    passes("blocks.repl", chains("pair", false));
  }

  #[test]
  fn a_form_runs_on_every_chain_until_one_is_selected() {
    let capture = Capture::default();
    let mut repl = Repl::new(chains("triangle", false), capture.clone());
    repl.eval("(at 'chain-id (chain-data))").unwrap();
    repl.eval("(+ 1 2)").unwrap();
    repl.eval("(env-chain-data { \"chain-id\": \"2\" })").unwrap();
    repl.eval("(at 'chain-id (chain-data))").unwrap();
    assert_eq!(
      capture.texts(Channel::Trace),
      [
        "chain 0: \"0\"",
        "chain 1: \"1\"",
        "chain 2: \"2\"",
        "3",
        "\"Updated public metadata\"",
        "\"2\""
      ]
    );
  }

  #[test]
  fn a_file_loaded_on_every_chain_cannot_select_one() {
    let (_, _, result) = run("select-in-load.repl", chains("pair", false));
    let e = result.unwrap_err().to_string();
    assert!(e.contains("cannot select one"), "{e}");
  }

  #[test]
  fn env_chains_starts_a_network_from_a_single_chain_session() {
    let capture = Capture::default();
    let mut repl = Repl::new(ReplConfig::default(), capture.clone());
    repl.eval("(env-chains \"pair\")").unwrap();
    repl.eval("(env-chain-data { \"chain-id\": \"1\" })").unwrap();
    repl.eval("(at 'block-height (chain-data))").unwrap();
    repl.eval("(env-chains 1 true)").unwrap();
    repl.eval("(coin.get-balance \"sender00\")").unwrap();
    assert_eq!(
      capture.texts(Channel::Trace),
      [
        "\"Running 2 chains (pair)\"",
        "\"Updated public metadata\"",
        "1",
        "\"Running 1 chain (singleton)\"",
        "100000000.0"
      ]
    );
  }

  #[test]
  fn single_chain_sessions_do_not_see_multi_chain_natives() {
    let capture = Capture::default();
    let mut repl = Repl::new(ReplConfig::default(), capture);
    let e = repl.eval("(env-mine)").unwrap_err().to_string();
    assert!(e.contains("env-mine"), "{e}");
  }

  #[test]
  fn a_transaction_before_any_selection_is_one_on_every_chain() {
    let capture = Capture::default();
    let mut repl = Repl::new(chains("triangle", false), capture.clone());
    for form in [
      "(begin-tx)",
      "(module m G (defcap G () true) (defun f () 1))",
      "(commit-tx)",
      "(env-chain-data { \"chain-id\": \"2\" })",
      "(at 'block-height (chain-data))",
      "(m.f)",
    ] {
      repl.eval(form).unwrap();
    }
    let traces = capture.texts(Channel::Trace);
    assert_eq!(traces[0], "\"Begin Tx 0\"");
    assert_eq!(traces[2], "\"Commit Tx 0\"");
    assert_eq!(
      traces[4..],
      ["2", "1"],
      "one block sealed after the last chain committed"
    );
  }
}
