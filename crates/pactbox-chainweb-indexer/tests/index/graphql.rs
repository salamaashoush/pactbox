//! The GraphQL API over an index of the recorded development network: our
//! SDL against indexer-kadena's, every operation consumers send (the
//! corpus in `tests/corpus`, extracted from their repositories) answered
//! without errors and with data, and the limits the reference keeps.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_graphql::parser::types::{ServiceDocument, Type, TypeKind, TypeSystemDefinition};
use async_graphql::{Request, Variables};
use futures_util::StreamExt;
use pactbox_chainweb_indexer::graphql::{Api, KadenaSchema};
use pactbox_chainweb_indexer::query::{self, TxFilter};
use pactbox_chainweb_indexer::{Reader, Window};
use pactbox_chainweb_version::ChainwebVersion;
use pactbox_crypto::{encode_base64, encode_base64url};
use pactbox_value::json::Json;
use tokio::sync::broadcast;

use crate::support::indexed_development;

struct Fixture {
  schema: KadenaSchema,
  block: String,
  request_key: String,
}

fn fixture(name: &str) -> Fixture {
  let path = indexed_development(name);
  let reader = Arc::new(Reader::open(&path).expect("a reader"));
  let (block, request_key) = reader
    .read(|c| {
      let x = query::transactions(
        c,
        &TxFilter {
          code: Some("transfer-crosschain".to_owned()),
          min_height: Some(1),
          ..TxFilter::default()
        },
        &Window::first(1),
      )?;
      let (_, t) = x.rows.into_iter().next().expect("the cross-chain transfer");
      Ok((t.block_hash.to_string(), encode_base64url(&t.request_key)))
    })
    .expect("read");
  let (commits, _) = broadcast::channel(16);
  let schema = Api::new(
    reader,
    None,
    ChainwebVersion::development(),
    commits,
    "http://127.0.0.1:1848".to_owned(),
  )
  .schema();
  Fixture {
    schema,
    block,
    request_key,
  }
}

fn runtime() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("a runtime")
}

fn json(v: &async_graphql::Value) -> Json {
  Json::parse(&v.clone().into_json().expect("JSON").to_string()).expect("JSON")
}

/// The development network's values for the variables consumers name.
fn variables(file: &str, given: &Json, f: &Fixture) -> Variables {
  let account_id = encode_base64(br#"FungibleAccount:["coin", "sender00"]"#);
  let block_id = encode_base64(format!("Block:{}", f.block).as_bytes());
  let mut out = BTreeMap::new();
  if let Json::Object(m) = given {
    for (k, v) in m {
      let value = match k.as_str() {
        "accountName" | "account" => Json::String("sender00".to_owned()),
        "requestKey" => Json::String(f.request_key.clone()),
        "hash" => Json::String(f.block.clone()),
        "id" if file.contains("block") => Json::String(block_id.clone()),
        "id" => Json::String(account_id.clone()),
        "startHeight" | "minHeight" => Json::Number("0".to_owned()),
        "endHeight" | "maxHeight" => Json::Number("30".to_owned()),
        "qualifiedName" => Json::String("coin.TRANSFER".to_owned()),
        "parametersFilter" | "filter" => Json::String(r#"{"array_contains":"sender00"}"#.to_owned()),
        "chainId" => Json::String("0".to_owned()),
        "code" | "detailsCode" => Json::String("(+ 1 2)".to_owned()),
        _ => v.clone(),
      };
      out.insert(k.clone(), value);
    }
  }
  Variables::from_value(value(&Json::Object(out)))
}

fn value(j: &Json) -> async_graphql::Value {
  use async_graphql::{Name, Number, Value};
  match j {
    Json::Null => Value::Null,
    Json::Bool(b) => Value::Boolean(*b),
    Json::Number(n) => Value::Number(Number::from(n.parse::<i64>().expect("a whole number"))),
    Json::String(s) => Value::String(s.clone()),
    Json::Array(items) => Value::List(items.iter().map(value).collect()),
    Json::Object(m) => Value::Object(m.iter().map(|(k, v)| (Name::new(k), value(v))).collect()),
  }
}

fn corpus() -> Vec<(String, String, Json)> {
  let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus"));
  let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
    .expect("the corpus")
    .map(|e| e.expect("an entry").path())
    .collect();
  files.sort();
  files
    .into_iter()
    .map(|p| {
      let text = std::fs::read_to_string(&p).expect("an operation");
      let vars = text
        .lines()
        .find_map(|l| l.strip_prefix("# variables: "))
        .and_then(Json::parse)
        .unwrap_or(Json::Object(BTreeMap::new()));
      (
        p.file_name().expect("a name").to_string_lossy().into_owned(),
        text,
        vars,
      )
    })
    .collect()
}

/// Operations whose subject the development network does not have: it
/// has no marmalade, so no account holds a poly-fungible token.
const EMPTY_ON_DEVELOPMENT: &[&str] = &["proof-of-us-GetTokens.graphql"];

#[test]
fn every_consumer_operation_validates_and_answers() {
  let f = fixture("gql-corpus");
  let rt = runtime();
  let operations = corpus();
  assert!(operations.len() >= 40, "{} operations", operations.len());
  for (file, text, given) in operations {
    let request = Request::new(text.clone()).variables(variables(&file, &given, &f));
    if text.contains("subscription ") && !text.contains("query ") {
      let first = rt.block_on(async {
        let mut stream = f.schema.execute_stream(request);
        tokio::time::timeout(Duration::from_secs(2), stream.next()).await
      });
      if let Ok(Some(response)) = first {
        assert!(response.errors.is_empty(), "{file}: {:?}", response.errors);
      }
      continue;
    }
    let response = rt.block_on(f.schema.execute(request));
    assert!(response.errors.is_empty(), "{file}: {:?}", response.errors);
    let data = json(&response.data);
    let Json::Object(fields) = &data else {
      panic!("{file}: no data");
    };
    if EMPTY_ON_DEVELOPMENT.contains(&file.as_str()) {
      continue;
    }
    assert!(
      fields.values().any(|v| !matches!(v, Json::Null)),
      "{file}: every field is null: {}",
      data.to_text()
    );
  }
}

fn run(f: &Fixture, rt: &tokio::runtime::Runtime, query: &str) -> (Json, Vec<String>) {
  let response = rt.block_on(f.schema.execute(Request::new(query)));
  (
    json(&response.data),
    response.errors.iter().map(|e| e.message.clone()).collect(),
  )
}

static NULL: Json = Json::Null;

fn at<'a>(j: &'a Json, path: &[&str]) -> &'a Json {
  path.iter().fold(j, |j, p| match j {
    Json::Array(items) => p.parse::<usize>().ok().and_then(|i| items.get(i)).unwrap_or(&NULL),
    _ => j.get(p).unwrap_or(&NULL),
  })
}

#[test]
fn a_transaction_has_the_references_forms() {
  let f = fixture("gql-transaction");
  let rt = runtime();
  let (data, errors) = run(
    &f,
    &rt,
    &format!(
      r#"{{ transaction(requestKey: "{}") {{
        id hash
        cmd {{ meta {{ chainId gasLimit gasPrice ttl sender creationTime }} networkId nonce
               payload {{ __typename ... on ExecutionPayload {{ code data }} }}
               signers {{ pubkey orderIndex clist {{ name args }} }} }}
        result {{ __typename ... on TransactionResult {{ gas goodResult badResult transactionId eventCount height
          continuation block {{ height chainId hash }}
          transfers {{ totalCount edges {{ node {{ amount senderAccount receiverAccount
            crossChainTransfer {{ amount chainId height senderAccount receiverAccount }} }} }} }}
          events {{ totalCount edges {{ node {{ qualifiedName orderIndex parameters }} }} }} }} }} }} }}"#,
      f.request_key
    ),
  );
  assert_eq!(errors, Vec::<String>::new());
  let t = at(&data, &["transaction"]);
  let meta = at(t, &["cmd", "meta"]);
  assert_eq!(at(meta, &["chainId"]), &Json::Number("0".to_owned()));
  assert_eq!(at(meta, &["gasLimit"]), &Json::String("3000".to_owned()));
  assert_eq!(at(meta, &["gasPrice"]), &Json::String("0.00000001".to_owned()));
  assert_eq!(at(meta, &["ttl"]), &Json::String("28800".to_owned()));
  assert_eq!(
    at(meta, &["creationTime"]),
    &Json::String("2026-11-26T21:39:09.000Z".to_owned())
  );
  let code = at(t, &["cmd", "payload", "code"]).as_str().expect("code");
  assert!(code.starts_with("\"(coin.transfer-crosschain"), "{code}");
  let result = at(t, &["result"]);
  assert_eq!(at(result, &["__typename"]).as_str(), Some("TransactionResult"));
  assert!(matches!(at(result, &["gas"]), Json::String(_)));
  assert!(matches!(at(result, &["height"]), Json::Number(_)));
  assert!(!matches!(at(result, &["continuation"]), Json::Null));
  let Json::Array(edges) = at(result, &["transfers", "edges"]) else {
    panic!("no transfers");
  };
  let burn = edges
    .iter()
    .map(|e| at(e, &["node"]))
    .find(|t| at(t, &["receiverAccount"]).as_str() == Some(""))
    .expect("the burn");
  let mint = at(burn, &["crossChainTransfer"]);
  assert_eq!(at(mint, &["chainId"]), &Json::Number("1".to_owned()));
  assert_eq!(at(mint, &["height"]), &Json::Number("19".to_owned()));
  assert_eq!(at(mint, &["senderAccount"]).as_str(), Some(""));
  assert_eq!(at(burn, &["amount"]), &Json::String("1".to_owned()));
}

/// A union member none of whose fields the query selects is `{}`, as
/// GraphQL answers it: the explorer reads `payload.code` of every
/// transaction, continuations included.
#[test]
fn an_unselected_union_member_is_an_empty_object() {
  let f = fixture("gql-union");
  let rt = runtime();
  let (data, errors) = run(
    &f,
    &rt,
    r#"{ transactions(chainId: "1", minHeight: 19, maxHeight: 19) { edges { node { cmd { payload { ... on ExecutionPayload { code } } } } } } }"#,
  );
  assert_eq!(errors, Vec::<String>::new());
  let payload = at(&data, &["transactions", "edges", "0", "node", "cmd", "payload"]);
  assert_eq!(payload, &Json::Object(BTreeMap::new()));
}

#[test]
fn a_block_has_the_references_forms() {
  let f = fixture("gql-block");
  let rt = runtime();
  let (data, errors) = run(
    &f,
    &rt,
    &format!(
      r#"{{ block(hash: "{}") {{ id height chainId difficulty flags nonce weight target powHash epoch creationTime
        totalGasUsedInKda canonical neighbors {{ chainId hash }} parent {{ height }}
        minerAccount {{ accountName balance guard {{ __typename raw }} }}
        transactions {{ totalCount }} events {{ totalCount }} }} }}"#,
      f.block
    ),
  );
  assert_eq!(errors, Vec::<String>::new());
  let b = at(&data, &["block"]);
  assert_eq!(at(b, &["height"]), &Json::Number("14".to_owned()));
  assert!(matches!(at(b, &["difficulty"]), Json::Number(_)));
  assert!(matches!(at(b, &["flags"]), Json::String(_)));
  assert!(matches!(at(b, &["nonce"]), Json::String(_)));
  assert_eq!(at(b, &["parent", "height"]), &Json::Number("13".to_owned()));
  assert_eq!(at(b, &["powHash"]).as_str().map(str::len), Some(64));
  let gas = at(b, &["totalGasUsedInKda"]).as_str().expect("gas");
  assert_eq!(gas.split_once('.').map(|(_, f)| f.len()), Some(10), "{gas}");
  assert_eq!(at(b, &["transactions", "totalCount"]), &Json::Number("1".to_owned()));
  assert_eq!(
    at(b, &["minerAccount", "accountName"])
      .as_str()
      .map(|a| a.starts_with("k:")),
    Some(true)
  );

  // parametersFilter is honoured.
  let count = |filter: &str| {
    let (data, errors) = run(
      &f,
      &rt,
      &format!(
        r#"{{ events(qualifiedEventName: "coin.TRANSFER", chainId: "0", minHeight: 1, parametersFilter: {}) {{ totalCount }} }}"#,
        Json::String(filter.to_owned()).to_text()
      ),
    );
    assert_eq!(errors, Vec::<String>::new());
    at(&data, &["events", "totalCount"]).clone()
  };
  assert_eq!(
    count(r#"{"path":["1"],"equals":"sender01"}"#),
    Json::Number("1".to_owned())
  );
  assert_eq!(
    count(r#"{"array_contains":["sender00","sender01"]}"#),
    Json::Number("1".to_owned())
  );

  // The account the transfer paid, its chains as the index saw them.
  let (data, errors) = run(
    &f,
    &rt,
    r#"{ fungibleAccount(accountName: "sender01") { id accountName fungibleName totalBalance
      chainAccounts { chainId balance } transfers(first: 2) { totalCount pageInfo { hasNextPage }
      edges { cursor node { amount requestKey } } } } }"#,
  );
  assert_eq!(errors, Vec::<String>::new());
  let account = at(&data, &["fungibleAccount"]);
  assert_eq!(at(account, &["accountName"]).as_str(), Some("sender01"));
  assert!(matches!(at(account, &["chainAccounts"]), Json::Array(a) if !a.is_empty()));
}

#[test]
fn the_references_limits_hold() {
  let f = fixture("gql-limits");
  let rt = runtime();
  let (_, errors) = run(&f, &rt, "{ transfers(first: 2, last: 2) { totalCount } }");
  assert_eq!(
    errors,
    [r#"You cannot use both "first" and "last" at the same time. Please use only one or none."#]
  );
  let (_, errors) = run(
    &f,
    &rt,
    r#"{ transfers(after: "MTox", before: "MTox") { totalCount } }"#,
  );
  assert_eq!(
    errors,
    [r#"You cannot use both "after" and "before" at the same time. Please use only one or none."#]
  );
  // (1 + children) times `first`, a field without a directive costing its
  // children: 1,000 transfers with three fields of cost 1 are 4,000, the
  // limit; one more is over it.
  let (_, errors) = run(
    &f,
    &rt,
    "{ transfers(first: 1000) { edges { node { amount block { height } transaction { hash } crossChainTransfer { amount } } } } }",
  );
  assert_eq!(errors, Vec::<String>::new());
  let (_, errors) = run(
    &f,
    &rt,
    "{ transfers(first: 1000) { edges { node { block { parent { height } } transaction { hash } crossChainTransfer { amount } } } } }",
  );
  assert_eq!(errors.len(), 1, "{errors:?}");
  assert!(errors[0].contains("complex"), "{errors:?}");
  // Twelve fields with a selection pass; thirteen do not.
  let nested = |k: usize| {
    format!(
      "{{ block(hash: \"x\") {{ {}height{} }} }}",
      "parent { ".repeat(k - 1),
      " }".repeat(k - 1)
    )
  };
  let (_, errors) = run(&f, &rt, &nested(12));
  assert!(errors.iter().all(|e| !e.contains("deep")), "{errors:?}");
  let (_, errors) = run(&f, &rt, &nested(13));
  assert!(errors.iter().any(|e| e.contains("deep")), "{errors:?}");
}

/// What a type of the schema is, field by field, for comparing SDL.
fn shape(doc: &ServiceDocument) -> BTreeMap<String, BTreeMap<String, String>> {
  let ty = |t: &Type| t.to_string();
  let mut out = BTreeMap::new();
  for def in &doc.definitions {
    let TypeSystemDefinition::Type(t) = def else {
      continue;
    };
    let t = &t.node;
    let name = t.name.node.to_string();
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    match &t.kind {
      TypeKind::Object(o) => {
        for i in &o.implements {
          fields.insert(format!("implements {}", i.node), String::new());
        }
        for f in &o.fields {
          let f = &f.node;
          let mut args: Vec<String> = f
            .arguments
            .iter()
            .map(|a| {
              let a = &a.node;
              let default = a
                .default_value
                .as_ref()
                .map(|d| format!(" = {}", d.node))
                .unwrap_or_default();
              format!("{}: {}{default}", a.name.node, ty(&a.ty.node))
            })
            .collect();
          args.sort();
          fields.insert(
            f.name.node.to_string(),
            format!("({}) {}", args.join(", "), ty(&f.ty.node)),
          );
        }
      },
      TypeKind::Interface(i) => {
        for f in &i.fields {
          fields.insert(f.node.name.node.to_string(), ty(&f.node.ty.node));
        }
      },
      TypeKind::Union(u) => {
        let mut members: Vec<String> = u.members.iter().map(|m| m.node.to_string()).collect();
        members.sort();
        fields.insert("members".to_owned(), members.join(" | "));
      },
      TypeKind::InputObject(i) => {
        for f in &i.fields {
          fields.insert(f.node.name.node.to_string(), ty(&f.node.ty.node));
        }
      },
      TypeKind::Enum(e) => {
        for v in &e.values {
          fields.insert(v.node.value.node.to_string(), String::new());
        }
      },
      TypeKind::Scalar => {},
    }
    // A type defined twice (the reference's `Transaction`) is the union of
    // its definitions, as graphql-tools merges them.
    out.entry(name).or_insert_with(BTreeMap::new).extend(fields);
  }
  out
}

const OMITTED_TYPES: &[&str] = &[
  "TimeFrame",
  "ChartDataPoint",
  "PoolCharts",
  "Pool",
  "QueryPoolsConnection",
  "QueryPoolsConnectionEdge",
  "PoolOrderBy",
  "PoolTransactionType",
  "PoolTransaction",
  "PoolTransactionsConnection",
  "PoolTransactionEdge",
  "LiquidityBalance",
  "LiquidityPositionOrderBy",
  "LiquidityPosition",
  "LiquidityPositionsConnection",
  "LiquidityPositionEdge",
  "DexMetrics",
  "TokenPrice",
];

const OMITTED_QUERIES: &[&str] = &[
  "pools",
  "pool",
  "poolTransactions",
  "liquidityPositions",
  "dexMetrics",
  "lastTokenPriceInKda",
  "tokenPrice",
  "tokenPrices",
];

#[test]
fn the_schema_is_indexer_kadenas_without_the_dex() {
  let refs = std::env::var("KADENA_REFS").map_or_else(
    |_| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../kadena-refs")),
    PathBuf::from,
  );
  let path = refs.join("indexer-kadena/indexer/src/kadena-server/config/schema.graphql");
  let Ok(reference) = std::fs::read_to_string(&path) else {
    eprintln!(
      "the_schema_is_indexer_kadenas_without_the_dex: no {}, skipped",
      path.display()
    );
    return;
  };
  let reference = shape(&async_graphql::parser::parse_schema(&reference).expect("the reference parses"));
  let f = fixture("gql-sdl");
  let ours = shape(&async_graphql::parser::parse_schema(f.schema.sdl()).expect("ours parses"));
  let mut differences = Vec::new();
  for (name, fields) in &reference {
    if OMITTED_TYPES.contains(&name.as_str()) {
      if ours.contains_key(name) {
        differences.push(format!("{name}: omitted, but present"));
      }
      continue;
    }
    let Some(mine) = ours.get(name) else {
      differences.push(format!("{name}: missing"));
      continue;
    };
    for (field, def) in fields {
      if name == "Query" && OMITTED_QUERIES.contains(&field.as_str()) {
        continue;
      }
      match mine.get(field) {
        None => differences.push(format!("{name}.{field}: missing")),
        Some(d) if d != def => differences.push(format!("{name}.{field}: {d}, not {def}")),
        Some(_) => {},
      }
    }
    for field in mine.keys() {
      if !fields.contains_key(field) {
        differences.push(format!("{name}.{field}: not in the reference"));
      }
    }
  }
  for name in ours.keys() {
    if !reference.contains_key(name) {
      differences.push(format!("{name}: not in the reference"));
    }
  }
  assert_eq!(differences, Vec::<String>::new());
}
