import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { projectZip, readProjectZip } from "@barqjs/arc-playground/projects";
import {
  renderVirtualDevWalletStub,
  renderVirtualNetworkSource,
} from "@pactbox/unplugin/virtual";
import {
  EVM_DEVNET_ACCOUNT,
  createEvmHttpProvider,
  evmChainMeta,
  wrapEvmSimulator,
} from "../src/pact/evm-client.ts";
import {
  ROOT_URI,
  appEntryOf,
  chainDocOf,
  chainTab,
  chainUri,
  isPact,
  languageOf,
  pathOf,
  tabOf,
  uriOf,
} from "../src/pact/workspace.ts";

describe("playground workspace URI helpers", () => {
  it("normalizes chainUri to Monaco's canonical single-slash pact-chain:/ form and parses both forms", () => {
    const uri = chainUri(0, "coin");
    assert.equal(uri, "pact-chain:/0/coin.pact");
    assert.deepEqual(chainDocOf(uri), { chain: 0, name: "coin" });
    assert.deepEqual(chainDocOf("pact-chain:///2/free.todos.pact"), { chain: 2, name: "free.todos" });
    assert.equal(chainDocOf("file:///workspace/app.pact"), undefined);
    assert.equal(chainDocOf("pact-chain:/bad"), undefined);
    assert.equal(tabOf(uri), chainTab(0, "coin"));
    assert.equal(tabOf("pact-chain:///1/ns.mod.pact"), "chain:1/ns.mod");
  });

  it("maps workspace URIs, paths, app entrypoints, and languages consistently", () => {
    assert.equal(uriOf("pact/app.pact"), `${ROOT_URI}pact/app.pact`);
    assert.equal(pathOf(uriOf("pact/app.pact")), "pact/app.pact");
    assert.equal(tabOf(uriOf("pact/app.repl")), "pact/app.repl");
    assert.equal(isPact("a.pact"), true);
    assert.equal(isPact("a.repl"), true);
    assert.equal(isPact("pact.toml"), false);
    assert.equal(languageOf("a.pact"), "pact");
    assert.equal(languageOf("pact.toml"), "toml");
    assert.equal(languageOf("src/App.tsx"), "typescript");
    assert.equal(languageOf("src/main.js"), "javascript");
    assert.equal(languageOf("package.json"), "json");
    assert.equal(languageOf("index.html"), "html");
    assert.equal(languageOf("styles.css"), "css");
    assert.equal(languageOf("README.md"), "markdown");
    assert.equal(languageOf("unknown.bin"), undefined);
    assert.equal(appEntryOf(["pact.toml", "src/main.tsx", "src/App.tsx"]), "src/main.tsx");
    assert.equal(appEntryOf(["pact.toml", "src/app/page.tsx"]), "src/app/page.tsx");
    assert.equal(appEntryOf(["pact.toml", "token.pact"]), undefined);
  });
});

describe("playground project ZIP export and import", () => {
  it("round-trips nested workspace files through a ZIP archive", () => {
    const tree = {
      "pact.toml": 'name = "hello-dapp"\n',
      pact: { "hello.pact": '(module hello "admin" (defun hi () "Hello, λ!"))\n' },
      src: { "App.tsx": "export function App() { return <h1>Hello</h1>; }\n" },
      "package.json": '{"name":"hello-dapp"}\n',
    };
    const decoded = readProjectZip(projectZip("hello-dapp", tree));
    assert.deepEqual(decoded, tree);
    assert.equal(decoded.pact["hello.pact"], tree.pact["hello.pact"]);
    assert.equal(decoded.src["App.tsx"], tree.src["App.tsx"]);
  });
});

describe("playground Revolution EVM EIP-1193 client", () => {
  it("maps evm-development and evm-testnet chain IDs and wraps simulator/HTTP JSON-RPC", async () => {
    assert.equal(EVM_DEVNET_ACCOUNT, "0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6");
    assert.deepEqual(evmChainMeta("evm-development", 20), {
      chainwebChainId: 20,
      ethChainId: 1789,
      ethChainIdHex: "0x6fd",
    });
    assert.deepEqual(evmChainMeta("evm-testnet", 24), {
      chainwebChainId: 24,
      ethChainId: 5928,
      ethChainIdHex: "0x1728",
    });
    assert.equal(evmChainMeta("evm-development", 0), undefined);

    let height = 0n;
    const provider = wrapEvmSimulator("evm-development", {
      rpc(reqJson) {
        const req = JSON.parse(reqJson);
        if (req.method === "eth_chainId") {
          return JSON.stringify({ jsonrpc: "2.0", id: req.id, result: "0x6fd" });
        }
        return JSON.stringify({
          jsonrpc: "2.0",
          id: req.id,
          error: { code: -32601, message: `method not found: ${req.method}` },
        });
      },
      setAutoMine() {},
      mineBlock() {
        height += 1n;
        return `0x${"11".repeat(32)}`;
      },
      blockNumber: () => height,
      chainId: () => 1789n,
      chainwebChainId: () => 20,
      eventProof: () => '{"chain":0}',
      reset() {
        height = 0n;
      },
    });
    assert.equal(await provider.request({ method: "eth_chainId" }), "0x6fd");
    assert.equal(provider.mineBlock(), `0x${"11".repeat(32)}`);
    assert.equal(provider.blockNumber(), 1n);
    await assert.rejects(() => provider.request({ method: "eth_unknown" }), /method not found/);

    const httpProvider = createEvmHttpProvider("http://127.0.0.1:1848/", 20, async (input, init) => {
      assert.equal(input, "http://127.0.0.1:1848/evm/20");
      const req = JSON.parse(String(init?.body ?? "{}"));
      return new Response(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: "0x6fd" }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    assert.equal(await httpProvider.request({ method: "eth_chainId" }), "0x6fd");
  });
});

describe("shared @pactbox/unplugin/virtual renderer", () => {
  it("emits the full client.d.ts contract for virtual:pactbox/network and virtual:pactbox/dev-wallet", () => {
    const netSrc = renderVirtualNetworkSource({
      id: "development",
      url: "https://preview.barq.invalid",
      bindings: { demo: "n_abc" },
      local: true,
      chains: [0, 1],
      namespace: "n_abc",
      graphql: null,
      explorer: null,
      accounts: [
        { name: "alice", account: "k:1111", publicKey: "1111" },
        { name: "bob", account: "q:2222", publicKey: "2222", scheme: "SLH-DSA-SHA2-128S" },
      ],
      liveDeployEvents: true,
      testFallback: { envVar: "PACTBOX_HOST", testModule: "virtual:pactbox/test-network" },
    });
    assert.match(netSrc, /export const graphql =/);
    assert.match(netSrc, /export const explorer =/);
    assert.match(netSrc, /"scheme":"ED25519"/);
    assert.match(netSrc, /"keysetKey":"q2222"/);
    assert.match(netSrc, /export const onDeployed =/);

    const walletStub = renderVirtualDevWalletStub({
      endpoint: "https://preview.barq.invalid",
      networkId: "development",
    });
    assert.match(walletStub, /export const devAccounts = \[\];/);
    assert.match(walletStub, /export function PactDevWallet\(\)/);
    assert.match(walletStub, /export function mountDevWallet\(\)/);
  });
});
