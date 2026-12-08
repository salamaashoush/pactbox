//! The URLs of a node's service API: its root, `<url>/chainweb/0.0/<network>`,
//! and the routes under it that clients call ([`Route`]), as
//! chainweb-node's `Chainweb.Pact.RestAPI` and `Chainweb.CutDB.RestAPI`
//! define them. `/info` is at the node's own root, outside any network.

use std::fmt::Write;

use pactbox_api::LocalOptions;
use pactbox_chainweb_version::ChainId;

#[must_use]
pub fn api_url(url: &str, network: &str) -> String {
  format!("{}/chainweb/0.0/{network}", url.trim_end_matches('/'))
}

#[must_use]
pub fn info_url(url: &str) -> String {
  format!("{}/info", url.trim_end_matches('/'))
}

#[derive(Clone, Copy, Debug)]
pub enum Route {
  /// `GET cut`, limited to a cut height (`maxheight`).
  Cut(Option<u64>),
  Send(ChainId),
  Local(ChainId, LocalOptions),
  Poll(ChainId),
  Listen(ChainId),
  /// `pact/spv`, beside the Pact API rather than under it.
  Spv(ChainId),
  Spv2(ChainId),
}

impl Route {
  /// The route's path and query under [`api_url`].
  #[must_use]
  pub fn path(&self) -> String {
    let pact = |chain: &ChainId, route: &str| format!("chain/{chain}/pact/api/v1/{route}");
    match self {
      Self::Cut(None) => "cut".to_owned(),
      Self::Cut(Some(height)) => format!("cut?maxheight={height}"),
      Self::Send(chain) => pact(chain, "send"),
      Self::Local(chain, options) => {
        let mut path = pact(chain, "local");
        write!(
          path,
          "?preflight={}&signatureVerification={}&rewindDepth={}",
          options.preflight, !options.skip_signatures, options.rewind_depth
        )
        .ok();
        path
      },
      Self::Poll(chain) => pact(chain, "poll"),
      Self::Listen(chain) => pact(chain, "listen"),
      Self::Spv(chain) => format!("chain/{chain}/pact/spv"),
      Self::Spv2(chain) => format!("chain/{chain}/pact/spv2"),
    }
  }

  #[must_use]
  pub fn url(&self, url: &str, network: &str) -> String {
    format!("{}/{}", api_url(url, network), self.path())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn routes_are_where_chainweb_node_serves_them() {
    let url = |route: Route| route.url("https://api.example.com/", "testnet04");
    let chain = ChainId(1);
    assert_eq!(
      url(Route::Send(chain)),
      "https://api.example.com/chainweb/0.0/testnet04/chain/1/pact/api/v1/send"
    );
    assert_eq!(
      url(Route::Local(
        chain,
        LocalOptions {
          preflight: true,
          skip_signatures: true,
          rewind_depth: 2,
        }
      )),
      "https://api.example.com/chainweb/0.0/testnet04/chain/1/pact/api/v1/local?preflight=true&signatureVerification=false&rewindDepth=2"
    );
    assert_eq!(Route::Poll(chain).path(), "chain/1/pact/api/v1/poll");
    assert_eq!(Route::Listen(chain).path(), "chain/1/pact/api/v1/listen");
    assert_eq!(Route::Spv(chain).path(), "chain/1/pact/spv");
    assert_eq!(Route::Spv2(chain).path(), "chain/1/pact/spv2");
    assert_eq!(
      url(Route::Cut(None)),
      "https://api.example.com/chainweb/0.0/testnet04/cut"
    );
    assert_eq!(Route::Cut(Some(40)).path(), "cut?maxheight=40");
    assert_eq!(info_url("http://localhost:8080/"), "http://localhost:8080/info");
  }
}
