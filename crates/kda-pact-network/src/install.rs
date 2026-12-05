//! What a local network installs right after genesis: packages, each a
//! namespace and the transactions that deploy into it. By default that is
//! the prelude, the well-known modules mainnet has beyond Chainweb's
//! genesis (`packages/` at the root of this repository), so code written
//! against mainnet runs locally unchanged.

use std::collections::BTreeSet;
use std::sync::Arc;

use kda_chainweb_version::{ChainId, TESTNET06_FAUCET};
use kda_pact_api::{Command, PactResult};
use kda_pact_crypto::decode_base16;
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::{Field, Guard, KeySet, KeySetName, KeySetPredicate, NamespaceName, Object, PactValue, Text};

use crate::genesis::ACCOUNTS;
use crate::network::{Network, NetworkError};
use crate::tx::{Tx, cap};

/// A package as a local network installs it.
#[derive(Clone, Debug)]
pub struct LocalPackage {
  /// Defined with the development operator's keyset (or [`Self::admin`])
  /// as both its guards when the package defines keysets or sends code
  /// into it. A package of
  /// accounts alone defines nothing: Chainweb's genesis already holds
  /// `user` and `free`, whose admin guard refuses every redefinition.
  pub namespace: NamespaceName,
  /// A keyset outside the namespace whose reference guards it, as
  /// testnet06's bootstrap guards its namespaces with `user.*-admin`
  /// keysets: defined first, held by the operator's key. The namespace is
  /// defined over the operator's keyset and then redefined over the
  /// reference, since `ns.validate` refuses a new namespace whose admin
  /// guard is a keyset reference.
  pub admin: Option<KeySetName>,
  /// Root keysets the package's governance names. Under `RequireKeysetNs`
  /// no transaction can create one, so the network writes each into the
  /// genesis state, held by the operator's key.
  pub root_keysets: Vec<KeySetName>,
  /// Keysets in the namespace the package's code names, defined right
  /// after it, held by the operator's key.
  pub keysets: Vec<KeySetName>,
  /// Sent in order, each as one transaction signed by the operator.
  pub files: Vec<LocalFile>,
  /// Coin the operator transfers after the files, each in a transaction
  /// of its own, to accounts the files open.
  pub transfers: Vec<LocalTransfer>,
  /// Coin accounts the package's code holds, funded as its own network
  /// has them: written into the genesis state, since no transaction can
  /// fund an account without debiting another's.
  pub accounts: Vec<SeededAccount>,
}

/// A transfer from the development operator's account.
#[derive(Clone, Debug)]
pub struct LocalTransfer {
  pub account: String,
  pub amount: Decimal,
}

/// A coin account a local network starts with.
#[derive(Clone, Debug)]
pub struct SeededAccount {
  pub name: String,
  pub guard: Guard,
  pub balance: Decimal,
}

#[derive(Clone, Debug)]
pub struct LocalFile {
  /// Where the code came from, for errors.
  pub name: String,
  pub code: String,
  pub data: PactValue,
}

macro_rules! prelude_file {
  ($namespace:literal, $path:literal) => {
    LocalFile {
      name: concat!("packages/", $path).to_owned(),
      code: concat!(
        "(namespace \"",
        $namespace,
        "\")\n",
        include_str!(concat!("../../../packages/", $path))
      )
      .to_owned(),
      data: PactValue::Object(Arc::new(Object::default())),
    }
  };
}

/// What testnet06's bootstrap sends its faucet (`faucet-funding-amount`).
const FAUCET_FUNDS: i64 = 90_000;

/// testnet06's faucet as its bootstrap installs it: `user.faucet-admin`
/// governing the namespace and the module, the module with its history
/// table and its account opened by `init`, then funded by a transfer.
fn faucet() -> LocalPackage {
  let namespace = TESTNET06_FAUCET.namespace;
  let data = PactValue::Object(Arc::new(Object::from_fields([(
    Field(Text::from("coin-faucet-namespace")),
    PactValue::String(Text::from(namespace)),
  )])));
  LocalPackage {
    namespace: NamespaceName(Text::from(namespace)),
    admin: Some(KeySetName::parse("user.faucet-admin").unwrap_or_else(|| unreachable!("a keyset name"))),
    root_keysets: Vec::new(),
    keysets: Vec::new(),
    files: vec![LocalFile {
      name: "packages/faucet/coin-faucet-v1.pact".to_owned(),
      code: format!(
        "(namespace \"{namespace}\")\n{}\n(create-table history-table)\n(init)",
        include_str!("../../../packages/faucet/coin-faucet-v1.pact")
      ),
      data,
    }],
    transfers: vec![LocalTransfer {
      account: TESTNET06_FAUCET.account.to_owned(),
      amount: Decimal::from_integer(Integer::from(FAUCET_FUNDS)),
    }],
    accounts: Vec::new(),
  }
}

/// mainnet01's `kip.account-protocols-v1` and the `util` modules, from
/// their stored code; the order is the one their references need. Then
/// testnet06's coin faucet, so funding an account works locally as it
/// does there.
#[must_use]
pub fn prelude() -> Vec<LocalPackage> {
  vec![
    LocalPackage {
      namespace: NamespaceName(Text::from("kip")),
      admin: None,
      root_keysets: Vec::new(),
      keysets: Vec::new(),
      files: vec![prelude_file!("kip", "kip/account-protocols-v1.pact")],
      transfers: Vec::new(),
      accounts: Vec::new(),
    },
    LocalPackage {
      namespace: NamespaceName(Text::from("util")),
      admin: None,
      root_keysets: vec![KeySetName::parse("util-ns-admin").unwrap_or_else(|| unreachable!("a root keyset name"))],
      keysets: Vec::new(),
      files: vec![
        prelude_file!("util", "util/fungible-util.pact"),
        prelude_file!("util", "util/guards.pact"),
        prelude_file!("util", "util/guards1.pact"),
      ],
      transfers: Vec::new(),
      accounts: Vec::new(),
    },
    faucet(),
  ]
}

/// The development genesis's namespace operator: `ns-v2.yaml` gives
/// `ns-operate-keyset` the key of `sender00`.
fn operator() -> (&'static str, &'static str, [u8; 32]) {
  let account = &ACCOUNTS[0];
  let secret = decode_base16(account.secret_key.as_bytes())
    .ok()
    .and_then(|b| <[u8; 32]>::try_from(b).ok())
    .unwrap_or_else(|| unreachable!("the genesis secret keys are 32 bytes of hex"));
  (account.name, account.public_key, secret)
}

/// The operator's single-key keyset.
pub(crate) fn operator_keyset() -> KeySet {
  KeySet {
    keys: BTreeSet::from([Text::from(operator().1)]),
    predicate: KeySetPredicate::KeysAll,
  }
}

impl Network {
  /// Sends every package's transactions to every chain, defining each
  /// namespace first, and seals them in one block.
  pub(crate) fn install(&mut self, packages: &[LocalPackage]) -> Result<(), NetworkError> {
    let (sender, public, secret) = operator();
    let signed = |tx: Tx| tx.sender(sender).signed_by(public, secret, Vec::new());
    let keyset = PactValue::Guard(Arc::new(Guard::KeySet(operator_keyset())));
    let operator_data = PactValue::Object(Arc::new(Object::from_fields([(Field(Text::from("operator")), keyset)])));
    let mut defined = BTreeSet::new();
    let mut transactions = Vec::new();
    for package in packages {
      let installs = !package.keysets.is_empty() || !package.files.is_empty();
      if installs && defined.insert(package.namespace.clone()) {
        let ns = format!("{:?}", &*package.namespace.0);
        let registered = format!(
          "(ns.write-registry {ns} (read-keyset 'operator) true)\n(define-namespace {ns} (read-keyset 'operator) (read-keyset 'operator))"
        );
        let code = match &package.admin {
          None => registered,
          Some(admin) => {
            let name = format!("{:?}", admin.to_string());
            let home = admin.namespace.as_ref().map_or("", |n| &*n.0);
            format!(
              "(namespace {home:?})\n(define-keyset {name} (read-keyset 'operator))\n(namespace \"\")\n{registered}\n(define-namespace {ns} (keyset-ref-guard {name}) (keyset-ref-guard {name}))"
            )
          },
        };
        transactions.push((
          format!("namespace {}", package.namespace.0),
          signed(Tx::exec(code).data(operator_data.clone())),
        ));
      }
      for keyset in &package.keysets {
        transactions.push((
          format!("keyset {keyset}"),
          signed(
            Tx::exec(format!(
              "(namespace {:?})\n(define-keyset {:?} (read-keyset 'operator))",
              &*package.namespace.0,
              keyset.to_string()
            ))
            .data(operator_data.clone()),
          ),
        ));
      }
      for file in &package.files {
        transactions.push((
          file.name.clone(),
          signed(Tx::exec(file.code.clone()).data(file.data.clone())),
        ));
      }
      for t in &package.transfers {
        let amount = PactValue::Decimal(t.amount.clone());
        let text = |s: &str| PactValue::String(Text::from(s));
        let caps = [
          cap("coin.GAS", Vec::new()),
          cap("coin.TRANSFER", vec![text(sender), text(&t.account), amount.clone()]),
        ]
        .into_iter()
        .map(|c| c.unwrap_or_else(|| unreachable!("qualified names")))
        .collect();
        transactions.push((
          format!("transfer to {}", t.account),
          Tx::exec(format!(
            "(coin.transfer {sender:?} {:?} {})",
            t.account,
            t.amount.to_pact_string()
          ))
          .sender(sender)
          .signed_by(public, secret, caps),
        ));
      }
    }
    let chains: Vec<ChainId> = self.chains().iter().map(crate::chain::Chain::id).collect();
    for cid in chains {
      let commands = transactions
        .iter()
        .map(|(_, tx)| self.command(cid, tx))
        .collect::<Result<Vec<Command>, _>>()?;
      self.submit_batch(cid, &commands)?;
      let chain = self.chain(cid).ok_or(NetworkError::UnknownChain(cid))?;
      for ((name, _), command) in transactions.iter().zip(&commands) {
        let failure = match chain.pending().find(|r| r.req_key.hash() == Some(command.hash)) {
          Some(r) => match &r.result {
            PactResult::Success(_) => None,
            PactResult::Failure(e) => Some(e.message.clone()),
          },
          None => Some("left out of the block".to_owned()),
        };
        if let Some(error) = failure {
          return Err(NetworkError::Install {
            chain: cid,
            file: name.clone(),
            error,
          });
        }
      }
    }
    self.mine()
  }
}
