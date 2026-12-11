//! The runtime surface: what `@pactbox/node` and `@pactbox/wasm`
//! export to applications. No compiler, checker, network or deploy engine
//! is reachable from here.

mod accounts;
mod command;
pub(crate) mod keys;
mod node;

pub use accounts::AccountFlow;
pub use command::{
  add_signatures, build_command, combine_sigs, constants, decode_payload, hash, is_signed, match_events, module_ref,
  pact_decimal, pact_time, poll_wait, quicksign_request, quicksign_response, read_sig_data, resolve_ref, retype,
  service_url, sig_data,
};
#[cfg(feature = "toolchain")]
pub(crate) use command::{command_js, estimating_command, read_command};
pub use keys::{key_pair, keygen, public_key, sign_with_key};
pub use node::{ClientCall, NodeClient};

/// Every member of the runtime surface, for an adapter macro `$m` to
/// expand: free functions, then classes. Each entry is the Rust name, the
/// JavaScript name, each parameter with its TypeScript type, and the
/// result's TypeScript type (or, for a factory, the class it makes). Every
/// parameter and result is a [`crate::Js`]; every function and method
/// returns a `Result` whose error the adapter throws.
#[macro_export]
macro_rules! for_each_runtime {
  ($m:ident) => {
    $m! {
      functions {
        /// The unsigned command a spec describes: `{cmd, hash, sigs}` with a
        /// `null` signature per signer. `nowMs` is the host's clock, the
        /// creation time unless the spec sets one.
        build_command "buildCommand" (spec "TransactionSpec", now_ms "number") -> "UnsignedCommand";
        /// Places each signature once it verifies against its signer.
        add_signatures "addSignatures" (command "UnsignedCommand", sigs "readonly SignatureEntry[]") -> "UnsignedCommand";
        /// Signs with a key for every signer of its public key, each
        /// signature checked against its signer: a hex secret, whose length
        /// tells its scheme, or `{secretKey, scheme}`. `@pactbox/wasm`
        /// verifies SLH-DSA signatures but refuses to make them.
        sign_with_key "signWithKey" (command "UnsignedCommand", key "SecretKey") -> "UnsignedCommand";
        /// Every signer has signed.
        is_signed "isSigned" (command "UnsignedCommand") -> "boolean";
        /// A quicksign request for every missing signature.
        quicksign_request "quicksignRequest" (commands "readonly UnsignedCommand[]", dialect "QuicksignDialect") -> "QuicksignRequest";
        /// A wallet's quicksign answer, checked against what was asked.
        quicksign_response "quicksignResponse" (commands "readonly UnsignedCommand[]", response "string") -> "readonly QuicksignOutcome[]";
        /// `pact request --unsigned`'s signature data, as YAML.
        sig_data "sigData" (command "UnsignedCommand") -> "string";
        /// A command from signature data YAML.
        read_sig_data "readSigData" (yaml "string") -> "UnsignedCommand";
        /// One command from copies of its signature data signed apart.
        combine_sigs "combineSigs" (yamls "readonly string[]") -> "UnsignedCommand";
        /// A payload's contents, for showing what a signature allows.
        decode_payload "decodePayload" (cmd "string") -> "DecodedPayload";
        /// A value read without its type, read again as the result of a
        /// generated call.
        retype "retype" (value "PactValue", descriptor "string", member "MemberRef") -> "unknown";
        /// The parameters of each event a capability emitted.
        match_events "matchEvents" (events "readonly PactEvent[]", descriptor "string", capability "string", options "MatchEventsOptions | undefined") -> "readonly (readonly unknown[])[]";
        /// A generated module's literal constants, each as its type is
        /// written in generated code.
        constants "constants" (descriptor "string") -> "Readonly<Record<string, unknown>>";
        /// A reference to a generated module: concrete for fixed/root
        /// namespaces, or a `BoundModRef` resolved against a network's
        /// bindings when a command is built.
        module_ref "moduleRef" (descriptor "string") -> "ModRef | BoundModRef";
        /// Resolves a module reference (concrete or bound) against a network's
        /// namespace bindings.
        resolve_ref "resolveRef" (reference "ModRef | BoundModRef", bindings "Readonly<Record<string, string>>") -> "ModRef";
        /// A fresh key pair of `scheme`, Ed25519 unless given.
        keygen "keygen" (scheme "SigningScheme | undefined") -> "KeyPair";
        /// The public key in hex of a secret key.
        public_key "publicKey" (secret "SecretKey") -> "string";
        /// A secret key's pair: its public key, scheme, keyset key and
        /// account.
        key_pair "keyPair" (secret "SecretKey") -> "KeyPair";
        /// Pact's hash of a text: unpadded base64url Blake2b-256.
        hash "hash" (text "string") -> "string";
        /// A decimal's text, checked as Pact reads it.
        pact_decimal "decimal" (text "string") -> "string";
        /// A time in Pact's text, from Pact's text or `Date#toISOString`.
        pact_time "time" (text "string") -> "string";
        /// The wait in milliseconds before poll `attempt`, or `null` past the
        /// deadline.
        poll_wait "pollWait" (attempt "number", now_ms "number", deadline_ms "number | null", local "boolean") -> "number | null";
        /// A known network's public service API, if it has one.
        service_url "serviceUrl" (network_id "string") -> "string | null";
      }
      classes {
        /// A node's service API for one network, pacing every call to it.
        NodeClient "NodeClient" constructor (url "string", network_id "string") {
          methods {}
          factories {
            local "local" (chain "string", command "UnsignedCommand", options "LocalOptions") -> ClientCall;
            send "send" (chain "string", commands "readonly UnsignedCommand[]") -> ClientCall;
            poll "poll" (chain "string", request_keys "readonly string[]") -> ClientCall;
            listen "listen" (chain "string", request_key "string") -> ClientCall;
            spv "spv" (chain "string", request_key "string", target_chain "string") -> ClientCall;
            cut "cut" (max_height "number | null") -> ClientCall;
          }
        }
        /// A coin account operation on a node: what `spec.kind` names
        /// (`details`, `create`, `transfer`, `resume` or `fund`), driven like
        /// a call, with signatures asked of the host.
        AccountFlow "AccountFlow" constructor (url "string", network_id "string", spec "AccountSpec") {
          methods {
            next "next" (now_ms "number") -> "AccountStep";
            answer "answer" (now_ms "number", unix_s "number", status "number", headers "Readonly<Record<string, string>>", body "string") -> "void";
            fail "fail" (message "string") -> "void";
            signed "signed" (command "UnsignedCommand") -> "void";
            state "state" () -> "CrossChainState";
          }
          factories {}
        }
        /// One request, as a state machine the host's transport drives.
        ClientCall "ClientCall" {
          methods {
            next "next" (now_ms "number") -> "CallStep";
            answer "answer" (now_ms "number", unix_s "number", status "number", headers "Readonly<Record<string, string>>", body "string") -> "void";
            fail "fail" (message "string") -> "void";
          }
          factories {}
        }
      }
    }
  };
}

use crate::dts::Shape::{self, Alias, Interface};

/// The shapes of a command, which the toolchain's declarations carry too.
pub(crate) const SIGNATURE_ENTRY: Shape = Interface {
  name: "SignatureEntry",
  doc: "",
  fields: &[("pubKey", "string", false), ("sig", "string | null", false)],
};

pub(crate) const UNSIGNED_COMMAND: Shape = Interface {
  name: "UnsignedCommand",
  doc: "A command, signed or not: its payload text, that text's hash, and one entry per signer.",
  fields: &[
    ("cmd", "string", false),
    ("hash", "string", false),
    ("sigs", "readonly SignatureEntry[]", false),
  ],
};

/// The shapes of a key and its scheme, which every surface that takes keys
/// carries.
pub(crate) const SIGNING_SCHEME: Shape = Alias {
  name: "SigningScheme",
  doc: "A scheme a key signs with here: Ed25519, Ed448, or SLH-DSA (post-quantum, on a network that allows it) at one of its parameter sets.",
  ty: "\"ED25519\" | \"ED448\" | \"SLH-DSA-SHA2-128s\" | \"SLH-DSA-SHA2-192s\" | \"SLH-DSA-SHA2-256s\"",
};

pub(crate) const SIGNATURE_SCHEME: Shape = Alias {
  name: "SignatureScheme",
  doc: "A command signer's scheme: a signing scheme, or WebAuthn.",
  ty: "SigningScheme | \"WebAuthn\"",
};

pub(crate) const SECRET_KEY: Shape = Alias {
  name: "SecretKey",
  doc: "A secret key: hex, whose length tells its scheme (32 bytes Ed25519, or 64 the seed then its public key; 57 bytes Ed448; 64, 96 or 128 SLH-DSA-SHA2-128s, -192s or -256s), or with its scheme named.",
  ty: "string | { readonly secretKey: string; readonly scheme?: SigningScheme }",
};

pub(crate) const KEY_PAIR: Shape = Interface {
  name: "KeyPair",
  doc: "A key: its public key in hex as a signer names it, its secret in hex, its scheme, the key as a keyset holds it (`q` and hex for SLH-DSA; 64-hex Blake2b-256 digest for Ed448) and its principal account (`k:` or `q:`).",
  fields: &[
    ("publicKey", "string", false),
    ("secretKey", "string", false),
    ("scheme", "SigningScheme", false),
    ("keysetKey", "string", false),
    ("account", "string", false),
  ],
};

/// The shapes of the runtime surface's values, as its declarations name
/// them.
pub const SHAPES: &[Shape] = &[
  Interface {
    name: "ModuleName",
    doc: "A module's name as Pact's JSON writes it.",
    fields: &[("namespace", "string | null", false), ("name", "string", false)],
  },
  Interface {
    name: "ModRef",
    doc: "A module reference: the module and the interfaces it implements.",
    fields: &[
      ("refName", "ModuleName", false),
      ("refSpec", "readonly ModuleName[]", false),
    ],
  },
  Interface {
    name: "BoundModRef",
    doc: "A module reference in a bound namespace, resolved against a network's bindings when a command is built or by `resolveRef`.",
    fields: &[("boundRef", "string", false)],
  },
  Interface {
    name: "KeySet",
    doc: "",
    fields: &[("keys", "readonly string[]", false), ("pred", "string", false)],
  },
  Interface {
    name: "KeySetRef",
    doc: "",
    fields: &[(
      "keysetref",
      "string | { readonly ns: string; readonly ksn: string }",
      false,
    )],
  },
  Interface {
    name: "UserGuard",
    doc: "",
    fields: &[("fun", "string", false), ("args", "readonly PactValue[]", false)],
  },
  Interface {
    name: "CapabilityGuard",
    doc: "",
    fields: &[
      ("cgName", "string", false),
      ("cgArgs", "readonly PactValue[]", false),
      ("cgPactId", "string | null", false),
    ],
  },
  Interface {
    name: "ModuleGuard",
    doc: "",
    fields: &[("moduleName", "ModuleName", false), ("name", "string", false)],
  },
  Interface {
    name: "DefPactGuard",
    doc: "",
    fields: &[("pactId", "string", false), ("name", "string", false)],
  },
  Alias {
    name: "Guard",
    doc: "A guard in Pact's JSON field names.",
    ty: "KeySet | KeySetRef | UserGuard | CapabilityGuard | ModuleGuard | DefPactGuard",
  },
  Alias {
    name: "PactValue",
    doc: "A value whose type is not known statically: integers are bigints, decimals and times take Pact's JSON forms.",
    ty: "string | bigint | boolean | null | { readonly decimal: string } | { readonly time: string } | Guard | ModRef | BoundModRef | readonly PactValue[] | { readonly [field: string]: PactValue }",
  },
  Interface {
    name: "PlainCapability",
    doc: "A capability by its qualified name, its arguments untyped.",
    fields: &[("name", "string", false), ("args", "readonly PactValue[]", false)],
  },
  Interface {
    name: "GeneratedMember",
    doc: "A member of a generated module, by its generated name.",
    fields: &[
      ("descriptor", "string", false),
      ("member", "string", false),
      ("args", "readonly unknown[]", false),
      ("at", "ModRef | BoundModRef", true),
    ],
  },
  Alias {
    name: "CapabilitySpec",
    doc: "",
    ty: "PlainCapability | GeneratedMember",
  },
  Interface {
    name: "GeneratedCall",
    doc: "",
    fields: &[
      ("descriptor", "string", false),
      ("member", "string", false),
      ("kind", "\"function\" | \"pact\"", true),
      ("args", "readonly unknown[]", false),
      ("at", "ModRef | BoundModRef", true),
    ],
  },
  Interface {
    name: "SignerSpec",
    doc: "A signer: its public key in hex, or as a keyset holds it (`q` and hex names an SLH-DSA key, its parameter set the one its length is).",
    fields: &[
      ("publicKey", "string", false),
      ("scheme", "SignatureScheme", true),
      ("address", "string", true),
      ("caps", "readonly CapabilitySpec[]", true),
    ],
  },
  Interface {
    name: "VerifierSpec",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("proof", "PactValue", false),
      ("caps", "readonly CapabilitySpec[]", true),
    ],
  },
  Interface {
    name: "MetaSpec",
    doc: "Defaults: gas limit 2500, gas price 0.00000001, TTL 900 seconds (at most two days), creation time the host's clock.",
    fields: &[
      ("chainId", "string", false),
      ("sender", "string", true),
      ("gasLimit", "number", true),
      ("gasPrice", "string", true),
      ("ttl", "number", true),
      ("creationTime", "number", true),
    ],
  },
  Interface {
    name: "ContSpec",
    doc: "",
    fields: &[
      ("pactId", "string", false),
      ("step", "number", false),
      ("rollback", "boolean", true),
      ("proof", "string", true),
    ],
  },
  Interface {
    name: "TransactionSpec",
    doc: "What a command is: exactly one of `code`, `call` or `cont`. A nonce given is used verbatim; otherwise the creation time and 72 random bits.",
    fields: &[
      ("networkId", "string", false),
      ("bindings", "Readonly<Record<string, string>>", true),
      ("code", "string", true),
      ("call", "GeneratedCall", true),
      ("cont", "ContSpec", true),
      ("data", "Readonly<Record<string, PactValue>>", true),
      ("signers", "readonly SignerSpec[]", true),
      ("verifiers", "readonly VerifierSpec[]", true),
      ("meta", "MetaSpec", false),
      ("nonce", "string", true),
    ],
  },
  SIGNATURE_ENTRY,
  UNSIGNED_COMMAND,
  Alias {
    name: "QuicksignDialect",
    doc: "`kip15` writes `commandSigDatas` (Ecko, WalletConnect); `chainweaver` writes `cmdSigDatas`.",
    ty: "\"kip15\" | \"chainweaver\"",
  },
  Interface {
    name: "QuicksignSigData",
    doc: "",
    fields: &[("cmd", "string", false), ("sigs", "readonly SignatureEntry[]", false)],
  },
  Interface {
    name: "QuicksignRequest",
    doc: "",
    fields: &[
      ("commandSigDatas", "readonly QuicksignSigData[]", true),
      ("cmdSigDatas", "readonly QuicksignSigData[]", true),
    ],
  },
  Alias {
    name: "QuicksignOutcome",
    doc: "",
    ty: "{ readonly status: \"signed\"; readonly command: UnsignedCommand } | { readonly status: \"failure\"; readonly message: string } | { readonly status: \"noSig\" }",
  },
  Interface {
    name: "DecodedCapability",
    doc: "",
    fields: &[("name", "string", false), ("args", "readonly PactValue[]", false)],
  },
  Interface {
    name: "DecodedSigner",
    doc: "",
    fields: &[
      ("publicKey", "string", false),
      ("scheme", "SignatureScheme", false),
      ("address", "string | null", false),
      ("caps", "readonly DecodedCapability[]", false),
    ],
  },
  Interface {
    name: "DecodedPayload",
    doc: "A payload's contents, for showing what a signature allows.",
    fields: &[
      ("networkId", "string | null", false),
      ("chainId", "string", false),
      ("sender", "string", false),
      ("gasLimit", "number", false),
      ("gasPrice", "string", false),
      ("ttl", "bigint", false),
      ("creationTime", "bigint", false),
      ("nonce", "string", false),
      ("exec", "{ readonly code: string; readonly data: PactValue }", true),
      (
        "cont",
        "{ readonly pactId: string; readonly step: number; readonly rollback: boolean; readonly proof: string | null; readonly data: PactValue }",
        true,
      ),
      ("signers", "readonly DecodedSigner[]", false),
      (
        "verifiers",
        "readonly { readonly name: string; readonly proof: PactValue; readonly caps: readonly DecodedCapability[] }[]",
        false,
      ),
    ],
  },
  Interface {
    name: "MemberRef",
    doc: "",
    fields: &[("kind", "\"function\" | \"pact\"", true), ("member", "string", false)],
  },
  Interface {
    name: "PactEvent",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("module", "string", false),
      ("moduleHash", "string", false),
      ("params", "readonly PactValue[]", false),
    ],
  },
  SIGNING_SCHEME,
  SIGNATURE_SCHEME,
  SECRET_KEY,
  KEY_PAIR,
  Interface {
    name: "LocalOptions",
    doc: "",
    fields: &[
      ("preflight", "boolean", true),
      ("signatureVerification", "boolean", true),
      ("rewindDepth", "number", true),
    ],
  },
  Alias {
    name: "CallStep",
    doc: "What the transport does next: wait, fetch and answer, or take the decoded result.",
    ty: "{ readonly kind: \"wait\"; readonly ms: number } | { readonly kind: \"fetch\"; readonly method: \"GET\" | \"POST\" | \"PUT\"; readonly url: string; readonly headers: Readonly<Record<string, string>>; readonly body: string | null } | { readonly kind: \"done\"; readonly value: unknown }",
  },
  Interface {
    name: "RequestDescriptor",
    doc: "A sent command: where to ask for its result.",
    fields: &[
      ("requestKey", "string", false),
      ("chainId", "string | null", false),
      ("networkId", "string", false),
    ],
  },
  Interface {
    name: "OnChainError",
    doc: "",
    fields: &[
      ("type", "string", false),
      ("message", "string", false),
      ("info", "string", false),
    ],
  },
  Interface {
    name: "Yield",
    doc: "",
    fields: &[
      ("data", "PactValue", false),
      (
        "provenance",
        "{ readonly targetChainId: string; readonly moduleHash: string } | null",
        false,
      ),
      ("source", "string | null", false),
    ],
  },
  Interface {
    name: "Continuation",
    doc: "",
    fields: &[
      ("pactId", "string", false),
      ("step", "number", false),
      ("stepCount", "number", false),
      ("stepHasRollback", "boolean", false),
      (
        "continuation",
        "{ readonly def: string; readonly args: readonly PactValue[] }",
        false,
      ),
      ("yield", "Yield | null", false),
    ],
  },
  Interface {
    name: "AccountRef",
    doc: "An account and the key that signs for it, as a keyset holds it (`q` and hex for SLH-DSA).",
    fields: &[("account", "string", false), ("publicKey", "string", false)],
  },
  Alias {
    name: "AccountSpec",
    doc: "An account operation. Amounts are Pact decimals; a guard defaults to a k: or q: account's own key; a payer or source defaults to what the network offers (its operator on development, the faucet on testnet06, the cross-chain gas station on mainnet01 and testnet06).",
    ty: "{ readonly kind: \"details\"; readonly account: string; readonly chains: readonly string[]; readonly nowMs?: number } | { readonly kind: \"create\"; readonly account: string; readonly chain: string; readonly guard?: Guard; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: \"transfer\"; readonly from: string; readonly publicKey: string; readonly to: string; readonly toGuard?: Guard; readonly amount: string; readonly chain: string; readonly toChain?: string; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: \"resume\"; readonly state: CrossChainState; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: \"fund\"; readonly account: string; readonly chain: string; readonly amount?: string; readonly guard?: Guard; readonly from?: AccountRef; readonly nowMs?: number }",
  },
  Alias {
    name: "AccountStep",
    doc: "What the driver does next: a call step, a signature for the host's signer, or the outcome.",
    ty: "{ readonly kind: \"wait\"; readonly ms: number } | { readonly kind: \"fetch\"; readonly method: \"GET\" | \"POST\" | \"PUT\"; readonly url: string; readonly headers: Readonly<Record<string, string>>; readonly body: string | null } | { readonly kind: \"sign\"; readonly command: UnsignedCommand } | { readonly kind: \"done\"; readonly value: unknown }",
  },
  Interface {
    name: "CrossChainState",
    doc: "How far a cross-chain transfer got: what to keep to resume it.",
    fields: &[
      ("source", "string", false),
      ("target", "string", false),
      ("start", "string | null", false),
      ("pactId", "string | null", false),
      ("proof", "string | null", false),
      ("finish", "string | null", false),
    ],
  },
  Interface {
    name: "ChainAccount",
    doc: "An account on one chain: `coin.details`, or `null` where it does not exist.",
    fields: &[
      ("chain", "string", false),
      (
        "details",
        "{ readonly account: string; readonly balance: string; readonly guard: Guard } | null",
        false,
      ),
    ],
  },
  Interface {
    name: "CommandResult",
    doc: "A command's result; a failure is carried here, not thrown. `json` is the result as the node encodes it, for a host that hands it back to Rust.",
    fields: &[
      ("requestKey", "string", false),
      (
        "result",
        "{ readonly status: \"success\"; readonly data: PactValue } | { readonly status: \"failure\"; readonly error: OnChainError }",
        false,
      ),
      ("gas", "number", false),
      ("txId", "number | null", false),
      ("logs", "string | null", false),
      ("continuation", "Continuation | null", false),
      ("metaData", "unknown", false),
      ("events", "readonly PactEvent[]", false),
      ("json", "string", false),
    ],
  },
  Interface {
    name: "MatchEventsOptions",
    doc: "Optional module reference and namespace bindings to disambiguate events by qualified module name.",
    fields: &[
      ("at", "ModRef | BoundModRef", true),
      ("bindings", "Readonly<Record<string, string>>", true),
    ],
  },
];
