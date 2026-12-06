//! The flows against a scripted host: what each asks for, in what order,
//! and what it does with each answer.

#[cfg(test)]
mod flows {
  use kda_chainweb_version::{ChainId, Funding, funding};
  use kda_pact_accounts::{
    AccountError, Answer, Context, ContinuationPayer, CrossChain, CrossChainState, Flow, FundSource, Need, Outcome,
    Step, Transfer, details, fund, transfer,
  };
  use kda_pact_api::{CommandResult, PactRpc, Payload, SigningKey};
  use kda_pact_crypto::{PactHash, ed25519_public_key, encode_base16};
  use kda_pact_num::Decimal;

  const NOW: u64 = 1_700_000_000_000;
  const SECRET: [u8; 32] = [3; 32];

  fn key() -> SigningKey {
    SigningKey::ed25519(SECRET)
  }

  fn result(key: &str, body: &str) -> Box<CommandResult> {
    let json = format!(
      r#"{{"gas":10,"result":{body},"reqKey":"{key}","logs":null,"metaData":null,"continuation":null,"txId":null,"events":[]}}"#
    );
    Box::new(CommandResult::from_json(json).unwrap())
  }

  fn success(key: &PactHash) -> Box<CommandResult> {
    result(&key.to_text(), r#"{"status":"success","data":"Write succeeded"}"#)
  }

  fn need(flow: &mut dyn Flow) -> Need {
    match flow.next(NOW).unwrap() {
      Step::Need(n) => n,
      Step::Done(_) => panic!("done too early"),
    }
  }

  fn code(command: &kda_pact_api::Command) -> String {
    match Payload::from_json(&command.cmd).unwrap().rpc {
      PactRpc::Exec(e) => e.code,
      PactRpc::Continuation(c) => format!("cont {} {}", c.pact_id.0, c.step),
    }
  }

  #[test]
  fn a_transfer_signs_sends_and_polls_by_the_schedule() {
    let cx = Context::new("testnet06");
    let k = key();
    let t = Transfer {
      from: "alice",
      public: &k.public_hex(),
      to: "bob",
      to_guard: None,
      amount: Decimal::read_haskell("1.5").unwrap(),
    };
    let mut flow = transfer(&cx, ChainId(1), t, Vec::new(), NOW).unwrap();
    let Need::Sign(data) = need(&mut flow) else {
      panic!("asks for a signature first")
    };
    let mut signed = data.clone();
    signed.add_sig(&k);
    flow.answer(Ok(Answer::Signed(signed)));
    let Need::Send { chain, command } = need(&mut flow) else {
      panic!("sends")
    };
    assert_eq!(chain, ChainId(1));
    assert_eq!(
      code(&command),
      r#"(coin.transfer (read-msg "from") (read-msg "to") (read-msg "amount"))"#
    );
    flow.answer(Ok(Answer::Sent(command.hash)));
    assert!(matches!(need(&mut flow), Need::Poll { .. }));
    flow.answer(Ok(Answer::Polled(None)));
    assert!(
      matches!(need(&mut flow), Need::Wait(1_000)),
      "testnet's schedule waits a second"
    );
    assert!(matches!(need(&mut flow), Need::Poll { .. }));
    flow.answer(Ok(Answer::Polled(Some(success(&command.hash)))));
    assert!(matches!(flow.next(NOW), Ok(Step::Done(Outcome::Result(_)))));
  }

  #[test]
  fn a_q_account_signs_with_its_slh_dsa_key_and_pays_for_it() {
    let cx = Context::new("development");
    for params in kda_pact_crypto::SlhDsa::ALL {
      let k = SigningKey::SlhDsa(params.keypair_from_seeds(&vec![7u8; 3 * params.n()], 2));
      let account = k.account();
      let t = Transfer {
        from: &account,
        public: &k.keyset_key(),
        to: &account,
        to_guard: None,
        amount: Decimal::read_haskell("1.0").unwrap(),
      };
      let mut flow = transfer(&cx, ChainId(0), t, vec![k.clone()], NOW).unwrap();
      let Need::Send { command, .. } = need(&mut flow) else {
        panic!("signs with the key it holds, then sends")
      };
      let payload = Payload::from_client_json(&command.cmd).unwrap();
      let signer = &payload.signers[0];
      assert_eq!(signer.scheme, Some(kda_pact_api::Scheme::SlhDsa(params)));
      assert_eq!(signer.pub_key, k.public_hex());
      let price = kda_chainweb_version::InitialGasModel::Post33.signature_cost(params.name());
      assert!(payload.meta.gas_limit > 2_500 + price, "{}", payload.meta.gas_limit);
      command.verify_with(kda_pact_api::SigSchemes::PostQuantum).unwrap();
    }
    let k = SigningKey::SlhDsa(kda_pact_crypto::SlhDsa::Sha128s.keypair_from_seeds(&[1u8; 48], 2));
    let guard = kda_pact_accounts::guard_for(&k.account(), None).unwrap();
    assert!(guard.render_show().contains(&k.keyset_key()), "{}", guard.render_show());
  }

  #[test]
  fn a_wrong_signature_is_refused() {
    let cx = Context::new("development");
    let k = key();
    let t = Transfer {
      from: "alice",
      public: &k.public_hex(),
      to: "bob",
      to_guard: None,
      amount: Decimal::read_haskell("1.0").unwrap(),
    };
    let mut flow = transfer(&cx, ChainId(0), t, Vec::new(), NOW).unwrap();
    let Need::Sign(data) = need(&mut flow) else { panic!() };
    let mut wrong = data.clone();
    let other = SigningKey::ed25519([4; 32]);
    wrong.sigs = vec![(k.public_hex(), Some(other.sign(&data.hash)))];
    flow.answer(Ok(Answer::Signed(wrong)));
    assert!(matches!(flow.next(NOW), Err(AccountError::Signature(_))));
  }

  #[test]
  fn details_tell_absent_accounts_from_failures() {
    let cx = Context::new("development");
    let mut flow = details(&cx, "bob", &[ChainId(0), ChainId(1)], NOW).unwrap();
    let Need::Local { command, .. } = need(&mut flow) else {
      panic!()
    };
    assert_eq!(code(&command), r#"(coin.details (read-msg "account"))"#);
    flow.answer(Ok(Answer::Local(result(
      &PactHash::of(b"read").to_text(),
      r#"{"status":"success","data":{"balance":1.0}}"#,
    ))));
    assert!(matches!(need(&mut flow), Need::Local { .. }));
    flow.answer(Ok(Answer::Local(result(&PactHash::of(b"read").to_text(),
      r#"{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"No value found in table coin_coin-table for key: bob","info":"<toplevel>:0"}}"#,
    ))));
    let Ok(Step::Done(Outcome::Accounts(found))) = flow.next(NOW) else {
      panic!()
    };
    assert!(found[0].details.is_some());
    assert!(found[1].details.is_none());
  }

  #[test]
  fn a_cross_chain_transfer_waits_for_its_proof_and_resumes() {
    let cx = Context::new("testnet06");
    let k = key();
    let t = Transfer {
      from: "alice",
      public: &k.public_hex(),
      to: "k:abcd",
      to_guard: None,
      amount: Decimal::read_haskell("2.0").unwrap(),
    };
    let payer = ContinuationPayer::station("testnet06").unwrap();
    let mut flow = CrossChain::start(&cx, ChainId(0), ChainId(3), t, payer.clone(), vec![k], NOW).unwrap();
    let Need::Send { command, .. } = need(&mut flow) else {
      panic!("signs itself, then sends")
    };
    assert!(code(&command).starts_with("(coin.transfer-crosschain"));
    flow.answer(Ok(Answer::Sent(command.hash)));
    assert!(matches!(need(&mut flow), Need::Poll { .. }));
    let mut started = success(&command.hash);
    started.continuation = Some(pact_exec("pact-1"));
    flow.answer(Ok(Answer::Polled(Some(started))));
    let Need::Spv { chain, target, .. } = need(&mut flow) else {
      panic!("asks for the proof")
    };
    assert_eq!((chain, target), (ChainId(0), ChainId(3)));
    flow.answer(Err("SPV target not reachable".to_owned()));
    assert!(
      matches!(need(&mut flow), Need::Wait(_)),
      "waits while the target cannot see the step"
    );
    assert!(matches!(need(&mut flow), Need::Spv { .. }));
    flow.answer(Ok(Answer::Spv("proof".to_owned())));
    let Need::Send { chain, command: finish } = need(&mut flow) else {
      panic!("continues")
    };
    assert_eq!(chain, ChainId(3));
    let payload = Payload::from_json(&finish.cmd).unwrap();
    assert_eq!(payload.meta.sender, "kadena-xchain-gas");
    assert_eq!(payload.meta.gas_limit, 850);
    assert!(payload.signers.is_empty(), "the station needs no signature");
    assert_eq!(code(&finish), "cont pact-1 1");
    flow.answer(Ok(Answer::Sent(finish.hash)));

    let state = flow.state();
    let text = state.to_json();
    assert_eq!(CrossChainState::from_json(&text).unwrap(), state);
    assert_eq!(state.finish, Some(finish.hash));

    let mut resumed = CrossChain::resume(&cx, state, payer, NOW).unwrap();
    let Need::Poll { chain, key } = need(&mut resumed) else {
      panic!("polls the first step again")
    };
    assert_eq!((chain, key), (ChainId(0), command.hash));
    let mut started = success(&command.hash);
    started.continuation = Some(pact_exec("pact-1"));
    resumed.answer(Ok(Answer::Polled(Some(started))));
    let Need::Poll { chain, key } = need(&mut resumed) else {
      panic!("then the continuation, not sent again")
    };
    assert_eq!((chain, key), (ChainId(3), finish.hash));
    resumed.answer(Ok(Answer::Polled(Some(success(&finish.hash)))));
    assert!(matches!(resumed.next(NOW), Ok(Step::Done(Outcome::CrossChain { .. }))));
  }

  /// A mainnet01 transfer from chain 0 to chain 5, its first step in
  /// block 7,000,000, resumed before its continuation was sent: the step
  /// the flow takes once the target says it runs its next block at `next`.
  fn resume_on_mainnet_with_the_target_at(next: u64) -> Result<Step, AccountError> {
    let cx = Context::new("mainnet01");
    let start = PactHash::of(b"start");
    let state = CrossChainState {
      source: ChainId(0),
      target: ChainId(5),
      start: Some(start),
      pact_id: None,
      proof: None,
      finish: None,
    };
    let payer = ContinuationPayer::station("mainnet01").unwrap();
    let mut flow = CrossChain::resume(&cx, state, payer, NOW).unwrap();
    assert!(matches!(need(&mut flow), Need::Poll { chain: ChainId(0), .. }));
    let mut started = success(&start);
    started.continuation = Some(pact_exec("pact-1"));
    started.meta_data = kda_pact_value::json::Json::parse(r#"{"blockHeight":7000000}"#);
    flow.answer(Ok(Answer::Polled(Some(started))));
    let Need::Local { chain, command } = need(&mut flow) else {
      panic!("reads the target's height before proving")
    };
    assert_eq!(chain, ChainId(5));
    assert_eq!(code(&command), "(at 'block-height (chain-data))");
    let body = format!(r#"{{"status":"success","data":{next}}}"#);
    flow.answer(Ok(Answer::Local(result(&command.hash.to_text(), &body))));
    flow.next(NOW)
  }

  #[test]
  fn a_resumed_transfer_past_the_spv_proof_window_is_refused_as_burnt() {
    // The proof roots at 7,000,001 on chain 5, one hop from chain 0; under
    // the 3.2 fork the root may be 525,600 blocks below the parent.
    let step = resume_on_mainnet_with_the_target_at(7_000_001 + 525_600 + 1);
    assert!(
      matches!(
        &step,
        Ok(Step::Need(Need::Spv {
          chain: ChainId(0),
          target: ChainId(5),
          ..
        }))
      ),
      "at the window's edge the proof still verifies: {step:?}"
    );
    match resume_on_mainnet_with_the_target_at(7_000_001 + 525_600 + 2) {
      Err(AccountError::Expired(m)) => {
        assert!(m.contains("past the SPV proof window and burnt"), "{m}");
        assert!(m.contains("height 7000000 on chain 0"), "{m}");
        assert!(m.contains("525600 blocks back"), "{m}");
      },
      other => panic!("a transfer past the window went on: {other:?}"),
    }
  }

  #[test]
  fn a_resumed_transfer_on_a_network_without_a_window_proves_at_once() {
    let cx = Context::new("testnet06");
    let start = PactHash::of(b"start");
    let state = CrossChainState {
      source: ChainId(0),
      target: ChainId(5),
      start: Some(start),
      pact_id: None,
      proof: None,
      finish: None,
    };
    let payer = ContinuationPayer::station("testnet06").unwrap();
    let mut flow = CrossChain::resume(&cx, state, payer, NOW).unwrap();
    assert!(matches!(need(&mut flow), Need::Poll { .. }));
    let mut started = success(&start);
    started.continuation = Some(pact_exec("pact-1"));
    started.meta_data = kda_pact_value::json::Json::parse(r#"{"blockHeight":1}"#);
    flow.answer(Ok(Answer::Polled(Some(started))));
    assert!(matches!(need(&mut flow), Need::Spv { .. }));
  }

  fn pact_exec(id: &str) -> kda_pact_db::DefPactExec {
    let text = format!(
      r#"{{"pactId":"{id}","step":0,"stepCount":2,"executed":null,"stepHasRollback":false,"continuation":{{"def":"coin.transfer-crosschain","args":[]}},"yield":null,"nested":{{}}}}"#
    );
    kda_pact_db::codec::defpact_exec_from_json(&kda_pact_value::json::Json::parse(&text).unwrap()).unwrap()
  }

  #[test]
  fn a_faucet_creates_new_accounts_and_tops_up_others() {
    let cx = Context::new("testnet06");
    let source = FundSource::of("testnet06").unwrap().unwrap();
    for (exists, function) in [(false, "create-and-request-coin"), (true, "request-coin")] {
      let mut flow = fund(
        &cx,
        ChainId(0),
        source.clone(),
        "k:abcd",
        None,
        Decimal::read_haskell("20.0").unwrap(),
        NOW,
      )
      .unwrap();
      assert!(
        matches!(need(&mut flow), Need::Local { .. }),
        "reads whether the account exists"
      );
      let body = if exists {
        r#"{"status":"success","data":{"balance":1.0}}"#
      } else {
        r#"{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"No value found in table coin_coin-table for key: k:abcd","info":"<toplevel>:0"}}"#
      };
      flow.answer(Ok(Answer::Local(result(&PactHash::of(b"read").to_text(), body))));
      let Need::Send { command, .. } = need(&mut flow) else {
        panic!("signs with its own key and sends")
      };
      let payload = Payload::from_json(&command.cmd).unwrap();
      assert!(code(&command).starts_with(&format!("(faucet.coin-faucet-v1.{function} ")));
      assert_eq!(payload.meta.sender, "c:qMjAt3qVzls1RV3Ecbfs_H41UsOo-6Lj1jUjyuadxSo");
      assert_eq!(payload.signers[0].clist.len(), 2);
    }
    assert!(
      fund(
        &cx,
        ChainId(0),
        source,
        "k:abcd",
        None,
        Decimal::read_haskell("101.0").unwrap(),
        NOW
      )
      .is_err()
    );
  }

  #[test]
  fn the_operator_is_the_development_genesis_account() {
    let Some(Funding::Operator { account, public }) = funding("development") else {
      panic!("development funds from its operator");
    };
    let genesis = kda_pact_network::genesis::ACCOUNTS[0];
    assert_eq!((account, public), (genesis.name, genesis.public_key));
    assert_eq!(
      encode_base16(&ed25519_public_key(&genesis.secret_bytes())),
      public,
      "the genesis holds the operator's secret"
    );
  }

  #[test]
  fn the_operator_signs_with_the_key_its_caller_gives() {
    let cx = Context::new("development");
    let Some(FundSource::Account { account, public, keys }) = FundSource::of("development").unwrap() else {
      panic!("development funds from its operator's account");
    };
    assert!(keys.is_empty(), "the network's definition carries no secret");
    let source = |keys: Vec<SigningKey>| FundSource::Account {
      account: account.clone(),
      public: public.clone(),
      keys,
    };
    let amount = Decimal::read_haskell("5.0").unwrap();
    let mut unsigned = fund(&cx, ChainId(0), source(Vec::new()), "k:abcd", None, amount.clone(), NOW).unwrap();
    assert!(matches!(need(&mut unsigned), Need::Sign(_)), "asks its host to sign");
    let secret = kda_pact_network::genesis::ACCOUNTS[0].secret_bytes();
    let held = SigningKey::ed25519(secret);
    let mut signed = fund(&cx, ChainId(0), source(vec![held]), "k:abcd", None, amount, NOW).unwrap();
    assert!(
      matches!(need(&mut signed), Need::Send { .. }),
      "signs with the key it was given"
    );
  }
}
