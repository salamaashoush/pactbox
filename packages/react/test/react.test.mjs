import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { describe, it } from "node:test";
import { resolve } from "node:path";

import { WalletRegistry, keypairWallet } from "@pact-toolbox/wallet";
import { keygen, network } from "@pact-toolbox/wasm";
import {
  AccountAvatar,
  ConnectButton,
  PactProvider,
  useAccount,
  usePact,
} from "@pact-toolbox/react";

const require = createRequire(resolve("playground/package.json"));
const React = require("react");
const ReactDOMServer = require("react-dom/server");

describe("@pact-toolbox/react declarative bindings", () => {
  it("provides network, client, registry, theme, and branding through PactProvider + usePact", () => {
    const net = network("development", { url: "http://localhost:8080", local: true });
    const registry = new WalletRegistry([], { storage: null });
    let captured = null;

    function Probe() {
      captured = usePact();
      const acct = useAccount();
      return React.createElement("div", null, `${captured.network.id}:${acct.status}`);
    }

    const html = ReactDOMServer.renderToStaticMarkup(
      React.createElement(
        PactProvider,
        {
          network: net,
          registry,
          chainId: 2,
          autoReconnect: false,
          theme: "kadena",
          branding: { appName: "Demo dApp" },
        },
        React.createElement(Probe),
      ),
    );

    assert.equal(html, "<div>development:disconnected</div>");
    assert.equal(captured.network.id, "development");
    assert.equal(captured.chainId, "2");
    assert.equal(captured.theme, "kadena");
    assert.equal(captured.branding.appName, "Demo dApp");
  });

  it("exposes connected account state to headless ConnectButton render-prop and AccountAvatar", async () => {
    const net = network("development", { url: "http://localhost:8080", local: true });
    const keys = keygen();
    const wallet = keypairWallet({
      id: "test-kp",
      name: "Test Keypair",
      keys: [{ secret: keys.secretKey, label: "alice" }],
    });
    const registry = new WalletRegistry([wallet], { storage: null });
    await registry.connect("test-kp", "development");

    const html = ReactDOMServer.renderToStaticMarkup(
      React.createElement(
        PactProvider,
        { network: net, registry, autoReconnect: false },
        React.createElement(ConnectButton, { showBalance: false }, ({ account, isConnected }) =>
          React.createElement(
            "button",
            { type: "button" },
            isConnected
              ? [
                  React.createElement(AccountAvatar, {
                    key: "av",
                    address: account.accountName,
                    label: account.label,
                  }),
                  account.label,
                ]
              : "Connect",
          ),
        ),
      ),
    );

    assert.match(html, /alice/);
    assert.match(html, /linear-gradient/);
  });
});
