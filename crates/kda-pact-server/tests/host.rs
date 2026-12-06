//! Integration tests for [`kda_pact_server::Host`] and the `/dev/*` control
//! routes (`POST /dev/snapshot`, `/dev/revert`, `/dev/release`, `/dev/time`,
//! `GET /dev/events`).

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use kda_pact_api::Command;
  use kda_pact_crypto::decode_base16;
  use kda_pact_network::genesis::{ACCOUNTS, Account};
  use kda_pact_network::{
    BlockTime, ChainGraph, ChainId, ChainwebVersion, Mining, MiningPolicy, Network, NetworkConfig, Tx, cap,
  };
  use kda_pact_num::Decimal;
  use std::sync::Arc;

  use kda_pact_server::{Capabilities, Forks, Host, HostAccount, HostInfo};
  use kda_pact_value::PactValue;
  use kda_pact_value::json::Json;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpStream;

  use crate::common::{post, request};

  fn secret(a: Account) -> [u8; 32] {
    decode_base16(a.secret_key.as_bytes()).unwrap().try_into().unwrap()
  }

  fn now() -> i64 {
    i64::try_from(
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs(),
    )
    .unwrap()
  }

  fn pact(chain: u32, endpoint: &str) -> String {
    format!("/chainweb/0.0/development/chain/{chain}/pact/api/v1/{endpoint}")
  }

  fn parse_port(url: &str) -> u16 {
    url.rsplit(':').next().unwrap().parse::<u16>().unwrap()
  }

  fn transfer_cmd(from: Account, to: &str, amount: &str, nonce: &str) -> Command {
    let tx = Tx::exec(format!("(coin.transfer \"{}\" \"{to}\" {amount})", from.name))
      .sender(from.name)
      .signed_by(
        from.public_key,
        secret(from),
        vec![
          cap("coin.GAS", vec![]).unwrap(),
          cap(
            "coin.TRANSFER",
            vec![
              PactValue::String(from.name.into()),
              PactValue::String(to.into()),
              PactValue::Decimal(Decimal::parse(amount).unwrap()),
            ],
          )
          .unwrap(),
        ],
      );
    let payload = tx.payload("development", ChainId(0), now(), nonce);
    tx.command(&payload)
  }

  async fn send_ok(port: u16, cmd: &Command) {
    let body = format!("{{\"cmds\":[{}]}}", cmd.to_json());
    let r = post(port, &pact(0, "send"), &body).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let listen = post(port, &pact(0, "listen"), &format!("{{\"listen\":\"{}\"}}", cmd.hash)).await;
    assert_eq!(listen.status, 200, "{}", listen.body);
    let j = Json::parse(&listen.body).unwrap();
    assert_eq!(
      j.get("result").and_then(|r| r.get("status")).and_then(Json::as_str),
      Some("success"),
      "{}",
      listen.body
    );
  }

  async fn local_str(port: u16, code: &str) -> String {
    let tx = Tx::exec(code).sender(ACCOUNTS[0].name);
    let payload = tx.payload("development", ChainId(0), now(), "local");
    let cmd = tx.command(&payload);
    let r = post(port, &format!("{}?preflight=false", pact(0, "local")), &cmd.to_json()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let j = Json::parse(&r.body).unwrap();
    j.get("result").unwrap().get("data").unwrap().to_text()
  }

  fn base_network(graph: ChainGraph) -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(graph),
      genesis: true,
      mining: Mining::OnDemand(MiningPolicy::immediate()),
      block_time: BlockTime::WallClock,
      packages: kda_pact_network::prelude(),
      ..NetworkConfig::development()
    })
    .unwrap()
  }

  fn sample_info(chains: Vec<u32>, ns: &str) -> HostInfo {
    HostInfo {
      network_id: "development".to_owned(),
      chains,
      home_namespace: Some("app".to_owned()),
      namespace: Some(ns.to_owned()),
      bindings: std::collections::BTreeMap::from([("app".to_owned(), ns.to_owned())]),
      accounts: vec![HostAccount {
        name: "sender00".to_owned(),
        account: ACCOUNTS[0].name.to_owned(),
        public: ACCOUNTS[0].public_key.to_owned(),
        secret: ACCOUNTS[0].secret_key.to_owned(),
        scheme: kda_pact_api::Scheme::Ed25519,
      }],
      capabilities: Capabilities::ALL,
    }
  }

  #[tokio::test]
  async fn host_leases_isolated_workers_reverts_and_redeploys() {
    let mut base = base_network(ChainGraph::pair());
    let snap_v1 = base.snapshot().unwrap();
    let host = Host::bind(Arc::new(Forks(snap_v1)), sample_info(vec![0, 1], "n_v1"))
      .await
      .unwrap();
    let ctrl = host.local_addr().port();

    assert_eq!(request(ctrl, "GET", "/health-check", &[], "").await.status, 200);
    let handle = Json::parse(&host.handle_json()).unwrap();
    assert_eq!(handle.get("namespace").and_then(Json::as_str), Some("n_v1"));
    assert_eq!(
      handle.get("capabilities").map(Json::to_text).as_deref(),
      Some(r#"{"mine":true,"snapshot":true,"time":true}"#)
    );

    // Lease two workers independently.
    let l1 = Json::parse(&post(ctrl, "/lease", "{\"worker\":\"1\"}").await.body).unwrap();
    let l2 = Json::parse(&post(ctrl, "/lease", "{\"worker\":\"2\"}").await.body).unwrap();
    let p1 = parse_port(l1.get("url").and_then(Json::as_str).unwrap());
    let p2 = parse_port(l2.get("url").and_then(Json::as_str).unwrap());
    assert_ne!(p1, p2);
    assert_eq!(l1.get("generation").unwrap().to_text(), "1");

    // Mutate worker 1 (+11.0) and worker 2 (+22.0); each stays isolated.
    send_ok(p1, &transfer_cmd(ACCOUNTS[0], "sender01", "11.0", "w1-tx")).await;
    send_ok(p2, &transfer_cmd(ACCOUNTS[0], "sender01", "22.0", "w2-tx")).await;
    assert_eq!(local_str(p1, "(coin.get-balance \"sender01\")").await, "110000011");
    assert_eq!(local_str(p2, "(coin.get-balance \"sender01\")").await, "110000022");

    // Re-leasing worker 1 reuses its port and reverts state to base!
    let l1_again = Json::parse(&post(ctrl, "/lease", "{\"worker\":\"1\"}").await.body).unwrap();
    assert_eq!(parse_port(l1_again.get("url").and_then(Json::as_str).unwrap()), p1);
    assert_eq!(local_str(p1, "(coin.get-balance \"sender01\")").await, "110000000");

    // Redeploy with a new base state (+50.0 baked into base) and namespace.
    let baked = transfer_cmd(ACCOUNTS[0], "sender01", "50.0", "baked-tx");
    base.submit(ChainId(0), &baked).unwrap();
    host.redeploy(Arc::new(Forks(base.snapshot().unwrap())), Some("n_v2".to_owned()));

    let l1_v2 = Json::parse(&post(ctrl, "/lease", "{\"worker\":\"1\"}").await.body).unwrap();
    let p1_v2 = parse_port(l1_v2.get("url").and_then(Json::as_str).unwrap());
    assert_eq!(l1_v2.get("generation").unwrap().to_text(), "2");
    assert_eq!(l1_v2.get("namespace").and_then(Json::as_str), Some("n_v2"));
    assert_eq!(local_str(p1_v2, "(coin.get-balance \"sender01\")").await, "110000050");
  }

  #[tokio::test]
  async fn dev_routes_snapshot_revert_replay_time_and_sse() {
    let base = base_network(ChainGraph::pair());
    let host = Host::bind(
      Arc::new(Forks(base.snapshot().unwrap())),
      sample_info(vec![0, 1], "n_dev"),
    )
    .await
    .unwrap();
    let ctrl = host.local_addr().port();
    let lease = Json::parse(&post(ctrl, "/lease", "{\"worker\":\"1\"}").await.body).unwrap();
    let port = parse_port(lease.get("url").and_then(Json::as_str).unwrap());

    // Subscribe to SSE /dev/events.
    let mut sse = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!("GET /dev/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/event-stream\r\n\r\n");
    sse.write_all(req.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;

    // Take base snapshot (with browser Origin to verify CORS), run fixture (+15.0), take fixture snapshot, run test (+5.0).
    let snap_reply = request(
      port,
      "POST",
      "/dev/snapshot",
      &[
        ("content-type", "application/json"),
        ("origin", "http://localhost:5173"),
      ],
      "{}",
    )
    .await;
    assert_eq!(snap_reply.header("access-control-allow-origin"), Some("*"));
    let s0 = Json::parse(&snap_reply.body).unwrap().get("id").unwrap().to_text();
    send_ok(port, &transfer_cmd(ACCOUNTS[0], "sender01", "15.0", "fix-tx")).await;
    let s1 = Json::parse(&post(port, "/dev/snapshot", "{}").await.body)
      .unwrap()
      .get("id")
      .unwrap()
      .to_text();
    send_ok(port, &transfer_cmd(ACCOUNTS[0], "sender01", "5.0", "test-tx")).await;
    assert_eq!(local_str(port, "(coin.get-balance \"sender01\")").await, "110000020");

    // Revert to s0 -> balance reverts and SSE receives `event: reverted`.
    let rev0 = post(port, "/dev/revert", &format!("{{\"id\":{s0}}}")).await;
    assert_eq!(rev0.status, 200, "{}", rev0.body);
    assert_eq!(local_str(port, "(coin.get-balance \"sender01\")").await, "110000000");

    let mut received = String::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !received.contains("event: reverted") {
      let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
      assert!(!remaining.is_zero(), "timed out waiting for SSE reverted: {received}");
      let n = tokio::time::timeout(remaining, sse.read(&mut buf))
        .await
        .expect("read timeout")
        .unwrap();
      assert!(n > 0, "SSE stream closed early: {received}");
      received.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(received.contains("text/event-stream"), "{received}");

    // Fast-forward back into fixture snapshot s1 via replay!
    let rev1 = post(port, "/dev/revert", &format!("{{\"id\":{s1}}}")).await;
    assert_eq!(rev1.status, 200, "{}", rev1.body);
    assert_eq!(local_str(port, "(coin.get-balance \"sender01\")").await, "110000015");

    // Advance time by 1 day; verify refusal of time before head.
    let t_adv = post(port, "/dev/time", "{\"advance\":86400}").await;
    assert_eq!(t_adv.status, 200, "{}", t_adv.body);
    let t_new: i64 = Json::parse(&t_adv.body)
      .unwrap()
      .get("time")
      .unwrap()
      .to_text()
      .parse()
      .unwrap();
    let t_back = post(port, "/dev/time", "{\"set\":1}").await;
    assert_eq!(t_back.status, 400, "{}", t_back.body);
    let t_fwd = post(port, "/dev/time", &format!("{{\"set\":{}}}", t_new + 60_000_000)).await;
    assert_eq!(t_fwd.status, 200, "{}", t_fwd.body);

    // Release s1 -> subsequent revert returns 404.
    let rel = post(port, "/dev/release", &format!("{{\"id\":{s1}}}")).await;
    assert_eq!(rel.status, 200, "{}", rel.body);
    let gone = post(port, "/dev/revert", &format!("{{\"id\":{s1}}}")).await;
    assert_eq!(gone.status, 404, "{}", gone.body);
  }
}
