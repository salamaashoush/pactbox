//! A node's Pact API, `chain/<id>/pact/api/v1/{send,local,poll}`, through
//! the same paced requests as the rest of [`NodeApi`].

use kda_chainweb_version::ChainId;
use kda_pact_api::{Command, CommandResult, LocalOptions, PollRequest, PollResponse, RequestKeys, SubmitBatch};
use kda_pact_crypto::PactHash;

use crate::rest::{Method, NodeApi, RestError};

impl NodeApi {
  /// `/send`: submits commands to the chain's mempool; their request keys.
  ///
  /// # Errors
  ///
  /// The request failing, the node refusing the batch (with its text), or
  /// an answer that is not a list of request keys.
  pub fn send(&mut self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, RestError> {
    let path = format!("chain/{chain}/pact/api/v1/send");
    let body = SubmitBatch {
      cmds: commands.to_vec(),
    }
    .to_json();
    let text = self.call(Method::Post, &path, Some(&body))?;
    RequestKeys::from_json(&text)
      .map(|keys| keys.request_keys)
      .map_err(|e| RestError::Malformed {
        url: path,
        what: e.to_string(),
      })
  }

  /// `/local`: runs a command without keeping its effects. A preflight's
  /// answer wraps the result, which is returned unwrapped.
  ///
  /// # Errors
  ///
  /// The request failing, the node refusing the command (metadata checks,
  /// with their text), or an answer that is not a result.
  pub fn local(
    &mut self,
    chain: ChainId,
    command: &Command,
    options: LocalOptions,
  ) -> Result<CommandResult, RestError> {
    let path = format!(
      "chain/{chain}/pact/api/v1/local?preflight={}&signatureVerification={}&rewindDepth={}",
      options.preflight, !options.skip_signatures, options.rewind_depth
    );
    let text = self.call(Method::Post, &path, Some(&command.to_json()))?;
    let result = if options.preflight {
      CommandResult::from_preflight_json(&text)
    } else {
      CommandResult::from_json(&text)
    };
    result.map_err(|e| RestError::Malformed {
      url: path,
      what: e.to_string(),
    })
  }

  /// `/poll`: the results of those of `keys` the chain has in a block.
  ///
  /// # Errors
  ///
  /// The request failing or an answer that is not a map of results.
  pub fn poll(&mut self, chain: ChainId, keys: &[PactHash]) -> Result<Vec<CommandResult>, RestError> {
    let path = format!("chain/{chain}/pact/api/v1/poll");
    let body = PollRequest {
      request_keys: keys.to_vec(),
    }
    .to_json();
    let text = self.call(Method::Post, &path, Some(&body))?;
    PollResponse::from_json(&text)
      .map(|r| r.results)
      .map_err(|e| RestError::Malformed {
        url: path,
        what: e.to_string(),
      })
  }
}
