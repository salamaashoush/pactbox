//! Pact commands and the request API as the reference and chainweb speak
//! them: the signed command envelope and its payload, command hashing and
//! signature checks, the request YAML `pact -a` and `pact -u` build
//! commands from, and the `/send`, `/poll`, `/listen` and `/local` bodies
//! with the command results they return.

mod command;
mod descriptor;
mod http;
mod js;
mod json;
mod key_record;
mod quicksign;
mod request;
mod result;
mod sig_data;
mod signing_key;
mod verify;
mod yaml;

pub use command::{
  Command, ContMsg, ExecMsg, PactRpc, Payload, PublicMeta, Scheme, SigCapability, SigSchemes, Signer, UserSig,
  Verifier, WebAuthnSig, fresh_nonce,
};
pub use descriptor::{Call, Described, DescribedNamespace, DescriptorError, ModuleDescriptor};
pub use http::{
  ListenRequest, LocalOptions, PollRequest, PollResponse, RequestKeys, Spv2Request, SpvAlgorithm, SpvRequest,
  SpvSubject, SpvSubjectType, SubmitBatch,
};
pub use js::ClientEncodingError;
pub use json::{DecodeError, JsonPath};
pub use key_record::{KeyRecord, KeyRecordError, valid_key_name};

/// Decoding a request body with aeson's error messages and paths, for the
/// request bodies of APIs beside Pact's.
pub mod aeson {
  pub use crate::json::{At, Decoded, Member, Obj, Path, decode, fail, type_name};
}
pub use quicksign::{QuicksignDialect, QuicksignError, QuicksignOutcome, quicksign_request, quicksign_response};
pub use request::{ApiKeyPair, ApiPublicMeta, ApiRequest, ApiSigner, RequestError, RequestFiles};
pub use result::{
  CommandResult, ErrorInfo, FailureReport, ModuleDescription, OnChainError, PactEvent, PactResult, RequestKey,
};
pub use sig_data::{KeyFile, SigData, add_sigs, combine_sigs, sign_hash};
pub use signing_key::{SigningKey, signing_scheme};
pub use verify::{CommandError, VerifiedCommand, verify_user_sig};
pub use yaml::{PathElement, YamlError, emit_yaml, parse_yaml};
