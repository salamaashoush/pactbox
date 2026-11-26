//! What every chain starts with. Chainweb's development network installs
//! the `ns` module with the `free`, `user`, `kadena` and `util`
//! namespaces, the `coin` contract with its interfaces, and funds the test
//! accounts `sender00` to `sender09`, whose keys are public.

use std::fmt::Write as _;
use std::sync::Arc;

use kda_pact_value::{Field, ModuleName, Object, PactValue, QualifiedName};

use crate::tx::Tx;

/// A genesis transaction and the capabilities Chainweb grants it without
/// a signature (`coin.GENESIS`, `coin.COINBASE`).
#[derive(Clone, Debug)]
pub struct GenesisTx {
  pub tx: Tx,
  pub caps: Vec<QualifiedName>,
}

/// The transactions of every chain's genesis block, in order. They run
/// with no execution flags, the simple namespace policy and no gas.
#[derive(Clone, Debug, Default)]
pub struct Genesis {
  pub transactions: Vec<GenesisTx>,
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
    "sender00",
    "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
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

const NS: &str = include_str!("../genesis/ns.pact");
const FUNGIBLE_V2: &str = include_str!("../genesis/fungible-v2.pact");
const FUNGIBLE_XCHAIN_V1: &str = include_str!("../genesis/fungible-xchain-v1.pact");
const COIN_V5: &str = include_str!("../genesis/coin-v5.pact");
const UTIL_NS: &str = include_str!("../genesis/util-ns.pact");

impl Genesis {
  /// The development genesis; `sender00` administers the namespaces.
  #[must_use]
  pub fn development() -> Self {
    let admin = ACCOUNTS[0].public_key;
    let keysets = |names: &[&str]| keyset_data(names.iter().map(|n| (*n, admin)));
    let mut grants = String::new();
    for a in ACCOUNTS {
      let _ = writeln!(
        grants,
        "(coin.coinbase \"{0}\" (read-keyset \"{0}\") {1})",
        a.name, a.balance
      );
    }
    let grant_data = keyset_data(ACCOUNTS.iter().map(|a| (a.name, a.public_key)));
    let coin = |name: &str| QualifiedName {
      name: name.into(),
      module: ModuleName::new("coin", None),
    };
    let tx = |tx: Tx, caps: Vec<QualifiedName>| GenesisTx { tx, caps };
    Self {
      transactions: vec![
        tx(
          Tx::exec(NS)
            .data(keysets(&["ns-admin-keyset", "ns-operate-keyset", "ns-genesis-keyset"]))
            .signer(admin, Vec::new())
            .nonce("genesis-ns"),
          Vec::new(),
        ),
        tx(
          Tx::exec(format!(
            "{FUNGIBLE_V2}\n{FUNGIBLE_XCHAIN_V1}\n{COIN_V5}\n(create-table coin.coin-table)\n(create-table coin.allocation-table)"
          ))
          .nonce("genesis-coin"),
          Vec::new(),
        ),
        tx(
          Tx::exec(UTIL_NS)
            .data(keysets(&["util-ns-users", "util-ns-admin"]))
            .signer(admin, Vec::new())
            .nonce("genesis-util"),
          Vec::new(),
        ),
        tx(
          Tx::exec(grants)
            .data(grant_data)
            .nonce("genesis-grants"),
          vec![coin("GENESIS"), coin("COINBASE")],
        ),
      ],
    }
  }
}

/// Message data holding a one-key keyset under each name.
fn keyset_data<'a>(keysets: impl Iterator<Item = (&'a str, &'a str)>) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(keysets.map(|(name, key)| {
    (
      Field(name.into()),
      PactValue::List(Arc::new([PactValue::String(key.into())])),
    )
  }))))
}
