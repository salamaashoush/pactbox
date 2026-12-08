//! Records chain data from a node's REST API as test data, every request
//! through `RestSource` and its pacer.
//!
//! `cargo run -p pactbox-chainweb-sync --example record_blocks -- <node url>
//! <version> <out file> [blocks per chain] [depth below the head]` records
//! a few recent blocks of every chain, headers and payloads.
//!
//! `... <node url> <version> <out file> headers <from>-<to>...` records
//! only headers: every header the node has at those heights on every
//! chain that exists there, orphans included.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_sync::{BlockSource, RestSource};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::encode_base64url;
use pactbox_value::json::string;

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let [url, version, out, rest @ ..] = args.as_slice() else {
    return Err(
      "usage: record_blocks <node url> <version> <out file> ([blocks per chain] [depth] | headers <from>-<to>...)"
        .into(),
    );
  };
  let mut source = RestSource::new(url, version);
  let recorded = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
  let mut json = String::from("{\"source\":");
  string(&mut json, url);
  json.push_str(",\"version\":");
  string(&mut json, version);
  write!(json, ",\"recorded\":{recorded},")?;
  if let [mode, windows @ ..] = rest
    && mode == "headers"
  {
    let v = ChainwebVersion::by_name(version).ok_or("an unknown version")?;
    record_headers(&mut source, &v, windows, &mut json)?;
  } else {
    record_blocks(&mut source, rest, &mut json)?;
  }
  json.push_str("}\n");
  std::fs::write(out, json)?;
  Ok(())
}

fn record_blocks(
  source: &mut RestSource,
  rest: &[String],
  json: &mut String,
) -> Result<(), Box<dyn std::error::Error>> {
  let count: u64 = rest.first().map_or(Ok(4), |n| n.parse())?;
  let depth: u64 = rest.get(1).map_or(Ok(10), |n| n.parse())?;
  let cut = source.cut()?;
  json.push_str("\"chains\":{");
  for (i, (chain, (height, _))) in cut.iter().enumerate() {
    let after = height.saturating_sub(depth + count);
    let blocks = source.blocks(*chain, after, usize::try_from(count)?)?;
    eprintln!("chain {chain}: {} blocks from height {}", blocks.len(), after + 1);
    if i > 0 {
      json.push(',');
    }
    write!(json, "\"{chain}\":[")?;
    for (j, (header, payload)) in blocks.iter().enumerate() {
      if j > 0 {
        json.push(',');
      }
      json.push_str("\n{\"header\":");
      string(json, &encode_base64url(&header.encode()));
      json.push_str(",\"payload\":");
      json.push_str(&payload.to_json());
      json.push('}');
    }
    json.push(']');
  }
  json.push('}');
  Ok(())
}

fn record_headers(
  source: &mut RestSource,
  v: &ChainwebVersion,
  windows: &[String],
  json: &mut String,
) -> Result<(), Box<dyn std::error::Error>> {
  let windows = windows
    .iter()
    .map(|w| {
      let (from, to) = w.split_once('-').ok_or("a window is <from>-<to>")?;
      Ok((from.parse::<u64>()?, to.parse::<u64>()?))
    })
    .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
  let mut chains: BTreeMap<ChainId, BTreeMap<(u64, BlockHash), BlockHeader>> = BTreeMap::new();
  for &(from, to) in &windows {
    for chain in v.graph.chains() {
      let Some(genesis) = v.genesis_height(chain).filter(|g| *g <= to) else {
        continue;
      };
      let headers = source.api().headers(chain, from.max(genesis), to)?;
      eprintln!("chain {chain}: {} headers at {from} to {to}", headers.len());
      let entries = chains.entry(chain).or_default();
      for h in headers {
        entries.insert((h.height(), h.hash()), h);
      }
    }
  }
  json.push_str("\"windows\":[");
  for (i, (from, to)) in windows.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    write!(json, "[{from},{to}]")?;
  }
  json.push_str("],\"headers\":{");
  for (i, (chain, headers)) in chains.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    write!(json, "\n\"{chain}\":[")?;
    for (j, h) in headers.values().enumerate() {
      if j > 0 {
        json.push(',');
      }
      json.push('\n');
      string(json, &encode_base64url(&h.encode()));
    }
    json.push(']');
  }
  json.push('}');
  Ok(())
}
