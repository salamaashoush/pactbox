//! Appends to a stopped development node's store a block on chain 0 that
//! runs one transfer twice, and prints the cut to push to a chainweb-node
//! (`PUT /cut` on its P2P API) with the block's header and payload
//! attached, from `origin`, a peer that node knows.
//!
//! `cargo run -p pactbox-chainweb-node --example repeat_block -- <database
//! directory> <peer id>@<host>:<port>`
//!
//! It recorded `pactbox-chainweb-fixtures/fixtures/development-repeat`.

use std::convert::Infallible;
use std::path::Path;
use std::rc::Rc;

use pactbox_chainweb_header::{BlockHeader, child_fields};
use pactbox_chainweb_pact::{BlockEnv, BlockLimits, Executor, Miner};
use pactbox_chainweb_payload::PayloadData;
use pactbox_chainweb_store::Store;
use pactbox_chainweb_sync::{BlockSource, CutHashes, PeerInfo, SourcedBlock};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::decode_base16;
use pactbox_network::genesis::ACCOUNTS;
use pactbox_network::{Tx, cap};
use pactbox_num::Decimal;
use pactbox_value::PactValue;

struct One(Option<SourcedBlock>);

impl BlockSource for One {
  type Error = Infallible;

  fn blocks(&mut self, _: ChainId, _: u64, _: usize) -> Result<Vec<SourcedBlock>, Infallible> {
    Ok(self.0.take().into_iter().collect())
  }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let [dir, origin] = args.as_slice() else {
    return Err("usage: repeat_block <database directory> <peer id>@<host>:<port>".into());
  };
  let origin = PeerInfo::parse(origin).ok_or("not <peer id>@<host>:<port>")?;
  let v = ChainwebVersion::development();
  let store = Store::open(Path::new(dir), v.clone())?;
  let mut cut = store.cut()?;
  let chain = ChainId(0);
  let parent = cut[&chain].clone();
  let (_, end) = store.head(chain)?.ok_or("chain 0 has no head")?;

  let [from, to, ..] = ACCOUNTS;
  let secret: [u8; 32] = decode_base16(from.secret_key.as_bytes())?
    .try_into()
    .map_err(|_| "a 32-byte key")?;
  let s = |t: &str| PactValue::String(t.into());
  let amount = PactValue::Decimal(Decimal::parse("1.0").ok_or("a decimal")?);
  let tx = Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.0)", from.name, to.name))
    .sender(from.name)
    .signed_by(
      from.public_key,
      secret,
      vec![
        cap("coin.TRANSFER", vec![s(from.name), s(to.name), amount]).ok_or("a capability")?,
        cap("coin.GAS", Vec::new()).ok_or("a capability")?,
      ],
    );
  let created = parent.creation_time() / 1_000_000 - 60;
  let command = tx.command(&tx.payload(&v.name, chain, created, "twice"));
  eprintln!("request key {}", command.hash);

  let miner = Miner::new(format!("k:{}", to.public_key), [to.public_key.to_owned()]);
  let mut state = store.open_chain(chain)?;
  state.state.set_spv(Rc::new(store.oracle(&parent)));
  state.state.db().begin_scope_at(end).map_err(|e| format!("{e:?}"))?;
  let block = BlockEnv {
    version: &v,
    chain,
    parent: &parent,
  };
  // The development network has no block gas limit, so neither may the
  // build, or the second run's gas limit would be lowered.
  let built = Executor::new().new_block(
    &mut state.state,
    &block,
    &miner,
    BlockLimits::chainweb(u64::MAX),
    &[command.clone(), command],
    |_| Vec::new(),
  )?;
  state.state.db().discard_scope().map_err(|e| format!("{e:?}"))?;
  let payload = built.payload;

  let adjacents: Vec<&BlockHeader> = v
    .graph_at(parent.height() + 1)
    .adjacent(chain)
    .iter()
    .map(|a| &cut[a])
    .collect();
  let fields = child_fields(
    &v,
    &parent,
    &adjacents,
    payload.payload.hash,
    parent.creation_time() + 30_000_000,
    0,
    v.fork_number,
  )?;
  let header = BlockHeader::new(fields);
  let data = PayloadData::parse(&payload.data_json())?;
  store.replay(
    &mut state,
    &mut Executor::new(),
    &mut One(Some((header.clone(), payload))),
    1,
    None,
  )?;

  cut.insert(chain, header.clone());
  let mut pushed = CutHashes::of(cut.values(), &v.name, Some(origin));
  pushed.headers.insert(header.hash(), header);
  pushed.payloads.insert(data.payload.hash, data);
  println!("{}", pushed.to_json());
  Ok(())
}
