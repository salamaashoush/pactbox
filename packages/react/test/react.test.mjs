import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { describe, it } from "node:test";
import { resolve } from "node:path";

import { WalletRegistry, keypairWallet } from "@pact-toolbox/wallet";
import {
  AccountAvatar,
  ConnectButton,
  PactProvider,
  useAccount,
  useBalances,
  useCrossChainTransfer,
  useLocalRead,
  usePact,
  useSendTransaction,
} from "@pact-toolbox/react";
import { decodePayload, exec, keygen, network, signWithKey } from "@pact-toolbox/wasm";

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
    assert.deepEqual(captured.chains, ["2"]);
    assert.equal(typeof captured.setChainId, "function");
    assert.equal(captured.theme, "kadena");
    assert.equal(captured.branding.appName, "Demo dApp");
  });

  it("exposes multi-chain state, wires registry.sign into accounts, and supports StrictMode-safe discovery", async () => {
    const net = network("development", { url: "http://node.example", local: true });
    const keys = keygen();
    const wallet = keypairWallet({
      id: "kp-acct",
      name: "KP",
      keys: [{ secret: keys.secretKey, label: "alice" }],
    });
    const registry = new WalletRegistry([wallet], { storage: null });
    await registry.connect("kp-acct", "development");

    let seenSignedCmd = null;
    const mockFetch = async (url, init) => {
      if (url.endsWith("/send")) {
        const body = JSON.parse(init.body);
        seenSignedCmd = body.cmds[0];
        return new Response(JSON.stringify({ requestKeys: [seenSignedCmd.hash] }), { status: 200 });
      }
      if (url.endsWith("/poll")) {
        return new Response(
          JSON.stringify({
            [seenSignedCmd.hash]: {
              reqKey: seenSignedCmd.hash,
              txId: 1,
              result: { status: "success", data: "Write succeeded" },
              gas: 100,
              logs: null,
              continuation: null,
              metaData: null,
              events: [],
            },
          }),
          { status: 200 },
        );
      }
      return new Response("{}", { status: 200 });
    };

    let captured = null;
    function Probe() {
      captured = usePact();
      return React.createElement("span", null, captured.chains.join(","));
    }

    const html = ReactDOMServer.renderToStaticMarkup(
      React.createElement(
        PactProvider,
        {
          network: net,
          registry,
          fetch: mockFetch,
          chainId: "0",
          chains: [0, 1, 2],
          autoReconnect: false,
        },
        React.createElement(Probe),
      ),
    );
    assert.equal(html, "<span>0,1,2</span>");
    assert.deepEqual(captured.chains, ["0", "1", "2"]);

    // Verify accounts.transfer signs through registry.sign instead of throwing SignatureError.
    const res = await captured.accounts.transfer({
      from: `k:${keys.publicKey}`,
      publicKey: keys.publicKey,
      to: `k:${keys.publicKey}`,
      amount: "1.0",
      chain: "0",
    });
    assert.equal(res.result.status, "success");
    assert.ok(seenSignedCmd?.sigs?.[0]?.sig, "command was signed via WalletRegistry");
  });

  it("useLocalRead auto-fills Transaction meta, and useSendTransaction handles Transactions, pre-signed cmds, estimateGas, events & continuation", async () => {
    const net = network("development", { url: "http://node.example", local: true });
    const keys = keygen();
    const wallet = keypairWallet({
      id: "kp-tx",
      name: "KP",
      keys: [{ secret: keys.secretKey, label: "alice" }],
    });
    const registry = new WalletRegistry([wallet], { storage: null });
    await registry.connect("kp-tx", "development");

    const localCalls = [];
    const sendCalls = [];
    const mockCont = {
      pactId: "p1",
      step: 0,
      stepCount: 2,
      stepHasRollback: true,
      continuation: { def: "m.p", args: [] },
      yield: null,
    };
    const mockEvent = { name: "PING", module: "m", moduleHash: "h", params: ["ok"] };
    const mockClient = {
      async local(cmd, opts) {
        localCalls.push({ cmd, opts, payload: decodePayload(cmd.cmd) });
        return {
          requestKey: cmd.hash,
          result: { status: "success", data: 7n },
          gas: 300,
          txId: null,
          logs: null,
          continuation: null,
          metaData: null,
          events: [],
          json: "{}",
        };
      },
      async estimateGas(cmd, opts) {
        localCalls.push({ estimate: true, cmd, opts, payload: decodePayload(cmd.cmd) });
        return 4200;
      },
      async send(cmd) {
        const one = Array.isArray(cmd) ? cmd[0] : cmd;
        sendCalls.push({ cmd: one, payload: decodePayload(one.cmd) });
        return [{ requestKey: one.hash, chainId: "1", networkId: "development" }];
      },
      async poll([desc]) {
        return {
          [desc.requestKey]: {
            requestKey: desc.requestKey,
            result: { status: "success", data: "ok" },
            gas: 250,
            txId: 1,
            logs: null,
            continuation: mockCont,
            metaData: null,
            events: [mockEvent],
            json: "{}",
          },
        };
      },
      async status() {
        return {};
      },
      async listen() {
        throw new Error("unused");
      },
      async spv() {
        throw new Error("unused");
      },
      async waitForSpv() {
        throw new Error("unused");
      },
      async cut() {
        return {};
      },
    };

    let readHook = null;
    let sendHook = null;
    let balancesHook = null;
    let xchainHook = null;

    function Probe() {
      readHook = useLocalRead(() => exec("(+ 3 4)"), [], { keepPreviousData: true });
      sendHook = useSendTransaction();
      balancesHook = useBalances(`k:${keys.publicKey}`, ["0", "1"]);
      xchainHook = useCrossChainTransfer();
      return React.createElement("div", null, `${xchainHook.step}:${balancesHook.total}`);
    }

    const html = ReactDOMServer.renderToStaticMarkup(
      React.createElement(
        PactProvider,
        {
          network: net,
          client: mockClient,
          registry,
          chainId: "1",
          chains: ["0", "1"],
          autoReconnect: false,
        },
        React.createElement(Probe),
      ),
    );
    assert.equal(html, "<div>idle:0</div>");

    // 1. useLocalRead auto-fills chainId, sender, and 150_000 gasLimit for a Transaction.
    await readHook.refetch();
    assert.equal(localCalls.length, 1);
    assert.equal(localCalls[0].payload.chainId, "1");
    assert.equal(localCalls[0].payload.sender, `k:${keys.publicKey}`);
    assert.equal(localCalls[0].payload.gasLimit, 150_000);

    // 2. useSendTransaction accepts Transaction, auto-fills meta + coin.GAS + estimateGas, returns events & continuation.
    const outcome = await sendHook.send(exec('(+ 1 2)'), { estimateGas: true });
    assert.equal(outcome.data, "ok");
    assert.deepEqual(outcome.events, [mockEvent]);
    assert.deepEqual(outcome.continuation, mockCont);
    assert.equal(sendCalls.length, 1);
    assert.equal(sendCalls[0].payload.chainId, "1");
    assert.equal(sendCalls[0].payload.sender, `k:${keys.publicKey}`);
    assert.equal(sendCalls[0].payload.gasLimit, 4200);
    assert.equal(sendCalls[0].payload.signers[0].caps[0].name, "coin.GAS");

    // 3. Pre-signed command skips registry.sign completely (supports multisig / pre-signed txs).
    const other = keygen();
    const preSigned = signWithKey(
      exec("(+ 5 6)").signer(other.publicKey).meta({ chainId: "1", sender: other.account }).build(net),
      other.secretKey,
    );
    const preOutcome = await sendHook.send(preSigned);
    assert.equal(preOutcome.requestKey, preSigned.hash);
    assert.equal(sendCalls.length, 2);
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
