//! Expected outputs recorded from the pact 5.4.1 binary: `pact -a` and
//! `pact -u` on the request files in `fixtures/` (the `.json` and `.yaml`
//! outputs beside them, recorded by `kda-pact-conformance`'s
//! `oracle/request_rec.py`), and `pact -s` responses to the commands below.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::path::{Path, PathBuf};
  use std::sync::Arc;

  use kda_pact_api::{
    ApiRequest, Command, CommandError, CommandResult, ErrorInfo, ListenRequest, OnChainError, PactEvent, PactResult,
    Payload, PollRequest, PollResponse, RequestError, RequestKeys, Scheme, SigSchemes, Signer, SubmitBatch, UserSig,
    WebAuthnSig, verify_user_sig,
  };
  use kda_pact_crypto::PactHash;
  use kda_pact_db::{DefPactContinuation, DefPactExec, Provenance, Yield};
  use kda_pact_num::Integer;
  use kda_pact_value::{
    DefPactId, Field, FullyQualifiedName, Hash, ModuleHash, ModuleName, Object, PactValue, QualifiedName, Time,
  };

  fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
  }

  fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixtures().join(name)).unwrap()
  }

  /// A moment the recorded requests do not depend on: each sets its nonce
  /// and creation time.
  fn now() -> Time {
    Time::from_posix_micros(1_700_000_000_000_000)
  }

  fn request(name: &str) -> ApiRequest {
    ApiRequest::from_yaml(&fixture(name)).unwrap()
  }

  #[test]
  fn signed_requests_match_pact_a() {
    for name in ["a1", "a2", "a3", "a4", "a5", "y1", "w1"] {
      let cmd = request(&format!("{name}.yaml"))
        .signed_command(&fixtures(), now())
        .unwrap();
      let batch = SubmitBatch {
        cmds: vec![cmd.clone()],
      };
      assert_eq!(
        batch.to_json() + "\n",
        fixture(&format!("{name}.send.json")),
        "{name} -a"
      );
      assert_eq!(
        cmd.to_json() + "\n",
        fixture(&format!("{name}.local.json")),
        "{name} -a -l"
      );
      assert_eq!(cmd.verify().map(|_| ()), Ok(()), "{name}");
    }
  }

  #[test]
  fn unsigned_requests_match_pact_u() {
    for name in ["u1", "u4", "u5", "u6", "u7"] {
      let yaml = request(&format!("{name}.yaml"))
        .unsigned_sig_data(&fixtures(), now())
        .unwrap();
      assert_eq!(yaml + "\n", fixture(&format!("{name}.out.yaml")), "{name} -u");
    }
  }

  fn request_error(yaml: &str, unsigned: bool) -> String {
    let built = ApiRequest::from_yaml(yaml).and_then(|r| {
      if unsigned {
        r.unsigned_sig_data(&fixtures(), now()).map(|_| ())
      } else {
        r.signed_command(&fixtures(), now()).map(|_| ())
      }
    });
    match built {
      Err(RequestError::Request(m)) => m,
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn request_failures_match_the_reference() {
    let cases: [(&str, bool, &str); 15] = [
      (
        "data:\n  b:\n    - ? [x]\n      : 1\n",
        false,
        r#"NonStringKey [Index 0,Key "b",Key "data"]"#,
      ),
      ("? [a]\n: 1\n", false, "NonStringKey []"),
      ("a: *x\n", false, r#"UnknownAlias {_anchorName = "x"}"#),
      (
        "code: 1\n",
        false,
        r#"AesonException "Error in $.code: parsing Text failed, expected String, but encountered Number""#,
      ),
      (
        "code: \"1\"\nkeyPairs:\n  - secret: zz\n",
        false,
        r#"AesonException "Error in $.keyPairs[0].secret: Base16 decode failed: \"zz\"""#,
      ),
      (
        "code: \"1\"\nkeyPairs:\n  - secret: abcd\n",
        false,
        r#"Invalid ED25519 Private Key: "abcd""#,
      ),
      ("code: \"1\"\n---\ncode: \"2\"\n", false, "MultipleDocuments"),
      (
        "code: \"1\"\ntype: foo\n",
        false,
        "Expected a valid message type: either 'exec' or 'cont'",
      ),
      (
        "code: \"1\"\ncodeFile: x.pact\n",
        false,
        "Expected either a 'code' or 'codeFile' entry",
      ),
      ("type: cont\n", false, "Expected a 'pactTxHash' entry"),
      (
        "code: \"1\"\nsigners: []\n",
        false,
        "'signers' invalid in command request",
      ),
      ("code: \"1\"\n", true, "'signers' required for unsigned request"),
      (
        "code: \"1\"\nsigners: []\nkeyPairs: []\n",
        true,
        "'keyPairs' invalid in unsigned request",
      ),
      (
        "code: \"(+ 1\"\nsigners: []\nnonce: x\n",
        true,
        "Error decoding command: Error decoding payload: Expected: [')']",
      ),
      (
        "code: \"\\\"abc\"\nsigners: []\nnonce: x\n",
        true,
        "Error decoding command: Error decoding payload: Lexical Error: String literal parsing error:  did not close string literal",
      ),
    ];
    for (yaml, unsigned, expected) in cases {
      assert_eq!(request_error(yaml, unsigned), expected, "{yaml}");
    }
  }

  #[test]
  fn request_errors_render_the_reference_help() {
    let err = ApiRequest::from_yaml("type: cont\n")
      .unwrap()
      .signed_command(&fixtures(), now())
      .unwrap_err()
      .to_string();
    assert_eq!(err, fixture("cont-without-hash.err"));
  }

  const META: &str = r#""meta":{"chainId":"","sender":"","gasLimit":0,"gasPrice":0,"ttl":0,"creationTime":0}"#;

  /// A command for a payload text, with the given signatures.
  fn command(payload: &str, sigs: Vec<UserSig>) -> Command {
    Command::new(payload.to_owned(), sigs)
  }

  fn exec_payload(rest: &str) -> String {
    format!(r#"{{"payload":{{"exec":{{"code":"1"}}}},"nonce":"n",{META},{rest}}}"#)
  }

  fn verify_error(cmd: &Command) -> String {
    cmd.verify().map(|_| ()).unwrap_err().to_string()
  }

  #[test]
  fn payload_decode_failures_match_the_reference() {
    let cases = [
      (
        format!(r#"{{"payload":{{"exec":{{"code":"1"}}}},{META},"signers":[]}}"#),
        r#"Error in $: key "nonce" not found"#,
      ),
      (
        format!(r#"{{"payload":{{"exec":{{"code":1}}}},"nonce":"n",{META},"signers":[]}}"#),
        r#"Error in $.payload: key "cont" not found"#,
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":0,"gasPrice":0,"ttl":0},"signers":[]}"#.to_owned(),
        r#"Error in $.meta: key "creationTime" not found"#,
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":"1.5","gasPrice":0,"ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        r#"Error in $.meta.gasLimit: Failure parsing integer string: "1.5""#,
      ),
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":"x","step":1,"rollback":false}}}},"nonce":"n",{META},"signers":[]}}"#),
        r#"Error in $.payload.cont: key "data" not found"#,
      ),
      (
        exec_payload(r#""signers":[{"pubKey":"ab","clist":[{"name":"coin","args":[]}]}]"#),
        "Error in $.signers[0].clist[0].name: could not parse qualified name",
      ),
      (
        format!(r#"{{"payload":{{"exec":{{"code":"1"}}}},"nonce":1,{META},"signers":[]}}"#),
        "Error in $.nonce: parsing Text failed, expected String, but encountered Number",
      ),
      (
        exec_payload(r#""signers":{}"#),
        "Error in $.signers: parsing [] failed, expected Array, but encountered Object",
      ),
      (
        exec_payload(r#""signers":[1]"#),
        "Error in $.signers[0]: parsing Signer failed, expected Object, but encountered Number",
      ),
      (
        exec_payload(r#""signers":[{"pubKey":"a","scheme":"X"}]"#),
        "Error in $.signers[0].scheme: Invalid PPKScheme",
      ),
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":"x","step":1.5,"rollback":false,"data":null}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Error in $.payload.cont.step: parsing Int failed, value is either floating or will cause over or underflow 1.5",
      ),
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":"x","step":"1","rollback":false,"data":null}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Error in $.payload.cont.step: parsing Int failed, expected Number, but encountered String",
      ),
    ];
    for (payload, expected) in cases {
      assert_eq!(
        verify_error(&command(&payload, Vec::new())),
        format!("Invalid command: {expected}"),
        "{payload}"
      );
    }
  }

  #[test]
  fn more_payload_decode_failures_match_the_reference() {
    let cases = [
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":"x","step":1e2,"rollback":0,"data":null}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Error in $.payload.cont.rollback: expected Bool, but encountered Number",
      ),
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":1,"step":1,"rollback":true,"data":null}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Error in $.payload.cont.pactId: parsing DefPactId failed, expected String, but encountered Number",
      ),
      (
        format!(r#"{{"payload":{{"cont":{{"pactId":"x","step":1,"rollback":true,"data":null,"proof":1}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Error in $.payload.cont.proof: parsing ByteString failed, expected String, but encountered Number",
      ),
      (
        exec_payload(r#""signers":[],"verifiers":[{"name":"v","proof":1}]"#),
        r#"Error in $.verifiers[0]: key "clist" not found"#,
      ),
      (
        exec_payload(r#""signers":[],"networkId":1"#),
        "Error in $.networkId: parsing Text failed, expected String, but encountered Number",
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":true,"gasPrice":0,"ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        "Error in $.meta.gasLimit: Failure parsing integer: Bool True",
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":{"int":"1.5"},"gasPrice":0,"ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PObject (fromList [(Field {_field = "int"},PLiteral (LString "1.5"))])"#,
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":{"decimal":"1.5"},"gasPrice":0,"ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        "Error in $.meta.gasLimit: Failure parsing integer PactValue object: PLiteral (LDecimal 1.5)",
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":0,"gasPrice":"x","ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        r#"Error in $.meta.gasPrice: Failure parsing decimal string: "x""#,
      ),
      (
        r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":0,"gasPrice":true,"ttl":0,"creationTime":0},"signers":[]}"#.to_owned(),
        "Error in $.meta.gasPrice: Failure parsing decimal: Bool True",
      ),
      (
        "[]".to_owned(),
        "Error in $: parsing Payload failed, expected Object, but encountered Array",
      ),
      (
        exec_payload(r#""signers":[{"pubKey":"ab"}]"#),
        "Number of sig(s) does not match number of signer(s)",
      ),
      (
        format!(r#"{{"payload":{{"exec":{{"code":"(+ 1"}}}},"nonce":"n",{META},"signers":[]}}"#),
        "Expected: [')']",
      ),
    ];
    for (payload, expected) in cases {
      assert_eq!(
        verify_error(&command(&payload, Vec::new())),
        format!("Invalid command: {expected}"),
        "{payload}"
      );
    }
  }

  #[test]
  fn lenient_payload_fields_decode() {
    let payload = r#"{"payload":{"exec":{"code":"1"}},"nonce":"n","meta":{"chainId":"","sender":"","gasLimit":-1,"gasPrice":"1.5","ttl":2.5,"creationTime":"-3"},"signers":[],"extra":true}"#;
    let p = Payload::from_json(payload).unwrap();
    assert_eq!(p.meta.gas_limit, 0);
    assert_eq!(p.meta.ttl, Integer::from(2));
    assert_eq!(p.meta.creation_time, Integer::from(-3));
    assert!(p.verifiers.is_none());
    let null_options = exec_payload(r#""signers":[{"pubKey":"a","scheme":null,"clist":null}]"#);
    let p = Payload::from_json(&null_options).unwrap();
    assert!(p.signers[0].scheme.is_none() && p.signers[0].clist.is_empty());
  }

  #[test]
  fn signature_failures_match_the_reference() {
    let webauthn = r#"[{"sig":"{\"clientDataJSON\":\"\",\"authenticatorData\":\"\",\"signature\":\"\"}"}]"#;
    let cases: [(&str, &str, &str); 9] = [
      (
        r#"[{"pubKey":"ab"}]"#,
        r#"[{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"ab\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: Invalid ED25519 Public Key: \\\"ab\\\"\"}""#,
      ),
      (
        r#"[{"pubKey":"zz"}]"#,
        r#"[{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"zz\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: invalid character at offset: 0\"}""#,
      ),
      (
        r#"[{"pubKey":"abc"}]"#,
        r#"[{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"abc\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: invalid bytestring size\"}""#,
      ),
      (
        r#"[{"pubKey":"a","addr":"b"}]"#,
        r#"[{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"a\\\", _siAddress = Just \\\"b\\\", _siCapList = []}\":\"address does not match pubkey\"}""#,
      ),
      (
        r#"[{"pubKey":"a","scheme":"WebAuthn"}]"#,
        r#"[{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Just WebAuthn, _siPubKey = \\\"a\\\", _siAddress = Nothing, _siCapList = []}\":\"scheme of Just WebAuthn does not match signature type ED25519\"}""#,
      ),
      (
        r#"[{"pubKey":"a"}]"#,
        webauthn,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"a\\\", _siAddress = Nothing, _siCapList = []}\":\"scheme of Nothing does not match signature type WebAuthn\"}""#,
      ),
      (
        "[{\"pubKey\":\"\u{e9}\\n\",\"scheme\":\"ED25519\"}]",
        r#"[{"sig":"x"}]"#,
        r#""{\"Signer {_siScheme = Just ED25519, _siPubKey = \\\"\\\\233\\\\n\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: invalid bytestring size\"}""#,
      ),
      (
        r#"[{"pubKey":"WEBAUTHN-zz","scheme":"WebAuthn"}]"#,
        webauthn,
        r#""{\"Signer {_siScheme = Just WebAuthn, _siPubKey = \\\"WEBAUTHN-zz\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse webauthn pubkey: invalid character at offset: 0\"}""#,
      ),
      (
        r#"[{"pubKey":"a"},{"pubKey":"b"}]"#,
        r#"[{"sig":"00"},{"sig":"00"}]"#,
        r#""{\"Signer {_siScheme = Nothing, _siPubKey = \\\"a\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: invalid bytestring size\",\"Signer {_siScheme = Nothing, _siPubKey = \\\"b\\\", _siAddress = Nothing, _siCapList = []}\":\"failed to parse ed25519 pubkey: invalid bytestring size\"}""#,
      ),
    ];
    for (signers, sigs, expected) in cases {
      let payload = exec_payload(&format!(r#""signers":{signers}"#));
      let text = format!(
        r#"{{"hash":"{}","sigs":{sigs},"cmd":{}}}"#,
        PactHash::of(payload.as_bytes()),
        PactValue::String(payload.as_str().into()).to_stable_json()
      );
      let cmd = Command::from_json(&text).unwrap();
      assert_eq!(
        verify_error(&cmd),
        format!("Invalid command: Invalid sig(s) found: {expected}"),
        "{signers}"
      );
    }
  }

  const SHOW_CASES: [(&str, &str, &str); 16] = [
    (
      "gasLimit",
      r#"{"keys":["k","a"],"pred":"keys-any"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GKeyset (KeySet {_ksKeys = fromList [PublicKeyText {_pubKey = "a"},PublicKeyText {_pubKey = "k"}], _ksPredFun = KeysAny}))"#,
    ),
    (
      "gasLimit",
      r#"{"keys":["k"],"pred":"m.f"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GKeyset (KeySet {_ksKeys = fromList [PublicKeyText {_pubKey = "k"}], _ksPredFun = CustomPredicate (TQN (QualifiedName {_qnN"#,
    ),
    (
      "gasLimit",
      r#"{"keys":["k"],"pred":"f"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GKeyset (KeySet {_ksKeys = fromList [PublicKeyText {_pubKey = "k"}], _ksPredFun = CustomPredicate (TBN "f")}))"#,
    ),
    (
      "gasLimit",
      r#"{"keysetref":{"ns":"n","ksn":"k"}}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GKeySetRef (KeySetName {_keysetName = "k", _keysetNs = Just "n"}))"#,
    ),
    (
      "gasLimit",
      r#"{"keysetref":"k"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GKeySetRef (KeySetName {_keysetName = "k", _keysetNs = Nothing}))"#,
    ),
    (
      "gasLimit",
      r#"{"time":"2020-01-01T00:00:00Z"}"#,
      "Error in $.meta.gasLimit: Failure parsing integer PactValue object: PTime 2020-01-01 00:00:00 UTC",
    ),
    (
      "gasLimit",
      r#"{"timep":"2020-01-01T00:00:00.123Z"}"#,
      "Error in $.meta.gasLimit: Failure parsing integer PactValue object: PTime 2020-01-01 00:00:00.123 UTC",
    ),
    (
      "gasLimit",
      "{\"x\":[{\"int\":-2},-2.5,\"\u{e9}\\u0001\\n\",null,1e-9,123456789.5]}",
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PObject (fromList [(Field {_field = "x"},PList [PLiteral (LInteger (-2)),PLiteral (LDecimal -2.5),PLiteral (LString "\233\SOH\n"),P"#,
    ),
    (
      "gasLimit",
      r#"{"fun":"m.g","args":[1]}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GUserGuard (UserGuard {_ugFunction = QualifiedName {_qnName = "g", _qnModName = ModuleName {_mnName = "m", _mnNamespace = N"#,
    ),
    (
      "gasLimit",
      r#"{"cgName":"n.m.C","cgArgs":[],"cgPactId":"p"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GCapabilityGuard (CapabilityGuard {_cgName = QualifiedName {_qnName = "C", _qnModName = ModuleName {_mnName = "m", _mnNames"#,
    ),
    (
      "gasLimit",
      r#"{"moduleName":{"namespace":null,"name":"m"},"name":"g"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GModuleGuard (ModuleGuard {_mgModule = ModuleName {_mnName = "m", _mnNamespace = Nothing}, _mgName = "g"}))"#,
    ),
    (
      "gasLimit",
      r#"{"pactId":"p","name":"n"}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PGuard (GDefPactGuard (DefPactGuard {_dpgDefPactId = "p", _dpgName = "n"}))"#,
    ),
    (
      "gasLimit",
      r#"{"refSpec":[{"namespace":null,"name":"i"}],"refName":{"namespace":"n","name":"m"}}"#,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PModRef (ModRef {_mrModule = ModuleName {_mnName = "m", _mnNamespace = Just "n"}, _mrImplemented = fromList [ModuleName {_mnName = "#,
    ),
    (
      "gasLimit",
      r##"{"#ctName":"m.C.{KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU}","#ctArgs":[1]}"##,
      r#"Error in $.meta.gasLimit: Failure parsing integer PactValue object: PCapToken (CapToken {_ctName = FullyQualifiedName {_fqModule = ModuleName {_mnName = "m", _mnNamespace = Nothing}, _fqName = "C", _"#,
    ),
    (
      "gasPrice",
      r#"[1, -1.5, "a", null, {"b": false}]"#,
      r#"Error in $.meta.gasPrice: Failure parsing decimal: Array [Number 1.0,Number (-1.5),String "a",Null,Object (fromList [("b",Bool False)])]"#,
    ),
    (
      "gasLimit",
      r#"{"decimal":"-1.50"}"#,
      "Error in $.meta.gasLimit: Failure parsing integer PactValue object: PLiteral (LDecimal -1.50)",
    ),
  ];

  /// The server bounds each message to 256 characters, which cuts most of
  /// these short; each is checked as far as it was observable.
  #[test]
  fn values_show_as_the_reference_shows_them() {
    const BOUND: usize = 256 - "Program encountered an unhandled error: ".len();
    for (field, value, observed) in SHOW_CASES {
      let mut meta = BTreeMap::from([
        ("chainId", r#""""#),
        ("sender", r#""""#),
        ("gasLimit", "0"),
        ("gasPrice", "0"),
        ("ttl", "0"),
        ("creationTime", "0"),
      ]);
      meta.insert(field, value);
      let meta: Vec<String> = meta.iter().map(|(k, v)| format!(r#""{k}":{v}"#)).collect();
      let payload = format!(
        r#"{{"payload":{{"exec":{{"code":"1"}}}},"nonce":"n","meta":{{{}}},"signers":[]}}"#,
        meta.join(",")
      );
      let full = verify_error(&command(&payload, Vec::new()));
      let full = full.strip_prefix("Invalid command: ").unwrap();
      if observed.chars().count() + "Invalid command: ".len() < BOUND {
        assert_eq!(full, observed);
      } else {
        assert!(full.starts_with(observed), "{full}");
      }
    }
  }

  #[test]
  fn hash_mismatch_matches_the_reference() {
    let payload = exec_payload(r#""signers":[]"#);
    let other = PactHash::of(b"other");
    let cmd = Command {
      cmd: payload.clone(),
      hash: other,
      sigs: Vec::new(),
    };
    assert_eq!(
      verify_error(&cmd),
      format!(
        "Invalid command: Hash Mismatch, received {other} but our hashing resulted in {}",
        PactHash::of(payload.as_bytes())
      )
    );
    assert!(matches!(cmd.verify(), Err(CommandError::HashMismatch { .. })));
  }

  #[test]
  fn command_hash_must_be_canonical() {
    let local = fixture("a1.local.json");
    let tampered = local.replace(
      "hHTBrGycqwDpMRpmJiPicK_cgzoDi26BBz0xwduF0Ek",
      "hHTBrGycqwDpMRpmJiPicK_cgzoDi26BBz0xwduF0Ea",
    );
    assert_eq!(
      Command::from_json(&tampered).unwrap_err().to_string(),
      "Error in $.hash: non-canonical encoding detected at offset: 42"
    );
  }

  fn hash(text: &str) -> ModuleHash {
    ModuleHash(Hash(PactHash::parse(text).unwrap().as_bytes().to_vec().into()))
  }

  fn key(text: &str) -> PactHash {
    PactHash::parse(text).unwrap()
  }

  fn int(i: i64) -> PactValue {
    PactValue::Integer(Integer::from(i))
  }

  fn success(req_key: &str, data: PactValue, logs: &str, tx_id: Option<u64>) -> CommandResult {
    CommandResult {
      req_key: key(req_key).into(),
      tx_id,
      result: PactResult::Success(data),
      gas: 0,
      logs: Some(key(logs)),
      continuation: None,
      meta_data: None,
      events: Vec::new(),
    }
  }

  const EMPTY_LOGS: &str = "DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g";

  #[test]
  fn results_encode_as_the_reference_does() {
    let r = success("hHTBrGycqwDpMRpmJiPicK_cgzoDi26BBz0xwduF0Ek", int(3), EMPTY_LOGS, None);
    assert_eq!(
      r.to_json(),
      r#"{"gas":0,"result":{"status":"success","data":{"int":3}},"reqKey":"hHTBrGycqwDpMRpmJiPicK_cgzoDi26BBz0xwduF0Ek","logs":"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g","metaData":null,"continuation":null,"txId":null}"#
    );

    let m = ModuleName::new("m58d5a6", None);
    let mh = hash("9hITcrqriSJdsizIxTd_lWPVcIuvRjYjcAjrfW6Q0Ng");
    let mut r = success(
      "soh3gqJoaz9e0DIqNaPbF0Mo3Cf0QGFJghJNb2vfyEg",
      PactValue::Bool(true),
      EMPTY_LOGS,
      Some(1),
    );
    r.events.push(PactEvent {
      name: "E".to_owned(),
      params: vec![int(1)],
      module: m.clone(),
      module_hash: mh.clone(),
    });
    assert_eq!(
      r.to_json(),
      r#"{"gas":0,"result":{"status":"success","data":true},"reqKey":"soh3gqJoaz9e0DIqNaPbF0Mo3Cf0QGFJghJNb2vfyEg","logs":"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g","events":[{"params":[{"int":1}],"name":"E","module":{"namespace":null,"name":"m58d5a6"},"moduleHash":"9hITcrqriSJdsizIxTd_lWPVcIuvRjYjcAjrfW6Q0Ng"}],"metaData":null,"continuation":null,"txId":1}"#
    );

    let yielded = Arc::new(Object::from_fields([
      (Field("a".into()), int(5)),
      (Field("zz".into()), int(2)),
    ]));
    let pact_id = DefPactId("iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o".into());
    let continuation = DefPactContinuation {
      name: QualifiedName {
        name: "p".into(),
        module: m,
      },
      args: vec![int(5)],
    };
    let mut r = success(
      "iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o",
      PactValue::Object(yielded.clone()),
      "EhgUPjWmrhpylJ03xfwSUilEP1u9LNJYGHfgiqccFPQ",
      Some(2),
    );
    r.continuation = Some(DefPactExec {
      step_count: 3,
      yield_: Some(Yield {
        data: yielded,
        provenance: None,
        source_chain: None,
      }),
      step: 0,
      id: pact_id.clone(),
      continuation: continuation.clone(),
      step_has_rollback: false,
      nested: BTreeMap::new(),
    });
    assert_eq!(
      r.to_json(),
      r#"{"gas":0,"result":{"status":"success","data":{"zz":{"int":2},"a":{"int":5}}},"reqKey":"iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o","logs":"EhgUPjWmrhpylJ03xfwSUilEP1u9LNJYGHfgiqccFPQ","metaData":null,"continuation":{"executed":null,"pactId":"iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o","stepHasRollback":false,"step":0,"yield":{"data":{"zz":{"int":2},"a":{"int":5}},"provenance":null},"continuation":{"args":[{"int":5}],"def":"m58d5a6.p"},"stepCount":3},"txId":2}"#
    );
  }

  #[test]
  fn cross_chain_yields_encode_as_the_reference_does() {
    let nc = ModuleName::new("nc67d05", None);
    let nh = hash("KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU");
    let mut r = success(
      "mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc",
      PactValue::Object(Arc::new(Object::from_fields([(Field("a".into()), int(1))]))),
      "ZY_9L79iqy9LsduL4OL152V8z_89JkRXLctP8lEi28Q",
      Some(9),
    );
    r.events.push(PactEvent {
      name: "X_YIELD".to_owned(),
      params: vec![
        PactValue::String("2".into()),
        PactValue::String("nc67d05.q".into()),
        PactValue::List(Vec::new().into()),
      ],
      module: ModuleName::new("pact", None),
      module_hash: nh.clone(),
    });
    r.continuation = Some(DefPactExec {
      step_count: 2,
      yield_: Some(Yield {
        data: Arc::new(Object::from_fields([(Field("a".into()), int(1))])),
        provenance: Some(Provenance {
          target_chain: "2".into(),
          module_hash: nh,
        }),
        source_chain: Some("".into()),
      }),
      step: 0,
      id: DefPactId("mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc".into()),
      continuation: DefPactContinuation {
        name: QualifiedName {
          name: "q".into(),
          module: nc,
        },
        args: Vec::new(),
      },
      step_has_rollback: false,
      nested: BTreeMap::new(),
    });
    assert_eq!(
      r.to_json(),
      r#"{"gas":0,"result":{"status":"success","data":{"a":{"int":1}}},"reqKey":"mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc","logs":"ZY_9L79iqy9LsduL4OL152V8z_89JkRXLctP8lEi28Q","events":[{"params":["2","nc67d05.q",[]],"name":"X_YIELD","module":{"namespace":null,"name":"pact"},"moduleHash":"KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU"}],"metaData":null,"continuation":{"executed":null,"pactId":"mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc","stepHasRollback":false,"step":0,"yield":{"data":{"a":{"int":1}},"provenance":{"targetChainId":"2","moduleHash":"KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU"},"source":""},"continuation":{"args":[],"def":"nc67d05.q"},"stepCount":2},"txId":9}"#
    );
  }

  #[test]
  fn failures_encode_as_the_reference_does() {
    let failure = |req_key: &str, error_type: &str, message: &str, origin: Option<FullyQualifiedName>| CommandResult {
      req_key: key(req_key).into(),
      tx_id: None,
      result: PactResult::Failure(OnChainError {
        error_type: error_type.to_owned(),
        message: message.to_owned(),
        info: ErrorInfo { origin, line: 0 },
      }),
      gas: 0,
      logs: None,
      continuation: None,
      meta_data: None,
      events: Vec::new(),
    };
    assert_eq!(
      failure("AIQgB8xoQioumAEkDfV8qO4puCkWc_dRjfX8eYKlCJY", "TxFailure", "boom", None).to_json(),
      r#"{"gas":0,"result":{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"boom","info":"<toplevel>:0"}},"reqKey":"AIQgB8xoQioumAEkDfV8qO4puCkWc_dRjfX8eYKlCJY","logs":null,"metaData":null,"continuation":null,"txId":null}"#
    );
    let origin = FullyQualifiedName {
      module: ModuleName::new("nc67d05", None),
      name: "g".into(),
      hash: hash("KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU"),
    };
    assert_eq!(
      failure(
        "m4KVrEhsPbj0Wj31ezDfPaPz04EZ4JLWOVxo2HfGpG0",
        "TxFailure",
        "inner",
        Some(origin)
      )
      .to_json(),
      r#"{"gas":0,"result":{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"inner","info":"nc67d05.g.{KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU}:0"}},"reqKey":"m4KVrEhsPbj0Wj31ezDfPaPz04EZ4JLWOVxo2HfGpG0","logs":null,"metaData":null,"continuation":null,"txId":null}"#
    );
  }

  /// Results the reference wrote read back to the same text.
  #[test]
  fn recorded_results_read_back() {
    for text in [
      r#"{"gas":0,"result":{"status":"success","data":{"zz":{"int":2},"a":{"int":5}}},"reqKey":"iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o","logs":"EhgUPjWmrhpylJ03xfwSUilEP1u9LNJYGHfgiqccFPQ","metaData":null,"continuation":{"executed":null,"pactId":"iNzSiDyFkhcwbO_BlBKQlIdY_bNMIChWlCLnapxs--o","stepHasRollback":false,"step":0,"yield":{"data":{"zz":{"int":2},"a":{"int":5}},"provenance":null},"continuation":{"args":[{"int":5}],"def":"m58d5a6.p"},"stepCount":3},"txId":2}"#,
      r#"{"gas":0,"result":{"status":"success","data":{"a":{"int":1}}},"reqKey":"mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc","logs":"ZY_9L79iqy9LsduL4OL152V8z_89JkRXLctP8lEi28Q","events":[{"params":["2","nc67d05.q",[]],"name":"X_YIELD","module":{"namespace":null,"name":"pact"},"moduleHash":"KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU"}],"metaData":null,"continuation":{"executed":null,"pactId":"mrmCVhwiOGA7eyQvEcUDl6DaKpEiRwkNnw9dmoCBYlc","stepHasRollback":false,"step":0,"yield":{"data":{"a":{"int":1}},"provenance":{"targetChainId":"2","moduleHash":"KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU"},"source":""},"continuation":{"args":[],"def":"nc67d05.q"},"stepCount":2},"txId":9}"#,
      r#"{"gas":0,"result":{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"boom","info":"<toplevel>:0"}},"reqKey":"AIQgB8xoQioumAEkDfV8qO4puCkWc_dRjfX8eYKlCJY","logs":null,"metaData":null,"continuation":null,"txId":null}"#,
      r#"{"gas":0,"result":{"status":"failure","error":{"callStack":[],"type":"TxFailure","message":"inner","info":"nc67d05.g.{KCmTxfsf-tmuN4pd0Yq3mxRWwITFUDvhQvfx9optzrU}:0"}},"reqKey":"m4KVrEhsPbj0Wj31ezDfPaPz04EZ4JLWOVxo2HfGpG0","logs":null,"metaData":null,"continuation":null,"txId":null}"#,
    ] {
      assert_eq!(CommandResult::from_json(text).unwrap().to_json(), text);
    }
    let e = CommandResult::from_json(r#"{"gas":0,"result":{"status":"failure"}}"#).unwrap_err();
    assert_eq!(e.to_string(), r#"Error in $: key "reqKey" not found"#);
  }

  #[test]
  fn poll_responses_use_the_legacy_key_order() {
    let keys = [
      "9B1l8n0GmZ7ho5ZTQ5Mts8ADhDEVVQzqV5TZArQkxb0",
      "SwORmbHYsdearnQ7jg8OMDc9nvtBSwI2We0V-lYxDMw",
      "6Q0IOO9LKjxoi9AheNUKjGa5hjEkJVJXm5ms5hqtoNs",
      "4ofmYh7oVvGmRGdt6DZ06hleRVwf8wr8D3316c5o-Zg",
      "MRFmxtchyCT389id4pr5y8_Wm46pQU8I9pPvWcEIF8I",
    ];
    let results = keys
      .iter()
      .zip(0..)
      .map(|(k, i)| success(k, int(i), EMPTY_LOGS, Some(u64::try_from(10 + i).unwrap())))
      .collect();
    let json = PollResponse { results }.to_json();
    let order: Vec<usize> = ["SwORm", "9B1l8", "4ofmY", "6Q0IO", "MRFmx"]
      .iter()
      .map(|k| json.find(&format!("\"{k}")).unwrap())
      .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{json}");
    assert!(json.starts_with(
      r#"{"SwORmbHYsdearnQ7jg8OMDc9nvtBSwI2We0V-lYxDMw":{"gas":0,"result":{"status":"success","data":{"int":1}},"#
    ));

    let rk = RequestKeys {
      request_keys: keys.iter().map(|k| key(k)).collect(),
    };
    let text = rk.to_json();
    assert_eq!(
      text,
      r#"{"requestKeys":["9B1l8n0GmZ7ho5ZTQ5Mts8ADhDEVVQzqV5TZArQkxb0","SwORmbHYsdearnQ7jg8OMDc9nvtBSwI2We0V-lYxDMw","6Q0IOO9LKjxoi9AheNUKjGa5hjEkJVJXm5ms5hqtoNs","4ofmYh7oVvGmRGdt6DZ06hleRVwf8wr8D3316c5o-Zg","MRFmxtchyCT389id4pr5y8_Wm46pQU8I9pPvWcEIF8I"]}"#
    );
    assert_eq!(RequestKeys::from_json(&text).unwrap(), rk);
    let poll = PollRequest::from_json(&text).unwrap();
    assert_eq!(poll.request_keys, rk.request_keys);
    assert_eq!(poll.to_json(), text);
    for (body, expected) in [
      (
        r#"{"requestKeys":[]}"#,
        "Error in $.requestKeys: parsing NonEmpty failed, unexpected empty list",
      ),
      (
        r#"{"requestKeys":{}}"#,
        "Error in $.requestKeys: parsing NonEmpty failed, expected Array, but encountered Object",
      ),
      ("{}", r#"Error in $: key "requestKeys" not found"#),
      (
        r#"{"requestKeys":["x"]}"#,
        "Error in $.requestKeys[0]: Base64-encoded bytestring has invalid size",
      ),
    ] {
      assert_eq!(PollRequest::from_json(body).unwrap_err().to_string(), expected);
    }
    assert_eq!(
      SubmitBatch::from_json(r#"{"cmds":[]}"#).unwrap_err().to_string(),
      "Error in $.cmds: parsing NonEmpty failed, unexpected empty list"
    );
    assert_eq!(
      ListenRequest::from_json(r#"{"listen":"abc"}"#).unwrap_err().to_string(),
      "Error in $.listen: Invalid hash length 3"
    );
  }

  /// `pact -s` answers: input that is not JSON fails first, then the
  /// decoder, and only then anything after the value.
  #[test]
  fn bodies_fail_in_aesons_order() {
    let zero = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let valid = format!(r#"{{"hash":"{zero}","sigs":[],"cmd":"c"}}"#);
    for (body, expected) in [
      (&b"{} x"[..], r#"Error in $: key "cmd" not found"#),
      (
        b"1}",
        "Error in $: parsing Command failed, expected Object, but encountered Number",
      ),
      (b"{\"a\" 1}", r#"Unexpected "1}", expecting :"#),
      (b"\xff", r#"Unexpected "\255", expecting JSON value"#),
      (
        b"\"\\x\"",
        "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream",
      ),
      (format!("{valid} x").as_bytes(), "Trailing garbage"),
      (format!("{valid}}}").as_bytes(), "Trailing garbage"),
    ] {
      assert_eq!(Command::from_json(body).unwrap_err().to_string(), expected);
    }
    assert!(Command::from_json(format!(" {valid}\n")).is_ok());
    let payload = Command::from_json(&valid).unwrap().verify().unwrap_err();
    assert_eq!(
      payload.to_string(),
      r#"Invalid command: Unexpected "c", expecting JSON value"#
    );
  }

  #[test]
  fn submit_batches_round_trip() {
    let send = fixture("a2.send.json");
    let batch = SubmitBatch::from_json(send.trim_end()).unwrap();
    assert_eq!(batch.to_json() + "\n", send);
    let verified = batch.cmds[0].verify().unwrap();
    assert_eq!(verified.payload.to_json(), batch.cmds[0].cmd);
  }

  /// A browser assertion from the reference's `SignatureSchemeTests`.
  #[test]
  fn webauthn_signatures_verify() {
    let key = "a5010203262001215820025b213619e0cbeadf7a4c62784f865d61c4da9268c724fa133efcf90ca7e002\
               22582062ab25b410da272d9f2505b509bf599ac04f34888fad7cbb107d368add79edf1";
    let sig = UserSig::WebAuthn(WebAuthnSig {
      client_data_json:
        "eyJ0eXBlIjoid2ViYXV0aG4uZ2V0IiwiY2hhbGxlbmdlIjoiTkFDbG5makJiT2o3R2ZuRTg2YzJOZVZHaTBZUkRKcllidUF0\
                         cmhFUzJiYyIsIm9yaWdpbiI6Imh0dHBzOi8vZ3JlZy10ZXN0aW5nLTIwMjMtMDItMDcuZ2l0aHViLmlvIiwiY3Jvc3NPcmln\
                         aW4iOmZhbHNlfQ"
          .to_owned(),
      authenticator_data: "+cNxurbmvuKrkAKBTgIRX89NPS7FT5KydvqIN951zwoBAAAADQ==".to_owned(),
      signature: "MEYCIQDwQF19+Wjxs0boANssWEKoUFKhwHgiaycIeU5kRlY+RwIhAIAfCOUDVHr5aCrVQ1pbvCEw1xkeF0s4yjD48sDe9uO7"
        .to_owned(),
    });
    let hash = key_hash("NAClnfjBbOj7GfnE86c2NeVGi0YRDJrYbuAtrhES2bc");
    for pub_key in [key.to_owned(), format!("WEBAUTHN-{key}")] {
      let signer = Signer {
        scheme: Some(Scheme::WebAuthn),
        pub_key,
        address: None,
        clist: Vec::new(),
      };
      assert_eq!(verify_user_sig(&hash, &sig, &signer, SigSchemes::Classic), Ok(()));
      assert_eq!(
        verify_user_sig(
          &key_hash("P7wJLbk1B1fiq09-6Xkr_NL1IgraWkvGhEh_YMYDQ2k"),
          &sig,
          &signer,
          SigSchemes::Classic
        ),
        Err("Hash mismatch, signature signs for the wrong transaction".to_owned())
      );
    }
    let encoded = r#"{"sig":"{\"authenticatorData\":\"a\",\"clientDataJSON\":\"b\",\"signature\":\"c\"}"}"#;
    let cmd = Command::from_json(format!(
      r#"{{"hash":"NAClnfjBbOj7GfnE86c2NeVGi0YRDJrYbuAtrhES2bc","sigs":[{encoded}],"cmd":"x"}}"#
    ))
    .unwrap();
    assert!(matches!(&cmd.sigs[0], UserSig::WebAuthn(w) if w.client_data_json == "b"));
    assert!(cmd.to_json().contains(encoded));
  }

  fn key_hash(text: &str) -> PactHash {
    PactHash::parse(text).unwrap()
  }
}
