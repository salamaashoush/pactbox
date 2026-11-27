//! Every recorded payload in the client encoding: Pact reads it as the
//! same payload, and JavaScript writes back exactly the text it parsed.

#[cfg(test)]
mod client_json {
  use std::path::{Path, PathBuf};
  use std::process::Command as Process;

  use kda_pact_api::{Command, Payload, SubmitBatch};

  fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
  }

  /// Each recorded command's payload, with a few that exercise what the
  /// client encoding rewrites.
  fn payloads() -> Vec<Payload> {
    let mut texts = Vec::new();
    for entry in std::fs::read_dir(fixtures()).unwrap() {
      let path = entry.unwrap().path();
      let name = path.file_name().unwrap().to_string_lossy().into_owned();
      let text = std::fs::read_to_string(&path).unwrap();
      if name.ends_with(".send.json") {
        texts.extend(SubmitBatch::from_json(&text).unwrap().cmds.into_iter().map(|c| c.cmd));
      } else if name.ends_with(".local.json") {
        texts.push(Command::from_json(&text).unwrap().cmd);
      }
    }
    texts.push(
      r#"{"networkId":"testnet06","payload":{"exec":{"data":{"big":{"int":"170141183460469231731687303715884105727"},"d":12345678901234567890.123456789012345678901234567890,"esc":"\u0008\u000c\u0001 ","ks":{"keys":["k"],"pred":"keys-all"},"nested":{"x":[1.0,{"int":3}]}},"code":"(f)"}},"signers":[{"pubKey":"k","clist":[{"args":["a",2.5,{"int":1}],"name":"coin.TRANSFER"}]}],"meta":{"creationTime":1700000000,"ttl":28800,"gasLimit":150000,"chainId":"19","gasPrice":1.0e-8,"sender":"k:a"},"nonce":"n"}"#
        .to_owned(),
    );
    texts.iter().map(|t| Payload::from_json(t).unwrap()).collect()
  }

  #[test]
  fn pact_reads_the_client_text_as_the_same_payload() {
    let payloads = payloads();
    assert!(payloads.len() > 10);
    for p in &payloads {
      let client = p.to_client_json().unwrap();
      let read = Payload::from_json(&client).unwrap();
      assert_eq!(read.to_json(), p.to_json(), "{client}");
    }
  }

  #[test]
  fn javascript_writes_the_client_text_back_unchanged() {
    if Process::new("node").arg("--version").output().is_err() {
      eprintln!("no node: the JavaScript round trip is not checked");
      return;
    }
    let texts: Vec<String> = payloads().iter().map(|p| p.to_client_json().unwrap()).collect();
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("client-payloads.json");
    let mut list = String::from("[");
    for (i, t) in texts.iter().enumerate() {
      if i > 0 {
        list.push(',');
      }
      kda_pact_value::json::string(&mut list, t);
    }
    list.push(']');
    std::fs::write(&file, list).unwrap();
    let script = "const texts = JSON.parse(require('fs').readFileSync(process.argv[1], 'utf8'));\
      const changed = texts.filter(t => JSON.stringify(JSON.parse(t)) !== t);\
      if (changed.length) { console.error(changed.join('\\n')); process.exit(1); }\
      console.log(texts.length);";
    let out = Process::new("node").arg("-e").arg(script).arg(&file).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), texts.len().to_string());
  }
}
