//! The chain data Chainweb ships rather than computes: each network's
//! genesis payloads (transactions with their outputs) and the upgrade
//! transactions its forks run, copied from chainweb-node's generated
//! modules at the revision `README.md` names, their base64url text
//! unchanged.
//!
//! The definitions that say which payload a chain starts from and which
//! upgrade runs where are `kda-chainweb-version`'s; this crate holds only
//! the bytes, so builds that need no real network (the REPL, the browser)
//! do not carry them.

use kda_chainweb_payload::{PayloadError, PayloadWithOutputs};
use kda_chainweb_version::{ChainId, ChainwebVersion, Upgrade};
use kda_pact_api::{Command, DecodeError};
use kda_pact_crypto::decode_base64url;

macro_rules! genesis {
  ($name:literal) => {
    include_str!(concat!("../genesis/", $name, ".json"))
  };
}

macro_rules! upgrade {
  ($name:literal) => {
    include_str!(concat!("../upgrades/", $name, ".txt"))
  };
}

const MAINNET: [&str; 10] = [
  genesis!("Mainnet0Payload"),
  genesis!("Mainnet1Payload"),
  genesis!("Mainnet2Payload"),
  genesis!("Mainnet3Payload"),
  genesis!("Mainnet4Payload"),
  genesis!("Mainnet5Payload"),
  genesis!("Mainnet6Payload"),
  genesis!("Mainnet7Payload"),
  genesis!("Mainnet8Payload"),
  genesis!("Mainnet9Payload"),
];

const COIN_V2: [&str; 10] = [
  upgrade!("Mainnet0Transactions"),
  upgrade!("Mainnet1Transactions"),
  upgrade!("Mainnet2Transactions"),
  upgrade!("Mainnet3Transactions"),
  upgrade!("Mainnet4Transactions"),
  upgrade!("Mainnet5Transactions"),
  upgrade!("Mainnet6Transactions"),
  upgrade!("Mainnet7Transactions"),
  upgrade!("Mainnet8Transactions"),
  upgrade!("Mainnet9Transactions"),
];

/// The JSON of `chain`'s recorded genesis payload on `version`, as
/// Chainweb's `/payload/<hash>/outputs` would serve it, with only the
/// payload hash among the hashes.
#[must_use]
pub fn genesis_payload_json(version: &ChainwebVersion, chain: ChainId) -> Option<&'static str> {
  if !version.graph.contains(chain) {
    return None;
  }
  let c = chain.index();
  // By code: a development network may carry another name as its
  // `networkId`, and its genesis is still development's.
  Some(match version.code {
    0x0000_0005 if c < 10 => MAINNET[c],
    0x0000_0005 => genesis!("Mainnet10to19Payload"),
    0x0000_0007 if c == 0 => genesis!("Testnet040Payload"),
    0x0000_0007 => genesis!("Testnet041to19Payload"),
    0x0000_0001 if c == 0 => genesis!("RecapDevelopment0Payload"),
    0x0000_0001 if c < 10 => genesis!("RecapDevelopment1to9Payload"),
    0x0000_0001 => genesis!("RecapDevelopment10to19Payload"),
    0x0000_0002 if c == 0 => genesis!("Development0Payload"),
    0x0000_0002 => genesis!("Development1to19Payload"),
    _ => return None,
  })
}

/// `chain`'s recorded genesis payload on `version`, its hashes computed
/// and checked against the hash Chainweb recorded.
///
/// # Errors
///
/// A recorded payload that does not hash to its recorded hash.
pub fn genesis_payload(version: &ChainwebVersion, chain: ChainId) -> Option<Result<PayloadWithOutputs, PayloadError>> {
  genesis_payload_json(version, chain).map(PayloadWithOutputs::parse)
}

/// The commands of an upgrade, one per line, each the unpadded base64url
/// of the command's JSON; `None` for coin v2 on a chain past the first
/// ten, which Chainweb never had.
#[must_use]
pub fn upgrade_text(upgrade: Upgrade) -> Option<&'static str> {
  Some(match upgrade {
    Upgrade::CoinV2(n) => COIN_V2.get(usize::from(n)).copied()?,
    Upgrade::RecapCoinV2 => upgrade!("RecapDevelopmentTransactions"),
    Upgrade::CoinV3 => upgrade!("CoinV3Transactions"),
    Upgrade::CoinV4 => upgrade!("CoinV4Transactions"),
    Upgrade::CoinV5 => upgrade!("CoinV5Transactions"),
    Upgrade::CoinV6 => upgrade!("CoinV6Transactions"),
    Upgrade::Kad20Chains => upgrade!("MainnetKADTransactions"),
  })
}

/// Why an upgrade command did not decode.
#[derive(Debug)]
pub enum UpgradeError {
  Unknown(Upgrade),
  Base64(usize),
  Command(usize, DecodeError),
}

/// The commands of an upgrade, in the order they run.
///
/// # Errors
///
/// An upgrade Chainweb never had, or the first command that is not
/// base64url of a command's JSON.
pub fn upgrade_commands(upgrade: Upgrade) -> Result<Vec<Command>, UpgradeError> {
  upgrade_text(upgrade)
    .ok_or(UpgradeError::Unknown(upgrade))?
    .lines()
    .enumerate()
    .map(|(i, line)| {
      let json = decode_base64url(line.as_bytes()).map_err(|_| UpgradeError::Base64(i))?;
      Command::from_json(json).map_err(|e| UpgradeError::Command(i, e))
    })
    .collect()
}
