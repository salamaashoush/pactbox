//! A signer's capabilities as the reference holds them: a set ordered by
//! value, which it searches from its least element when a signature
//! installs a user-managed capability. The write logs were recorded from
//! `pact -s` 5.4.1 running the same code with the same capability lists;
//! the manager writes the installed amount, so the log names the amount
//! that was installed. (The deployment's own log is not compared: the
//! stored module records the hash of the command that deployed it.)

#[cfg(test)]
mod tests {
  use kda_pact_api::{Command, ExecMsg, PactResult, PactRpc, Payload, PublicMeta, SigCapability, Signer, UserSig};
  use kda_pact_crypto::{PactHash, ed25519_sign, encode_base16, generate_ed25519_keypair};
  use kda_pact_db::ExecutionMode;
  use kda_pact_db_sqlite::SqliteDb;
  use kda_pact_ir::Locations;
  use kda_pact_num::Decimal;
  use kda_pact_value::names::QualifiedName;
  use kda_pact_value::{Hash, ModuleName, PactValue};
  use kda_pact_vm::{Machine, TxEnv};

  const MODULE: &str = r#"(module sigset g (defcap g () true)
    (defschema s v:decimal)
    (deftable t:{s})
    (defcap PAY (a:string amt:decimal) @managed amt mgr true)
    (defun mgr (m:decimal r:decimal)
      (write t "m" {"v": m})
      (- m r))
    (defun pay (amt) (with-capability (PAY "a" amt) true)))
  (create-table t)"#;

  fn pay(amount: &str) -> SigCapability {
    SigCapability {
      name: QualifiedName {
        name: "PAY".into(),
        module: ModuleName::new("sigset", None),
      },
      args: vec![
        PactValue::String("a".into()),
        PactValue::Decimal(Decimal::parse(amount).unwrap()),
      ],
    }
  }

  /// A command signed by one fresh key per entry of `signers`, each scoped to
  /// its capabilities in the order given.
  fn command(code: &str, nonce: &str, signers: Vec<Vec<SigCapability>>) -> Command {
    let keys: Vec<_> = signers.iter().map(|_| generate_ed25519_keypair().unwrap()).collect();
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: code.to_owned(),
        data: PactValue::Unit,
      }),
      nonce: nonce.to_owned(),
      meta: PublicMeta::default(),
      signers: keys
        .iter()
        .zip(signers)
        .map(|(k, clist)| Signer {
          scheme: None,
          pub_key: encode_base16(&k.public),
          address: None,
          clist,
        })
        .collect(),
      verifiers: None,
      network_id: None,
    };
    let cmd = payload.to_json();
    let hash = PactHash::of(cmd.as_bytes());
    let sigs = keys
      .iter()
      .map(|k| UserSig::Ed25519(encode_base16(&ed25519_sign(&k.secret, hash.as_bytes()))))
      .collect();
    Command { cmd, hash, sigs }
  }

  fn logs(machine: &mut Machine, cmd: &Command) -> String {
    let r = kda_pact_server::execute(machine, cmd, ExecutionMode::Transactional);
    assert!(matches!(r.result, PactResult::Success(_)), "{}", r.to_json());
    r.logs.expect("a write log").to_text()
  }

  #[test]
  fn the_least_signed_capability_installs() {
    let db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let mut machine = Machine::new(Box::new(db), TxEnv::new(Hash(Vec::new().into())));
    let deploy = command(MODULE, "deploy", Vec::new());
    logs(&mut machine, &deploy);
    let one = "4FDd03zfDwfGufV3fUz0keH_9A37ULXNjZlFP3HlJ-Q";
    let cases = [
      (vec![vec![pay("1.0"), pay("1.00")]], one),
      (vec![vec![pay("1.00"), pay("1.0")]], one),
      (vec![vec![pay("1.00")], vec![pay("1.0")]], one),
      (
        vec![vec![pay("3.0"), pay("2.0")]],
        "pkQAIDo_nZbrSYqvLXsbJbIvDPK_n6CNsCSc-6u-_c8",
      ),
    ];
    for (i, (signers, expected)) in cases.into_iter().enumerate() {
      let cmd = command("(sigset.pay 0.25)", &format!("pay-{i}"), signers);
      assert_eq!(logs(&mut machine, &cmd), expected, "case {i}");
    }
  }

  /// The payload's capability order reaches its hash, which is over the
  /// payload's text, and nothing else.
  #[test]
  fn capability_order_changes_only_the_hash() {
    let db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let mut machine = Machine::new(Box::new(db), TxEnv::new(Hash(Vec::new().into())));
    logs(&mut machine, &command(MODULE, "deploy", Vec::new()));
    let a = command("(sigset.pay 0.25)", "same", vec![vec![pay("3.0"), pay("2.0")]]);
    let b = command("(sigset.pay 0.25)", "same", vec![vec![pay("2.0"), pay("3.0")]]);
    assert_ne!(a.hash, b.hash);
    assert_eq!(logs(&mut machine, &a), logs(&mut machine, &b));
  }
}
