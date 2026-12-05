//! Building commands for a chain of a local network.

use kda_pact_api::{
  Command, ContMsg, ExecMsg, PactRpc, Payload, PublicMeta, Scheme, SigCapability, Signer, UserSig, Verifier,
};
use kda_pact_crypto::{SlhDsaKeypair, ed25519_sign, encode_base16, encode_base64url};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::{DefPactId, PactValue, QualifiedName};

use kda_chainweb_version::ChainId;

/// The secret a signer signs a built command with.
#[derive(Clone, Debug)]
enum Secret {
  Ed25519([u8; 32]),
  SlhDsa(SlhDsaKeypair),
}

/// A command before it is addressed to a chain and hashed. Unless given,
/// the sender is empty, the gas limit is 150,000 at 0.00000001 a unit,
/// the TTL is eight hours, and the network supplies a fresh nonce and a
/// creation time of the block being built.
#[derive(Clone, Debug)]
pub struct Tx {
  rpc: PactRpc,
  signers: Vec<(Signer, Option<Secret>)>,
  verifiers: Option<Vec<Verifier>>,
  sender: String,
  gas_limit: u64,
  gas_price: Decimal,
  ttl: i64,
  nonce: Option<String>,
}

impl Tx {
  fn new(rpc: PactRpc) -> Self {
    Self {
      rpc,
      signers: Vec::new(),
      verifiers: None,
      sender: String::new(),
      gas_limit: 150_000,
      gas_price: Decimal::new(8, Integer::from(1)),
      ttl: 28_800,
      nonce: None,
    }
  }

  #[must_use]
  pub fn exec(code: impl Into<String>) -> Self {
    Self::new(PactRpc::Exec(ExecMsg {
      code: code.into(),
      data: empty_object(),
    }))
  }

  /// Step `step` of the defpact `pact_id`.
  #[must_use]
  pub fn cont(pact_id: DefPactId, step: i64) -> Self {
    Self::new(PactRpc::Continuation(ContMsg {
      pact_id,
      step,
      rollback: false,
      data: empty_object(),
      proof: None,
    }))
  }

  /// The message data `read-msg` reads.
  #[must_use]
  pub fn data(mut self, data: PactValue) -> Self {
    match &mut self.rpc {
      PactRpc::Exec(e) => e.data = data,
      PactRpc::Continuation(c) => c.data = data,
    }
    self
  }

  #[must_use]
  pub fn rollback(mut self) -> Self {
    if let PactRpc::Continuation(c) = &mut self.rpc {
      c.rollback = true;
    }
    self
  }

  /// A continuation's SPV proof, as `/spv` returns it.
  #[must_use]
  pub fn proof(mut self, proof: impl Into<String>) -> Self {
    if let PactRpc::Continuation(c) = &mut self.rpc {
      c.proof = Some(proof.into());
    }
    self
  }

  /// A signer, scoped to `caps` unless empty. The network does not check
  /// signatures of commands it is sent as `Tx`.
  #[must_use]
  pub fn signer(mut self, public_key: impl Into<String>, caps: Vec<SigCapability>) -> Self {
    self.signers.push((ed25519_signer(public_key.into(), caps), None));
    self
  }

  /// A signer that also signs the command when it is built with
  /// [`Tx::command`], with the ed25519 secret key `secret`.
  #[must_use]
  pub fn signed_by(mut self, public_key: impl Into<String>, secret: [u8; 32], caps: Vec<SigCapability>) -> Self {
    self
      .signers
      .push((ed25519_signer(public_key.into(), caps), Some(Secret::Ed25519(secret))));
    self
  }

  /// A signer that signs the command when it is built with
  /// [`Tx::command`] with an SLH-DSA key, deterministically, under its
  /// scheme: Chainweb's KIP-0041 signature over the command's hash.
  #[must_use]
  pub fn signed_by_slh_dsa(mut self, key: &SlhDsaKeypair, caps: Vec<SigCapability>) -> Self {
    let signer = Signer {
      scheme: Some(Scheme::SlhDsa(key.scheme())),
      pub_key: key.public_key_hex(),
      address: None,
      clist: caps,
    };
    self.signers.push((signer, Some(Secret::SlhDsa(key.clone()))));
    self
  }

  #[must_use]
  pub fn verifiers(mut self, verifiers: Vec<Verifier>) -> Self {
    self.verifiers = Some(verifiers);
    self
  }

  #[must_use]
  pub fn sender(mut self, sender: impl Into<String>) -> Self {
    self.sender = sender.into();
    self
  }

  #[must_use]
  pub fn gas_limit(mut self, gas_limit: u64) -> Self {
    self.gas_limit = gas_limit;
    self
  }

  #[must_use]
  pub fn gas_price(mut self, gas_price: Decimal) -> Self {
    self.gas_price = gas_price;
    self
  }

  #[must_use]
  pub fn ttl(mut self, seconds: i64) -> Self {
    self.ttl = seconds;
    self
  }

  #[must_use]
  pub fn nonce(mut self, nonce: impl Into<String>) -> Self {
    self.nonce = Some(nonce.into());
    self
  }

  pub(crate) fn has_nonce(&self) -> bool {
    self.nonce.is_some()
  }

  /// The payload for `chain` of the network `network_id`, created at
  /// `creation_time` (POSIX seconds), with `nonce` unless one was given.
  #[must_use]
  pub fn payload(&self, network_id: &str, chain: ChainId, creation_time: i64, nonce: &str) -> Payload {
    Payload {
      rpc: self.rpc.clone(),
      nonce: self.nonce.clone().unwrap_or_else(|| nonce.to_owned()),
      meta: PublicMeta {
        chain_id: chain.to_string(),
        sender: self.sender.clone(),
        gas_limit: self.gas_limit,
        gas_price: self.gas_price.clone(),
        ttl: Integer::from(self.ttl),
        creation_time: Integer::from(creation_time),
      },
      signers: self.signers.iter().map(|(s, _)| s.clone()).collect(),
      verifiers: self.verifiers.clone(),
      network_id: Some(network_id.to_owned()),
    }
  }

  /// The command for `payload`, signed by each signer given a secret key;
  /// the others' signatures are left out, so such a command only runs
  /// unchecked.
  #[must_use]
  pub fn command(&self, payload: &Payload) -> Command {
    let mut command = Command::new(payload.to_json(), Vec::new());
    command.sigs = self
      .signers
      .iter()
      .filter_map(|(_, secret)| secret.as_ref())
      .map(|secret| match secret {
        Secret::Ed25519(secret) => UserSig::Ed25519(encode_base16(&ed25519_sign(secret, command.hash.as_bytes()))),
        Secret::SlhDsa(key) => UserSig::SlhDsa(encode_base64url(&key.sign_chainweb_deterministic(&command.hash))),
      })
      .collect();
    command
  }
}

fn ed25519_signer(pub_key: String, clist: Vec<SigCapability>) -> Signer {
  Signer {
    scheme: None,
    pub_key,
    address: None,
    clist,
  }
}

fn empty_object() -> PactValue {
  PactValue::Object(std::sync::Arc::default())
}

/// A capability a signature is scoped to; `None` unless `name` is
/// `module.NAME` or `ns.module.NAME`.
#[must_use]
pub fn cap(name: &str, args: Vec<PactValue>) -> Option<SigCapability> {
  Some(SigCapability {
    name: QualifiedName::parse(name)?,
    args,
  })
}
