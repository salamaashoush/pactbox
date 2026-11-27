//! What a local network installs right after genesis: packages, each a
//! namespace and the transactions that deploy into it. By default that is
//! the prelude, the well-known modules mainnet has beyond Chainweb's
//! genesis (`packages/` at the root of this repository), so code written
//! against mainnet runs locally unchanged.

use std::collections::BTreeSet;
use std::sync::Arc;

use kda_chainweb_version::ChainId;
use kda_pact_api::{Command, PactResult};
use kda_pact_crypto::decode_base16;
use kda_pact_value::{Field, Guard, KeySet, KeySetName, KeySetPredicate, NamespaceName, Object, PactValue, Text};

use crate::genesis::ACCOUNTS;
use crate::network::{Network, NetworkError};
use crate::tx::Tx;

/// A package as a local network installs it.
#[derive(Clone, Debug)]
pub struct LocalPackage {
  /// Defined, if absent, with the development operator's keyset as both
  /// its guards.
  pub namespace: NamespaceName,
  /// Root keysets the package's governance names. Under `RequireKeysetNs`
  /// no transaction can create one, so the network writes each into the
  /// genesis state, held by the operator's key.
  pub root_keysets: Vec<KeySetName>,
  /// Keysets in the namespace the package's code names, defined right
  /// after it, held by the operator's key.
  pub keysets: Vec<KeySetName>,
  /// Sent in order, each as one transaction signed by the operator.
  pub files: Vec<LocalFile>,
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

/// mainnet01's `kip.account-protocols-v1` and the `util` modules, from
/// their stored code; the order is the one their references need.
#[must_use]
pub fn prelude() -> Vec<LocalPackage> {
  vec![
    LocalPackage {
      namespace: NamespaceName(Text::from("kip")),
      root_keysets: Vec::new(),
      keysets: Vec::new(),
      files: vec![prelude_file!("kip", "kip/account-protocols-v1.pact")],
    },
    LocalPackage {
      namespace: NamespaceName(Text::from("util")),
      root_keysets: vec![KeySetName::parse("util-ns-admin").unwrap_or_else(|| unreachable!("a root keyset name"))],
      keysets: Vec::new(),
      files: vec![
        prelude_file!("util", "util/fungible-util.pact"),
        prelude_file!("util", "util/guards.pact"),
        prelude_file!("util", "util/guards1.pact"),
      ],
    },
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
      if defined.insert(package.namespace.clone()) {
        let ns = format!("{:?}", &*package.namespace.0);
        transactions.push((
          format!("namespace {}", package.namespace.0),
          signed(
            Tx::exec(format!(
              "(ns.write-registry {ns} (read-keyset 'operator) true)\n(define-namespace {ns} (read-keyset 'operator) (read-keyset 'operator))"
            ))
            .data(operator_data.clone()),
          ),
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
