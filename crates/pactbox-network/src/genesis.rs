//! What every chain starts with: the development network's genesis block,
//! built as Chainweb's `ea` tool builds it. Each transaction comes from a
//! request YAML file copied from chainweb-node (`genesis/development/`,
//! whose README names the revision), built as Pact 4's `pact -a` builds it. `ea` then
//! sets the payload's creation time to 0 and its TTL to two days and
//! encodes it again, keeping the request key and signatures of the payload
//! it was built with, so a genesis command's hash is not the hash of its
//! own payload text.

use std::path::PathBuf;
use std::sync::OnceLock;

use pactbox_api::{ApiPublicMeta, ApiRequest, Command, Payload, RequestError, RequestFiles};
use pactbox_crypto::decode_base16;
use pactbox_num::Integer;
use pactbox_value::Time;

use pactbox_chainweb_version::ChainId;

/// `defaultMaxTTL`, two days in seconds, which `ea` gives every genesis
/// payload.
const EA_TTL: i64 = 172_800;

/// The files of a genesis directory, by path within it.
pub type GenesisFiles = &'static [(&'static str, &'static str)];

macro_rules! genesis_file {
  ($path:literal) => {
    ($path, include_str!(concat!("../genesis/development/", $path)))
  };
}

const DEVELOPMENT_FILES: GenesisFiles = &[
  genesis_file!("pact/coin-contract/v1/load-fungible-asset.yaml"),
  genesis_file!("pact/coin-contract/v1/fungible-v1.pact"),
  genesis_file!("pact/coin-contract/v4/load-fungible-xchain-v1.yaml"),
  genesis_file!("pact/coin-contract/v4/fungible-xchain-v1.pact"),
  genesis_file!("pact/coin-contract/v2/load-fungible-asset-v2.yaml"),
  genesis_file!("pact/coin-contract/v2/fungible-v2.pact"),
  genesis_file!("pact/coin-contract/install-coin-contract.yaml"),
  genesis_file!("pact/coin-contract/coin-install.pact"),
  genesis_file!("pact/gas-payer/load-gas-payer.yaml"),
  genesis_file!("pact/gas-payer/gas-payer-v1.pact"),
  genesis_file!("pact/genesis/ns-v2.yaml"),
  genesis_file!("pact/namespaces/ns-install.pact"),
  genesis_file!("pact/genesis/devnet/keysets.yaml"),
  genesis_file!("pact/genesis/devnet/allocations.yaml"),
  genesis_file!("pact/genesis/devnet/grants0.yaml"),
  genesis_file!("pact/genesis/devnet/grantsN.yaml"),
];

/// A genesis transaction: the command its block holds, and its payload.
#[derive(Clone, Debug)]
pub struct GenesisTx {
  pub command: Command,
  pub payload: Payload,
}

/// A genesis transaction as Chainweb's `ea` tool builds it: a request
/// YAML file, relative to the genesis directory, and the chains whose
/// genesis block holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenesisRequest {
  pub file: &'static str,
  pub first: ChainId,
  pub last: ChainId,
}

impl GenesisRequest {
  #[must_use]
  pub fn holds(&self, chain: ChainId) -> bool {
    (self.first..=self.last).contains(&chain)
  }
}

const fn every_chain(file: &'static str) -> GenesisRequest {
  GenesisRequest {
    file,
    first: ChainId(0),
    last: ChainId(19),
  }
}

/// `fastDevelopment0` and `fastDevelopmentN` in `Ea/Genesis.hs`, in `ea`'s
/// order: coin contracts, namespaces, keysets, allocations, grants.
const DEVELOPMENT_REQUESTS: &[GenesisRequest] = &[
  every_chain("pact/coin-contract/v1/load-fungible-asset.yaml"),
  every_chain("pact/coin-contract/v4/load-fungible-xchain-v1.yaml"),
  every_chain("pact/coin-contract/v2/load-fungible-asset-v2.yaml"),
  every_chain("pact/coin-contract/install-coin-contract.yaml"),
  every_chain("pact/gas-payer/load-gas-payer.yaml"),
  every_chain("pact/genesis/ns-v2.yaml"),
  every_chain("pact/genesis/devnet/keysets.yaml"),
  every_chain("pact/genesis/devnet/allocations.yaml"),
  GenesisRequest {
    file: "pact/genesis/devnet/grants0.yaml",
    first: ChainId(0),
    last: ChainId(0),
  },
  GenesisRequest {
    file: "pact/genesis/devnet/grantsN.yaml",
    first: ChainId(1),
    last: ChainId(19),
  },
];

/// Every development genesis transaction, with the chains that hold it,
/// in block order. Built once per process and reused.
///
/// # Errors
///
/// A request file that is missing or does not build.
pub fn development() -> Result<&'static [(GenesisRequest, GenesisTx)], RequestError> {
  static BUILT: OnceLock<Vec<(GenesisRequest, GenesisTx)>> = OnceLock::new();
  if let Some(txs) = BUILT.get() {
    return Ok(txs.as_slice());
  }
  let built: Vec<(GenesisRequest, GenesisTx)> = DEVELOPMENT_REQUESTS
    .iter()
    .map(|request| Ok((*request, build(DEVELOPMENT_FILES, request.file)?)))
    .collect::<Result<_, RequestError>>()?;
  let _ = BUILT.set(built);
  Ok(BUILT.get().map_or(&[], Vec::as_slice))
}

/// The genesis transactions `chain` holds.
pub fn on_chain(transactions: &[(GenesisRequest, GenesisTx)], chain: ChainId) -> impl Iterator<Item = &GenesisTx> {
  transactions
    .iter()
    .filter(move |(request, _)| request.holds(chain))
    .map(|(_, tx)| tx)
}

fn build(files: GenesisFiles, file: &str) -> Result<GenesisTx, RequestError> {
  let yaml = Embedded { files, dir: "" }.read(file)?;
  let embedded = Embedded {
    files,
    dir: file.rsplit_once('/').map_or("", |(dir, _)| dir),
  };
  let request = ApiRequest::from_yaml(&String::from_utf8_lossy(&yaml))?;
  let now = Time::from_posix_micros(0);
  let built = request.legacy_signed_command(&embedded, now)?;
  let meta = Payload::from_json(&built.cmd)?.meta;
  let stamped = ApiRequest {
    public_meta: Some(ApiPublicMeta {
      chain_id: Some(meta.chain_id),
      sender: Some(meta.sender),
      gas_limit: Some(meta.gas_limit),
      gas_price: Some(meta.gas_price),
      ttl: Some(Integer::from(EA_TTL)),
      creation_time: Some(Integer::ZERO),
    }),
    ..request
  };
  let cmd = stamped.legacy_signed_command(&embedded, now)?.cmd;
  let payload = Payload::from_json(&cmd)?;
  let command = Command {
    cmd,
    hash: built.hash,
    sigs: built.sigs,
  };
  Ok(GenesisTx { command, payload })
}

/// A genesis directory held in the binary, read from `dir` within it.
struct Embedded<'a> {
  files: GenesisFiles,
  dir: &'a str,
}

impl RequestFiles for Embedded<'_> {
  fn read(&self, name: &str) -> Result<Vec<u8>, RequestError> {
    let mut path: Vec<&str> = self.dir.split('/').filter(|s| !s.is_empty()).collect();
    for segment in name.split('/') {
      match segment {
        "" | "." => {},
        ".." => {
          path.pop();
        },
        s => path.push(s),
      }
    }
    let path = path.join("/");
    match self.files.iter().find(|(p, _)| *p == path) {
      Some((_, text)) => Ok(text.as_bytes().to_vec()),
      None => Err(RequestError::Io {
        path: PathBuf::from(path),
        error: std::io::ErrorKind::NotFound.into(),
      }),
    }
  }
}

/// A funded development account; its keys are Kadena's published
/// development keys.
#[derive(Clone, Copy, Debug)]
pub struct Account {
  pub name: &'static str,
  pub public_key: &'static str,
  pub secret_key: &'static str,
  pub balance: &'static str,
}

impl Account {
  /// The 32-byte ed25519 secret key of this development account.
  ///
  /// # Panics
  ///
  /// Only if `secret_key` is not 64 hex digits (never for [`ACCOUNTS`]).
  #[must_use]
  pub fn secret_bytes(&self) -> [u8; 32] {
    let Ok(raw) = decode_base16(self.secret_key.as_bytes()) else {
      panic!("development account secret key is not valid hex");
    };
    let Ok(bytes) = raw.try_into() else {
      panic!("development account secret key is not 32 bytes");
    };
    bytes
  }
}

const fn account(
  name: &'static str,
  public_key: &'static str,
  secret_key: &'static str,
  balance: &'static str,
) -> Account {
  Account {
    name,
    public_key,
    secret_key,
    balance,
  }
}

pub const ACCOUNTS: [Account; 10] = [
  account(
    pactbox_chainweb_version::DEV_OPERATOR.account,
    pactbox_chainweb_version::DEV_OPERATOR.public,
    "251a920c403ae8c8f65f59142316af3c82b631fba46ddea92ee8c95035bd2898",
    "100000000.0",
  ),
  account(
    "sender01",
    "6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7",
    "2beae45b29e850e6b1882ae245b0bab7d0689ebdd0cd777d4314d24d7024b4f7",
    "110000000.0",
  ),
  account(
    "sender02",
    "3a9dd532d73dace195dbb64d1dba6572fb783d0fdd324685e32fbda2f89f99a6",
    "9b54e924f7acdb03ad4e471308f9a512dac26a50398b41cab8bfe7a496804dbd",
    "120000000.0",
  ),
  account(
    "sender03",
    "43f2adb1de192000cb3777bacc7f983b6614fd9c1715cd44cd484b6d3a0d34c8",
    "a477c755abcaaac7bc9aadfc616c0cb7a8a9df9e15adc168e39c247c648544ac",
    "130000000.0",
  ),
  account(
    "sender04",
    "2d70aa4f697c3a3b8dd6d97745ac074edcfd0eb65c37774cde25135483bea71e",
    "1685ef1cb774a517fdfd5c08cf1ae898084d8ad39b04717a4b5b27c2a3190a75",
    "140000000.0",
  ),
  account(
    "sender05",
    "f09d8f6394aea425fe6783d88cd81363d8017f16afd3711c575be0f5cd5c9bb9",
    "2505b87dca474955597fed38178df9e66b16b0c8dc140817c0ad75bd14be32d4",
    "150000000.0",
  ),
  account(
    "sender06",
    "5ffc1f7fef7a44738625762f75a4229454951e03f2afc6f81309c0c1bdf9ee6f",
    "c2873d7226845228a6422d15599aa9371a6cd105d29f6157c07d4e9f5b5d7a3c",
    "160000000.0",
  ),
  account(
    "sender07",
    "4c31dc9ee7f24177f78b6f518012a208326e2af1f37bb0a2405b5056d0cad628",
    "f1c1923e49cb23d15fe45bdc3f65d7fc1d031ce50dd81bb5085bdd2c63364d7f",
    "170000000.0",
  ),
  account(
    "sender08",
    "63b2eba4ed70d4612d3e7bc90db2fbf4c76f7b074363e86d73f0bc617f8e8b81",
    "e0018d4e39736c9c22400cdd88ef60f0ca203466bb27b8435a72e0868289690d",
    "180000000.0",
  ),
  account(
    "sender09",
    "c59d9840b0b66090836546b7eb4a73606257527ec8c2b482300fd229264b07e6",
    "adbe3793a0daf70c7e7a5d59349e0f51d928178de55c6328302ef5b628ed448b",
    "190000000.0",
  ),
];
