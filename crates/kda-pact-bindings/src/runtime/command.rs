//! Commands: built from a spec or a generated module's descriptor, signed,
//! checked, carried through quicksign and offline signature data, and
//! read back for approval dialogs and typed results.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_chainweb_sync::PollSchedule;
use kda_chainweb_version::service_api;
use kda_pact_api::{
  Command, ContMsg, Described, DescribedNamespace, ExecMsg, KeyFile, ModuleDescriptor, PactRpc, Payload, PublicMeta,
  QuicksignDialect, QuicksignError, QuicksignOutcome, Scheme, SigCapability, SigData, Signer, UserSig, Verifier,
  fresh_nonce,
};
use kda_pact_crypto::{PactHash, decode_base16, ed25519_public_key, encode_base16, generate_ed25519_keypair};
use kda_pact_num::Integer;
use kda_pact_value::json::Json;
use kda_pact_value::{DefPactId, Field, ModuleName, Object, PactValue, QualifiedName, Text, Type};

use crate::js::{BindingError, ErrorTag, Js, Result};
use crate::values::{decimal, from_js, time_from_iso, to_js, untyped};

/// Chainweb's longest TTL, two days.
const MAX_TTL: u64 = 172_800;
const DEFAULT_TTL: u64 = 900;
const DEFAULT_GAS_LIMIT: u64 = 2_500;
const DEFAULT_GAS_PRICE: &str = "0.00000001";

/// # Errors
///
/// A spec that describes no command, or a value that is not of its type: a `ValueError` naming the field.
pub fn build_command(spec: &Js, now_ms: &Js) -> Result<Js> {
  let now_ms = now_ms.whole("nowMs")?.unwrap_or(0);
  let network_id = spec.get("networkId").text("spec.networkId")?.to_owned();
  let bindings = spec.get("bindings").strings("spec.bindings")?;
  let mut data: Vec<(Field, PactValue)> = Vec::new();
  for (k, v) in fields(spec.get("data"), "spec.data")? {
    data.push((
      Field(Text::from(k.as_str())),
      untyped(v, &format!("spec.data.{k}"), &bindings)?,
    ));
  }
  let rpc = rpc(spec, &bindings, data)?;
  let signers = spec
    .get("signers")
    .items("spec.signers")?
    .iter()
    .enumerate()
    .map(|(i, s)| signer(s, &bindings, &format!("spec.signers.{i}")))
    .collect::<Result<Vec<_>>>()?;
  let verifiers = match spec.get("verifiers") {
    v if v.is_nullish() => None,
    v => Some(
      v.items("spec.verifiers")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
          let path = format!("spec.verifiers.{i}");
          Ok(Verifier {
            name: v.get("name").text(&format!("{path}.name"))?.to_owned(),
            proof: untyped(v.get("proof"), &format!("{path}.proof"), &bindings)?,
            clist: capabilities(v.get("caps"), &bindings, &format!("{path}.caps"))?,
          })
        })
        .collect::<Result<Vec<_>>>()?,
    ),
  };
  let meta = spec.get("meta");
  let creation = meta
    .get("creationTime")
    .whole("spec.meta.creationTime")?
    .unwrap_or(now_ms / 1000);
  let ttl = meta.get("ttl").whole("spec.meta.ttl")?.unwrap_or(DEFAULT_TTL);
  if ttl > MAX_TTL {
    return Err(BindingError::value(format!("spec.meta.ttl: at most {MAX_TTL} seconds")));
  }
  let gas_price = decimal(
    meta
      .optional_text("gasPrice", "spec.meta")?
      .unwrap_or(DEFAULT_GAS_PRICE),
    "spec.meta.gasPrice",
  )?;
  let payload = Payload {
    rpc,
    nonce: match spec.optional_text("nonce", "spec")? {
      Some(n) => n.to_owned(),
      None => fresh_nonce(creation).map_err(BindingError::value)?,
    },
    meta: PublicMeta {
      chain_id: meta.get("chainId").text("spec.meta.chainId")?.to_owned(),
      sender: meta
        .optional_text("sender", "spec.meta")?
        .unwrap_or_default()
        .to_owned(),
      gas_limit: meta
        .get("gasLimit")
        .whole("spec.meta.gasLimit")?
        .unwrap_or(DEFAULT_GAS_LIMIT),
      gas_price,
      ttl: integer(ttl)?,
      creation_time: integer(creation)?,
    },
    signers,
    verifiers,
    network_id: Some(network_id),
  };
  let cmd = payload
    .to_client_json()
    .map_err(|e| BindingError::value(e.to_string()))?;
  Ok(command_js(&SigData::unsigned(cmd).map_err(BindingError::value)?))
}

/// The exec or continuation a spec describes, with its message data and
/// a generated call's arguments beside it.
fn rpc(spec: &Js, bindings: &BTreeMap<String, String>, mut data: Vec<(Field, PactValue)>) -> Result<PactRpc> {
  Ok(match (spec.get("code"), spec.get("call"), spec.get("cont")) {
    (Js::String(code), Js::Undefined, Js::Undefined) => PactRpc::Exec(ExecMsg {
      code: code.clone(),
      data: object(data),
    }),
    (Js::Undefined, call @ Js::Object(_), Js::Undefined) => {
      let (descriptor, pact_name, kind) = member(call, "spec.call")?;
      let described = described(&descriptor, kind, &pact_name)?;
      let args = call
        .get("args")
        .items("spec.call.args")?
        .iter()
        .enumerate()
        .map(|(i, a)| {
          from_js(
            a,
            described.params.get(i).and_then(Option::as_ref),
            &format!("spec.call.args.{i}"),
            bindings,
          )
        })
        .collect::<Result<Vec<_>>>()?;
      let at = at(call.get("at"), bindings)?;
      let made = descriptor
        .call(&pact_name, &args, bindings, at.as_ref())
        .map_err(|e| BindingError::value(e.to_string()))?;
      for (k, v) in made.data {
        let key = Field(k.clone());
        if data.iter().any(|(f, _)| *f == key) {
          return Err(BindingError::value(format!(
            "spec.data.{k}: a generated call's arguments use this key"
          )));
        }
        data.push((key, v));
      }
      PactRpc::Exec(ExecMsg {
        code: made.code,
        data: object(data),
      })
    },
    (Js::Undefined, Js::Undefined, cont @ Js::Object(_)) => PactRpc::Continuation(ContMsg {
      pact_id: DefPactId(Text::from(cont.get("pactId").text("spec.cont.pactId")?)),
      step: i64::try_from(cont.get("step").whole("spec.cont.step")?.unwrap_or(0))
        .map_err(|_| BindingError::value("spec.cont.step: too large"))?,
      rollback: matches!(cont.get("rollback"), Js::Bool(true)),
      data: object(data),
      proof: cont.optional_text("proof", "spec.cont")?.map(str::to_owned),
    }),
    _ => return Err(BindingError::value("spec: exactly one of code, call or cont")),
  })
}

fn integer(n: u64) -> Result<Integer> {
  i64::try_from(n)
    .map(Integer::from)
    .map_err(|_| BindingError::value(format!("{n} is too large")))
}

fn object(fields: Vec<(Field, PactValue)>) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(fields)))
}

fn fields<'a>(value: &'a Js, path: &str) -> Result<&'a [(String, Js)]> {
  match value {
    Js::Object(f) => Ok(f),
    v if v.is_nullish() => Ok(&[]),
    _ => Err(BindingError::value(format!("{path}: expected an object"))),
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
  Function,
  Pact,
  Capability,
}

/// A generated member's descriptor, its Pact name and its kind, from
/// `{descriptor, kind, member}` (`member` being the generated name).
fn member(value: &Js, path: &str) -> Result<(ModuleDescriptor, Text, Kind)> {
  let descriptor = ModuleDescriptor::parse(value.get("descriptor").text(&format!("{path}.descriptor"))?)
    .map_err(|e| BindingError::value(format!("{path}.descriptor: {e}")))?;
  let kind = match value.get("kind").as_str() {
    None | Some("function") => Kind::Function,
    Some("pact") => Kind::Pact,
    Some("capability") => Kind::Capability,
    Some(other) => {
      return Err(BindingError::value(format!(
        "{path}.kind: {other:?} is not function, pact or capability"
      )));
    },
  };
  let js = value.get("member").text(&format!("{path}.member"))?;
  let members = match kind {
    Kind::Function => &descriptor.functions,
    Kind::Pact => &descriptor.pacts,
    Kind::Capability => &descriptor.capabilities,
  };
  let name = ModuleDescriptor::pact_name(members, js)
    .cloned()
    .ok_or_else(|| BindingError::value(format!("{path}: {} has no {js}", descriptor.name)))?;
  Ok((descriptor, name, kind))
}

fn described<'d>(descriptor: &'d ModuleDescriptor, kind: Kind, name: &str) -> Result<&'d Described> {
  let members = match kind {
    Kind::Function => &descriptor.functions,
    Kind::Pact => &descriptor.pacts,
    Kind::Capability => &descriptor.capabilities,
  };
  members
    .get(name)
    .ok_or_else(|| BindingError::value(format!("{} has no {name}", descriptor.name)))
}

/// The module a reference names, for an interface's members.
fn at(value: &Js, bindings: &BTreeMap<String, String>) -> Result<Option<ModuleName>> {
  if value.is_nullish() {
    return Ok(None);
  }
  match &untyped(value, "at", bindings)? {
    PactValue::ModRef(m) => Ok(Some(m.module.clone())),
    _ => Err(BindingError::value("at: expected a module reference")),
  }
}

fn signer(value: &Js, bindings: &BTreeMap<String, String>, path: &str) -> Result<Signer> {
  let scheme = match value.optional_text("scheme", path)? {
    None => None,
    Some("ED25519") => Some(Scheme::Ed25519),
    Some("WebAuthn") => Some(Scheme::WebAuthn),
    Some(other) => {
      return Err(BindingError::value(format!(
        "{path}.scheme: {other:?} is not ED25519 or WebAuthn"
      )));
    },
  };
  Ok(Signer {
    scheme,
    pub_key: value.get("publicKey").text(&format!("{path}.publicKey"))?.to_owned(),
    address: value.optional_text("address", path)?.map(str::to_owned),
    clist: capabilities(value.get("caps"), bindings, &format!("{path}.caps"))?,
  })
}

/// Capabilities, each `{name, args}` with a qualified name and untyped
/// arguments, or a generated one, `{descriptor, member, args, at?}`, whose
/// arguments are read by its parameters' types and whose module is named
/// as the network binds it.
fn capabilities(value: &Js, bindings: &BTreeMap<String, String>, path: &str) -> Result<Vec<SigCapability>> {
  value
    .items(path)?
    .iter()
    .enumerate()
    .map(|(i, c)| {
      let path = format!("{path}.{i}");
      let args = c.get("args").items(&format!("{path}.args"))?;
      if c.get("descriptor").is_nullish() {
        let name = c.get("name").text(&format!("{path}.name"))?;
        return Ok(SigCapability {
          name: QualifiedName::parse(name)
            .ok_or_else(|| BindingError::value(format!("{path}.name: {name:?} is not module.CAPABILITY")))?,
          args: args
            .iter()
            .enumerate()
            .map(|(j, a)| untyped(a, &format!("{path}.args.{j}"), bindings))
            .collect::<Result<_>>()?,
        });
      }
      let mut generated = c.clone();
      if let Js::Object(f) = &mut generated {
        f.push(("kind".to_owned(), Js::string("capability")));
      }
      let (descriptor, name, _) = member(&generated, &path)?;
      let params = &described(&descriptor, Kind::Capability, &name)?.params;
      let args = args
        .iter()
        .enumerate()
        .map(|(j, a)| {
          from_js(
            a,
            params.get(j).and_then(Option::as_ref),
            &format!("{path}.args.{j}"),
            bindings,
          )
        })
        .collect::<Result<Vec<_>>>()?;
      descriptor
        .capability(&name, args, bindings, at(c.get("at"), bindings)?.as_ref())
        .map_err(|e| BindingError::value(e.to_string()))
    })
    .collect()
}

/// `{cmd, hash, sigs: [{pubKey, sig}]}`.
pub(crate) fn command_js(data: &SigData) -> Js {
  Js::object([
    ("cmd", Js::optional_string(data.cmd.clone())),
    ("hash", Js::String(data.hash.to_text())),
    (
      "sigs",
      Js::Array(
        data
          .sigs
          .iter()
          .map(|(k, s)| {
            Js::object([
              ("pubKey", Js::string(k.clone())),
              ("sig", Js::optional_string(s.clone())),
            ])
          })
          .collect(),
      ),
    ),
  ])
}

/// The command `data` describes, each signer that has not signed given a
/// placeholder of an Ed25519 signature's size: `/local` charges gas for
/// the signatures' bytes, so a preflight that checks none estimates the
/// signed command's gas this way.
pub(crate) fn estimating_command(data: &SigData) -> Command {
  Command {
    cmd: data.cmd.clone().unwrap_or_default(),
    hash: data.hash,
    sigs: data
      .sigs
      .iter()
      .map(|(_, s)| {
        s.as_deref()
          .map_or_else(|| UserSig::Ed25519("0".repeat(128)), UserSig::parse)
      })
      .collect(),
  }
}

/// A command from JavaScript: its text read again, its hash computed from
/// it (a different `hash` is refused), and every signature it carries
/// verified.
pub(crate) fn read_command(value: &Js, path: &str) -> Result<SigData> {
  let cmd = value.get("cmd").text(&format!("{path}.cmd"))?;
  let mut data = SigData::unsigned(cmd.to_owned()).map_err(|e| BindingError::value(format!("{path}.cmd: {e}")))?;
  if let Js::String(h) = value.get("hash")
    && *h != data.hash.to_text()
  {
    return Err(BindingError::value(format!("{path}.hash: not the hash of its cmd")));
  }
  add(&mut data, value.get("sigs"), &format!("{path}.sigs"))?;
  Ok(data)
}

fn add(data: &mut SigData, sigs: &Js, path: &str) -> Result<()> {
  for (i, s) in sigs.items(path)?.iter().enumerate() {
    let sig_val = s.get("sig");
    if sig_val.is_nullish() {
      continue;
    }
    let sig = sig_val.text(&format!("{path}.{i}.sig"))?;
    let key = s.get("pubKey").text(&format!("{path}.{i}.pubKey"))?;
    data
      .add_signature(key, sig)
      .map_err(|e| BindingError::new(ErrorTag::SignatureError, e).with("publicKey", Js::string(key)))?;
  }
  Ok(())
}

/// # Errors
///
/// A signature that does not verify against its signer: a `SignatureError` naming the key.
pub fn add_signatures(command: &Js, sigs: &Js) -> Result<Js> {
  let mut data = read_command(command, "command")?;
  add(&mut data, sigs, "sigs")?;
  Ok(command_js(&data))
}

/// # Errors
///
/// A secret that is not 32 bytes of hex, or whose key signs for no signer of the command.
pub fn sign_with_key(command: &Js, secret: &Js) -> Result<Js> {
  let secret = secret_key(secret.text("secret")?)?;
  let key = KeyFile {
    public: ed25519_public_key(&secret),
    secret,
  };
  let mut data = read_command(command, "command")?;
  if !data.sigs.iter().any(|(k, _)| *k == key.public_hex()) {
    return Err(BindingError::new(
      ErrorTag::SignatureError,
      format!("{} is not a signer of this command", key.public_hex()),
    ));
  }
  data.add_sig(&key);
  Ok(command_js(&data))
}

/// # Errors
///
/// A command whose text, hash or signatures do not hold.
pub fn is_signed(command: &Js) -> Result<Js> {
  Ok(Js::Bool(read_command(command, "command")?.is_signed()))
}

fn commands(value: &Js) -> Result<Vec<SigData>> {
  value
    .items("commands")?
    .iter()
    .enumerate()
    .map(|(i, c)| read_command(c, &format!("commands.{i}")))
    .collect()
}

/// # Errors
///
/// A command whose text, hash or signatures do not hold, or an unknown dialect.
pub fn quicksign_request(commands_js: &Js, dialect: &Js) -> Result<Js> {
  let dialect = match dialect.as_str() {
    None | Some("kip15") => QuicksignDialect::Kip15,
    Some("chainweaver") => QuicksignDialect::Chainweaver,
    Some(other) => {
      return Err(BindingError::value(format!(
        "dialect: {other:?} is not kip15 or chainweaver"
      )));
    },
  };
  let text = kda_pact_api::quicksign_request(&commands(commands_js)?, dialect).map_err(BindingError::value)?;
  Ok(Js::from_plain_json(&Json::parse(&text).unwrap_or(Json::Null)))
}

/// # Errors
///
/// The wallet's refusal or an answer for something else (`WalletError`), or a signature that does not verify (`SignatureError`).
pub fn quicksign_response(commands_js: &Js, response: &Js) -> Result<Js> {
  let asked = commands(commands_js)?;
  let outcomes = kda_pact_api::quicksign_response(&asked, response.text("response")?).map_err(|e| {
    let tag = match e {
      QuicksignError::Signature(_) => ErrorTag::SignatureError,
      _ => ErrorTag::WalletError,
    };
    BindingError::new(tag, e.to_string())
  })?;
  Ok(Js::Array(
    outcomes
      .iter()
      .map(|o| match o {
        QuicksignOutcome::Signed(d) => Js::object([("status", Js::string("signed")), ("command", command_js(d))]),
        QuicksignOutcome::Failure(m) => {
          Js::object([("status", Js::string("failure")), ("message", Js::string(m.clone()))])
        },
        QuicksignOutcome::NoSig => Js::object([("status", Js::string("noSig"))]),
      })
      .collect(),
  ))
}

/// # Errors
///
/// A command whose text, hash or signatures do not hold.
pub fn sig_data(command: &Js) -> Result<Js> {
  Ok(Js::String(read_command(command, "command")?.to_yaml()))
}

/// # Errors
///
/// YAML that is not signature data with its payload, or a signature that does not verify.
pub fn read_sig_data(yaml: &Js) -> Result<Js> {
  let data = SigData::from_yaml(yaml.text("yaml")?).map_err(BindingError::value)?;
  from_sig_data(&data)
}

/// Signature data as a command, each signature verified.
fn from_sig_data(data: &SigData) -> Result<Js> {
  let cmd = data
    .cmd
    .clone()
    .ok_or_else(|| BindingError::value("signature data without its payload"))?;
  let mut command = SigData::unsigned(cmd).map_err(BindingError::value)?;
  if command.hash != data.hash {
    return Err(BindingError::value("signature data whose hash is not its payload's"));
  }
  for (k, s) in &data.sigs {
    if let Some(s) = s {
      command
        .add_signature(k, s)
        .map_err(|e| BindingError::new(ErrorTag::SignatureError, e).with("publicKey", Js::string(k.clone())))?;
    }
  }
  Ok(command_js(&command))
}

/// # Errors
///
/// Copies of different commands, or a signature that does not verify.
pub fn combine_sigs(yamls: &Js) -> Result<Js> {
  let datas = yamls
    .items("yamls")?
    .iter()
    .enumerate()
    .map(|(i, y)| SigData::from_yaml(y.text(&format!("yamls.{i}"))?).map_err(BindingError::value))
    .collect::<Result<Vec<_>>>()?;
  let first = datas
    .iter()
    .find(|d| d.cmd.is_some())
    .ok_or_else(|| BindingError::value("no copy carries the payload"))?;
  let mut command = read_command(&from_sig_data(first)?, "yamls")?;
  for d in &datas {
    if d.hash != command.hash {
      return Err(BindingError::value("copies of different commands"));
    }
    for (k, s) in &d.sigs {
      if let Some(s) = s {
        command
          .add_signature(k, s)
          .map_err(|e| BindingError::new(ErrorTag::SignatureError, e).with("publicKey", Js::string(k.clone())))?;
      }
    }
  }
  Ok(command_js(&command))
}

/// # Errors
///
/// Text that is not a payload.
pub fn decode_payload(cmd: &Js) -> Result<Js> {
  let payload = Payload::from_json(cmd.text("cmd")?).map_err(|e| BindingError::value(e.to_string()))?;
  let caps = |clist: &[SigCapability]| {
    Js::Array(
      clist
        .iter()
        .map(|c| {
          Js::object([
            ("name", Js::String(c.name.to_string())),
            ("args", Js::Array(c.args.iter().map(|a| to_js(a, None)).collect())),
          ])
        })
        .collect(),
    )
  };
  let rpc = match &payload.rpc {
    PactRpc::Exec(e) => Js::object([("code", Js::string(e.code.clone())), ("data", to_js(&e.data, None))]),
    PactRpc::Continuation(c) => Js::object([
      ("pactId", Js::String(c.pact_id.0.to_string())),
      ("step", Js::count(u64::try_from(c.step).unwrap_or(0))),
      ("rollback", Js::Bool(c.rollback)),
      ("proof", Js::optional_string(c.proof.clone())),
      ("data", to_js(&c.data, None)),
    ]),
  };
  let m = &payload.meta;
  Ok(Js::object([
    ("networkId", Js::optional_string(payload.network_id.clone())),
    ("chainId", Js::string(m.chain_id.clone())),
    ("sender", Js::string(m.sender.clone())),
    ("gasLimit", Js::count(m.gas_limit)),
    ("gasPrice", Js::String(m.gas_price.to_pact_string())),
    ("ttl", Js::BigInt(m.ttl.clone())),
    ("creationTime", Js::BigInt(m.creation_time.clone())),
    ("nonce", Js::string(payload.nonce.clone())),
    (
      match payload.rpc {
        PactRpc::Exec(_) => "exec",
        PactRpc::Continuation(_) => "cont",
      },
      rpc,
    ),
    (
      "signers",
      Js::Array(
        payload
          .signers
          .iter()
          .map(|s| {
            Js::object([
              ("publicKey", Js::string(s.pub_key.clone())),
              ("scheme", Js::string(s.scheme.unwrap_or(Scheme::Ed25519).name())),
              ("address", Js::optional_string(s.address.clone())),
              ("caps", caps(&s.clist)),
            ])
          })
          .collect(),
      ),
    ),
    (
      "verifiers",
      Js::Array(
        payload
          .verifiers
          .iter()
          .flatten()
          .map(|v| {
            Js::object([
              ("name", Js::string(v.name.clone())),
              ("proof", to_js(&v.proof, None)),
              ("caps", caps(&v.clist)),
            ])
          })
          .collect(),
      ),
    ),
  ]))
}

/// # Errors
///
/// A descriptor without the member, or a value that is not a Pact value.
pub fn retype(value: &Js, descriptor: &Js, member_ref: &Js) -> Result<Js> {
  let mut reference = member_ref.clone();
  if let Js::Object(f) = &mut reference {
    f.push(("descriptor".to_owned(), descriptor.clone()));
  }
  let (descriptor, name, kind) = member(&reference, "member")?;
  let result: Option<&Type> = described(&descriptor, kind, &name)?.result.as_ref();
  Ok(to_js(&untyped(value, "value", &BTreeMap::new())?, result))
}

/// # Errors
///
/// A descriptor without the capability, or events that are not Pact's.
pub fn match_events(events: &Js, descriptor: &Js, capability: &Js, options: &Js) -> Result<Js> {
  let reference = Js::object([
    ("descriptor", descriptor.clone()),
    ("kind", Js::string("capability")),
    ("member", capability.clone()),
  ]);
  let (descriptor, name, _) = member(&reference, "capability")?;
  let params = &described(&descriptor, Kind::Capability, &name)?.params;
  let bindings = if options.is_nullish() {
    BTreeMap::new()
  } else {
    options.get("bindings").strings("options.bindings")?
  };
  let target_at = if options.is_nullish() {
    None
  } else {
    at(options.get("at"), &bindings)?
  };
  let expected_qualified: Option<String> = if let Some(m) = target_at {
    Some(m.to_string())
  } else {
    match &descriptor.namespace {
      DescribedNamespace::Root => Some(descriptor.name.to_string()),
      DescribedNamespace::Fixed(ns) => Some(format!("{ns}.{}", descriptor.name)),
      DescribedNamespace::Bound(home) => bindings.get(&**home).map(|ns| format!("{ns}.{}", descriptor.name)),
    }
  };
  let none = BTreeMap::new();
  let mut out = Vec::new();
  for (i, e) in events.items("events")?.iter().enumerate() {
    let module = e.get("module").text(&format!("events.{i}.module"))?;
    let module_matches = match &expected_qualified {
      Some(expected) => module == expected,
      None => module.rsplit_once('.').map_or(module, |(_, m)| m) == &*descriptor.name,
    };
    if e.get("name").as_str() != Some(&*name) || !module_matches {
      continue;
    }
    let values = e
      .get("params")
      .items(&format!("events.{i}.params"))?
      .iter()
      .enumerate()
      .map(|(j, p)| {
        Ok(to_js(
          &untyped(p, &format!("events.{i}.params.{j}"), &none)?,
          params.get(j).and_then(Option::as_ref),
        ))
      })
      .collect::<Result<Vec<_>>>()?;
    out.push(Js::Array(values));
  }
  Ok(Js::Array(out))
}

/// # Errors
///
/// Text that is not a descriptor.
pub fn constants(descriptor: &Js) -> Result<Js> {
  let descriptor = parse_descriptor(descriptor)?;
  Ok(Js::Object(
    descriptor
      .constants
      .iter()
      .map(|(name, v)| (name.to_string(), to_js(v, own_type(v).as_ref())))
      .collect(),
  ))
}

/// The type a literal constant has: a decimal or time is written as its
/// text, as its declared type would be.
fn own_type(v: &PactValue) -> Option<Type> {
  match v {
    PactValue::Decimal(_) => Some(Type::Prim(kda_pact_value::PrimType::Decimal)),
    PactValue::Time(_) => Some(Type::Prim(kda_pact_value::PrimType::Time)),
    _ => None,
  }
}

/// # Errors
///
/// Text that is not a descriptor.
pub fn module_ref(descriptor: &Js) -> Result<Js> {
  let text = descriptor.text("descriptor")?;
  let parsed = ModuleDescriptor::parse(text).map_err(|e| BindingError::value(e.to_string()))?;
  if matches!(parsed.namespace, DescribedNamespace::Bound(_)) {
    return Ok(Js::object([("boundRef", Js::String(text.to_owned()))]));
  }
  let reference = parsed
    .module_ref(&BTreeMap::new())
    .map_err(|e| BindingError::value(e.to_string()))?;
  Ok(to_js(&PactValue::ModRef(Arc::new(reference)), None))
}

/// Resolves a module reference (concrete or bound) against `bindings`.
///
/// # Errors
///
/// Not a module reference, or a bound namespace missing from `bindings`.
pub fn resolve_ref(reference: &Js, bindings: &Js) -> Result<Js> {
  let bindings = bindings.strings("bindings")?;
  let value = untyped(reference, "reference", &bindings)?;
  if !matches!(value, PactValue::ModRef(_)) {
    return Err(BindingError::value("reference: expected a module reference"));
  }
  Ok(to_js(&value, None))
}

fn parse_descriptor(descriptor: &Js) -> Result<ModuleDescriptor> {
  ModuleDescriptor::parse(descriptor.text("descriptor")?).map_err(|e| BindingError::value(e.to_string()))
}

/// # Errors
///
/// No randomness from the host.
pub fn keygen() -> Result<Js> {
  let pair = generate_ed25519_keypair().map_err(|e| BindingError::value(e.to_string()))?;
  Ok(Js::object([
    ("publicKey", Js::String(encode_base16(&pair.public))),
    ("secretKey", Js::String(encode_base16(&pair.secret))),
  ]))
}

/// # Errors
///
/// A secret that is not 32 bytes of hex.
pub fn public_key(secret: &Js) -> Result<Js> {
  Ok(Js::String(encode_base16(&ed25519_public_key(&secret_key(
    secret.text("secret")?,
  )?))))
}

/// # Errors
///
/// Text that is not a Pact decimal.
pub fn pact_decimal(text: &Js) -> Result<Js> {
  let text = text.text("decimal")?;
  decimal(text, "decimal")?;
  Ok(Js::string(text.trim()))
}

/// # Errors
///
/// Text that is not a time in ISO-8601 UTC.
pub fn pact_time(text: &Js) -> Result<Js> {
  Ok(Js::String(time_from_iso(text.text("time")?, "time")?))
}

/// # Errors
///
/// An argument that is not a string.
pub fn hash(text: &Js) -> Result<Js> {
  Ok(Js::String(PactHash::of(text.text("text")?.as_bytes()).to_text()))
}

fn secret_key(secret: &str) -> Result<[u8; 32]> {
  decode_base16(secret.trim().as_bytes())
    .ok()
    .and_then(|b| <[u8; 32]>::try_from(b).ok())
    .ok_or_else(|| BindingError::value("a secret key is 64 hex digits"))
}

/// # Errors
///
/// Arguments that are not whole numbers.
pub fn poll_wait(attempt: &Js, now_ms: &Js, deadline_ms: &Js, local: &Js) -> Result<Js> {
  let schedule = if matches!(local, Js::Bool(true)) {
    PollSchedule::LOCAL
  } else {
    PollSchedule::PUBLIC
  };
  let attempt = u32::try_from(attempt.whole("attempt")?.unwrap_or(0)).unwrap_or(u32::MAX);
  Ok(
    schedule
      .wait(
        attempt,
        now_ms.whole("nowMs")?.unwrap_or(0),
        deadline_ms.whole("deadlineMs")?,
      )
      .map_or(Js::Null, Js::count),
  )
}

/// # Errors
///
/// An argument that is not a string.
pub fn service_url(network_id: &Js) -> Result<Js> {
  Ok(Js::optional_string(service_api(network_id.text("networkId")?)))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn spec(code: &str) -> Js {
    Js::object([
      ("networkId", Js::string("development")),
      ("code", Js::string(code)),
      (
        "data",
        Js::object([("amount", Js::object([("decimal", Js::string("1.5"))]))]),
      ),
      (
        "signers",
        Js::Array(vec![Js::object([
          ("publicKey", Js::string(encode_base16(&ed25519_public_key(&[3; 32])))),
          (
            "caps",
            Js::Array(vec![Js::object([
              ("name", Js::string("coin.GAS")),
              ("args", Js::Array(Vec::new())),
            ])]),
          ),
        ])]),
      ),
      (
        "meta",
        Js::object([("chainId", Js::string("0")), ("sender", Js::string("sender00"))]),
      ),
    ])
  }

  #[test]
  fn an_estimate_carries_a_placeholder_for_each_missing_signature() {
    let command = build_command(&spec("(+ 1 2)"), &Js::Number(0.0)).unwrap();
    let unsigned = read_command(&command, "command").unwrap();
    let estimating = estimating_command(&unsigned);
    assert_eq!(estimating.hash, unsigned.hash);
    assert_eq!(estimating.sigs, vec![UserSig::Ed25519("0".repeat(128))]);

    let signed = sign_with_key(&command, &Js::String(encode_base16(&[3; 32]))).unwrap();
    let sig = signed.get("sigs").items("").unwrap()[0]
      .get("sig")
      .as_str()
      .unwrap()
      .to_owned();
    let estimating = estimating_command(&read_command(&signed, "command").unwrap());
    assert_eq!(estimating.sigs, vec![UserSig::Ed25519(sig)]);
  }

  #[test]
  fn commands_are_built_signed_and_checked() {
    let command = build_command(&spec("(+ 1 2)"), &Js::Number(1_700_000_000_000.0)).unwrap();
    let cmd = command.get("cmd").as_str().unwrap().to_owned();
    let payload = Payload::from_json(&cmd).unwrap();
    assert_eq!(payload.meta.creation_time, Integer::from(1_700_000_000_i64));
    assert_eq!(payload.meta.gas_limit, DEFAULT_GAS_LIMIT);
    assert!(payload.nonce.starts_with("1700000000:"));
    assert_eq!(
      command.get("hash").as_str(),
      Some(PactHash::of(cmd.as_bytes()).to_text().as_str())
    );
    assert_eq!(is_signed(&command).unwrap(), Js::Bool(false));
    let other = build_command(&spec("(+ 1 2)"), &Js::Number(1_700_000_000_000.0)).unwrap();
    assert_ne!(
      other.get("hash"),
      command.get("hash"),
      "two commands built in one instant differ"
    );

    let signed = sign_with_key(&command, &Js::String(encode_base16(&[3; 32]))).unwrap();
    assert_eq!(is_signed(&signed).unwrap(), Js::Bool(true));
    let sig = signed.get("sigs").items("").unwrap()[0].get("sig").clone();
    let mut forged = command.clone();
    if let Js::Object(f) = &mut forged {
      f.retain(|(k, _)| k != "sigs");
    }
    let bad = add_signatures(
      &forged,
      &Js::Array(vec![Js::object([
        ("pubKey", Js::string(encode_base16(&ed25519_public_key(&[3; 32])))),
        (
          "sig",
          Js::String(sig.as_str().unwrap().replace('a', "b").replace('0', "a")),
        ),
      ])]),
    );
    assert_eq!(bad.unwrap_err().tag, ErrorTag::SignatureError);
    assert!(sign_with_key(&command, &Js::String(encode_base16(&[4; 32]))).is_err());

    let decoded = decode_payload(&Js::String(cmd)).unwrap();
    assert_eq!(
      decoded.get("exec").get("data").get("amount"),
      &Js::object([("decimal", Js::string("1.5"))])
    );
    assert_eq!(
      decoded.get("signers").items("").unwrap()[0]
        .get("caps")
        .items("")
        .unwrap()[0]
        .get("name"),
      &Js::string("coin.GAS")
    );
  }

  #[test]
  fn sig_data_round_trips() {
    let command = build_command(&spec("(+ 1 2)"), &Js::Number(0.0)).unwrap();
    let yaml = sig_data(&command).unwrap();
    assert_eq!(read_sig_data(&yaml).unwrap(), command);
    let signed = sign_with_key(&command, &Js::String(encode_base16(&[3; 32]))).unwrap();
    let combined = combine_sigs(&Js::Array(vec![yaml, sig_data(&signed).unwrap()])).unwrap();
    assert_eq!(combined, signed);
  }

  #[test]
  fn generated_calls_type_their_arguments() {
    let descriptor = r#"{"capabilities":{"TRANSFER":{"event":true,"js":"TRANSFER","managed":2,"params":["string","string","decimal"]}},"functions":{"transfer":{"js":"transfer","params":["string","string","decimal"],"result":"string"},"precision":{"js":"precision","params":[],"result":"integer"}},"name":"coin","namespace":null,"pacts":{}}"#;
    let mut s = spec("");
    if let Js::Object(f) = &mut s {
      f.retain(|(k, _)| k != "code" && k != "data");
      f.push((
        "call".to_owned(),
        Js::object([
          ("descriptor", Js::string(descriptor)),
          ("member", Js::string("transfer")),
          (
            "args",
            Js::Array(vec![Js::string("a"), Js::string("b"), Js::string("1.0")]),
          ),
        ]),
      ));
    }
    let command = build_command(&s, &Js::Number(0.0)).unwrap();
    let payload = Payload::from_json(command.get("cmd").as_str().unwrap()).unwrap();
    let PactRpc::Exec(e) = payload.rpc else { panic!() };
    assert_eq!(
      e.code,
      r#"(coin.transfer (read-msg "a0") (read-msg "a1") (read-msg "a2"))"#
    );
    assert_eq!(e.data.to_stable_json(), r#"{"a2":1,"a1":"b","a0":"a"}"#);

    let typed = retype(
      &Js::BigInt(12.into()),
      &Js::string(descriptor),
      &Js::object([("kind", Js::string("function")), ("member", Js::string("precision"))]),
    )
    .unwrap();
    assert_eq!(typed, Js::BigInt(12.into()));
    let events = Js::Array(vec![
      Js::object([
        ("name", Js::string("TRANSFER")),
        ("module", Js::string("coin")),
        (
          "params",
          Js::Array(vec![
            Js::string("a"),
            Js::string("b"),
            Js::object([("decimal", Js::string("1.5"))]),
          ]),
        ),
      ]),
      Js::object([
        ("name", Js::string("TRANSFER")),
        ("module", Js::string("fake.coin")),
        (
          "params",
          Js::Array(vec![
            Js::string("x"),
            Js::string("y"),
            Js::object([("decimal", Js::string("9.9"))]),
          ]),
        ),
      ]),
    ]);
    // Root `coin` descriptor matches only `coin`, not `fake.coin`.
    assert_eq!(
      match_events(
        &events,
        &Js::string(descriptor),
        &Js::string("TRANSFER"),
        &Js::Undefined
      )
      .unwrap(),
      Js::Array(vec![Js::Array(vec![
        Js::string("a"),
        Js::string("b"),
        Js::string("1.5")
      ])])
    );
    // Explicit `at` matches the target module (`fake.coin`).
    let at_fake = Js::object([(
      "at",
      Js::object([
        (
          "refName",
          Js::object([("namespace", Js::string("fake")), ("name", Js::string("coin"))]),
        ),
        ("refSpec", Js::Array(Vec::new())),
      ]),
    )]);
    assert_eq!(
      match_events(&events, &Js::string(descriptor), &Js::string("TRANSFER"), &at_fake).unwrap(),
      Js::Array(vec![Js::Array(vec![
        Js::string("x"),
        Js::string("y"),
        Js::string("9.9")
      ])])
    );
  }

  #[test]
  fn numbers_are_refused_as_values() {
    let mut s = spec("1");
    if let Js::Object(f) = &mut s {
      f.retain(|(k, _)| k != "data");
      f.push(("data".to_owned(), Js::object([("n", Js::Number(1.0))])));
    }
    assert_eq!(
      build_command(&s, &Js::Number(0.0)).unwrap_err().tag,
      ErrorTag::ValueError
    );
  }

  #[test]
  fn polls_wait_by_the_schedule() {
    assert_eq!(
      poll_wait(&Js::Number(2.0), &Js::Number(0.0), &Js::Null, &Js::Bool(false)).unwrap(),
      Js::Number(2000.0)
    );
    assert_eq!(
      poll_wait(&Js::Number(2.0), &Js::Number(0.0), &Js::Number(10.0), &Js::Bool(false)).unwrap(),
      Js::Null
    );
    assert_eq!(
      service_url(&Js::string("testnet06")).unwrap(),
      Js::string("https://api.testnet.chainweb-community.org")
    );
  }
}
