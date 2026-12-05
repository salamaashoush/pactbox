//! `pact server --chains --indexer`: the network indexed as it seals
//! blocks, the Kadena GraphQL API and chainweb-data's endpoints served
//! beside the node's.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::time::{Duration, Instant};

  use kda_pact_network::{ChainGraph, Miner};
  use kda_pact_server::{MiningMode, NodeConfig, NodeIndex, Server};
  use kda_pact_value::json::Json;

  use crate::common::{post, request};

  fn graphql(query: &str) -> String {
    let mut body = String::from("{\"query\":");
    kda_pact_value::json::string(&mut body, query);
    body.push('}');
    body
  }

  async fn last_height(port: u16) -> Option<u64> {
    let answer = post(port, "/graphql", &graphql("{ lastBlockHeight }")).await;
    let json = Json::parse(&answer.body)?;
    json.get("data")?.get("lastBlockHeight").and_then(|h| match h {
      Json::Number(n) => n.parse().ok(),
      _ => None,
    })
  }

  /// The highest head of the node's cut.
  async fn top(port: u16) -> u64 {
    let cut = request(port, "GET", "/chainweb/0.0/development/cut", &[], "").await;
    let json = Json::parse(&cut.body).unwrap();
    let Some(Json::Object(hashes)) = json.get("hashes") else {
      panic!("not a cut: {}", cut.body);
    };
    hashes
      .values()
      .filter_map(|c| c.get("height")?.to_text().parse::<u64>().ok())
      .max()
      .unwrap()
  }

  #[tokio::test(flavor = "multi_thread")]
  async fn blocks_are_indexed_as_they_are_sealed() {
    let dir = std::env::temp_dir().join(format!("pact-server-indexed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = NodeConfig {
      port: 0,
      graph: ChainGraph::pair(),
      network_id: "development".to_owned(),
      genesis: true,
      mining: MiningMode::Manual,
      miner: Miner::none(),
      packages: Vec::new(),
      indexer: Some(NodeIndex {
        database: dir.join("index.sqlite"),
        rest: true,
      }),
      header_stream: true,
      persist_dir: None,
      post_quantum: false,
    };
    let server = Server::bind_node(&config).await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(server.run());
    for round in 1..=3 {
      assert_eq!(post(port, "/make-blocks", r#"{"0":1,"1":1}"#).await.status, 200);
      let sealed = Instant::now();
      let height = top(port).await;
      while last_height(port).await != Some(height) {
        assert!(
          sealed.elapsed() < Duration::from_secs(5),
          "round {round}: height {height} not indexed"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
      }
    }
    let answer = post(
      port,
      "/graphql",
      &graphql("{ completedBlockHeights(heightCount: 1) { edges { node { height chainId } } } }"),
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let json = Json::parse(&answer.body).unwrap();
    let edges = json
      .get("data")
      .and_then(|d| d.get("completedBlockHeights"))
      .and_then(|c| c.get("edges"))
      .and_then(Json::as_array)
      .unwrap();
    assert_eq!(edges.len(), 2, "{}", answer.body);
    let recent = request(port, "GET", "/txs/recent", &[], "").await;
    assert_eq!(recent.status, 200, "{}", recent.body);
    assert_eq!(recent.header("content-type"), Some("application/json;charset=utf-8"));
    let stats = request(port, "GET", "/stats", &[], "").await;
    assert!(stats.body.contains("\"transactionCount\":"), "{}", stats.body);
    let _ = std::fs::remove_dir_all(&dir);
  }
}
