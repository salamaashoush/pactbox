import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { WalletError, WalletRegistry, keypairWallet } from "@pact-toolbox/wallet";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { walletConnectWallet } from "@pact-toolbox/wallet-walletconnect";
import { magicWallet } from "@pact-toolbox/wallet-magic";

const runtimePath = process.env.PACT_RUNTIME;
if (!runtimePath) throw new Error("PACT_RUNTIME must point at dist/wasm or dist/node");
const runtime = await import(pathToFileURL(resolve(runtimePath, "index.js")).href);

const net = runtime.network("testnet06", { url: "https://api.testnet.chainweb.com" });

function makeCommand(pubKey, code = "(+ 1 2)") {
  return runtime
    .exec(code)
    .signer(pubKey)
    .meta({ chainId: "0", sender: `k:${pubKey}` })
    .build(net);
}

function realSig(cmd, secret) {
  const signed = runtime.signWithKey(cmd, secret);
  return signed.sigs[0].sig;
}

function forgedSig(cmd, secret) {
  const sig = realSig(cmd, secret);
  const first = sig[0] === "0" ? "1" : "0";
  return first + sig.slice(1);
}

function memoryStorage() {
  const map = new Map();
  return {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, v),
    removeItem: (k) => map.delete(k),
  };
}

describe("WalletRegistry & keypairWallet", () => {
  it("detects, connects, persists, reconnects, and signs with Rust verification", async () => {
    const k1 = runtime.keygen();
    const k2 = runtime.keygen();
    const storage = memoryStorage();
    const kp = keypairWallet({
      keys: [
        { secret: k1.secretKey, label: "alice" },
        { secret: k2.secretKey, label: "bob" },
      ],
      networkId: "testnet06",
      runtime,
    });
    const unavailable = {
      id: "missing",
      name: "Missing",
      kind: "injected",
      detect: async () => false,
      connect: async () => [],
      disconnect: async () => {},
      accounts: async () => [],
      network: async () => ({ networkName: "", networkId: "", urls: [] }),
      sign: async (cmds) => cmds,
      on: () => () => {},
    };

    const registry = new WalletRegistry([unavailable, kp], { storage });
    const detected = await registry.detect();
    assert.deepEqual(
      detected.map((d) => [d.wallet.id, d.available]),
      [
        ["missing", false],
        ["keypair", true],
      ],
    );

    let changes = 0;
    const off = registry.onChange(() => changes++);
    const accounts = await registry.connect("keypair", "testnet06");
    assert.equal(accounts.length, 2);
    assert.equal(accounts[0].accountName, `k:${k1.publicKey}`);
    assert.equal(accounts[0].label, "alice");
    assert.equal(registry.active?.id, "keypair");
    assert.equal(registry.account?.accountName, `k:${k1.publicKey}`);
    assert.equal(storage.getItem("pact-toolbox:wallet"), "keypair");
    assert.ok(changes >= 1);

    registry.selectAccount(accounts[1]);
    assert.equal(registry.account?.accountName, `k:${k2.publicKey}`);

    // Reconnects from persisted storage on a fresh registry instance.
    const registry2 = new WalletRegistry([unavailable, kp], { storage });
    const reconnected = await registry2.reconnect("testnet06");
    assert.equal(reconnected?.length, 2);
    assert.equal(registry2.active?.id, "keypair");

    // Signs only commands matching keys it holds; leaves others untouched.
    const other = runtime.keygen();
    const c1 = makeCommand(k1.publicKey, "(+ 1 2)");
    const c2 = makeCommand(other.publicKey, "(+ 3 4)");
    const [s1, s2] = await kp.sign([c1, c2]);
    assert.equal(runtime.isSigned(s1), true);
    assert.equal(runtime.isSigned(s2), false);

    off();
    await registry.disconnect();
    assert.equal(registry.active, null);
    assert.equal(storage.getItem("pact-toolbox:wallet"), null);
  });
});

describe("eckoWallet", () => {
  it("connects, signs with KIP-15 and legacy quickSignData, forwards events, and refuses forged signatures", async () => {
    const kp = runtime.keygen();
    const listeners = new Map();
    const requests = [];
    let legacy = false;
    let forge = false;

    const provider = {
      isKadena: true,
      on(event, fn) {
        listeners.set(event, fn);
      },
      off(event) {
        listeners.delete(event);
      },
      async request(args) {
        requests.push(args);
        if (args.method === "kda_connect") return { status: "success" };
        if (args.method === "kda_disconnect") return { status: "success" };
        if (args.method === "kda_requestAccount") {
          return { status: "success", wallet: { account: `k:${kp.publicKey}`, publicKey: kp.publicKey } };
        }
        if (args.method === "kda_getNetwork") {
          return { name: "Testnet", networkId: "testnet06", url: "https://api.testnet.chainweb.com" };
        }
        if (args.method === "kda_requestQuickSign") {
          assert.equal(args.data.networkId, "testnet06");
          const items = args.data.commandSigDatas.map((item) => {
            const cmdObj = { cmd: item.cmd, hash: runtime.hash(item.cmd), sigs: item.sigs };
            const sig = forge ? forgedSig(cmdObj, kp.secretKey) : realSig(cmdObj, kp.secretKey);
            return {
              commandSigData: {
                cmd: item.cmd,
                sigs: [{ pubKey: kp.publicKey, sig }],
              },
              outcome: { result: "success", hash: "ignored-wallet-hash" },
            };
          });
          return legacy ? { status: "success", quickSignData: items } : { status: "success", responses: items };
        }
        throw new Error(`unexpected method ${args.method}`);
      },
    };

    const wallet = eckoWallet({ provider: () => provider, detectTimeoutMs: 0, runtime });
    assert.equal(await wallet.detect(), true);
    const accounts = await wallet.connect("testnet06");
    assert.equal(accounts[0].accountName, `k:${kp.publicKey}`);
    const netInfo = await wallet.network();
    assert.equal(netInfo.networkId, "testnet06");
    assert.deepEqual(netInfo.urls, ["https://api.testnet.chainweb.com"]);

    // Standard KIP-15 `responses`.
    const cmd = makeCommand(kp.publicKey);
    const [signed] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);
    assert.equal(signed.hash, cmd.hash);

    // Legacy `quickSignData`.
    legacy = true;
    const [signedLegacy] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signedLegacy), true);

    // Forged signature rejected by Rust.
    forge = true;
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");
    forge = false;

    // Events forwarded.
    let acctEvents = 0;
    let disconnectEvents = 0;
    wallet.on("accounts", () => acctEvents++);
    wallet.on("disconnect", () => disconnectEvents++);
    listeners.get("res_accountChange")?.();
    listeners.get("res_disconnect")?.();
    assert.equal(acctEvents, 1);
    assert.equal(disconnectEvents, 1);
  });
});

describe("chainweaverWallet", () => {
  it("detects via emptyList, serialises concurrent requests, surfaces 409 as WalletError, and verifies signatures", async () => {
    const kp = runtime.keygen();
    const other = runtime.keygen();
    let inFlight = 0;
    let maxInFlight = 0;
    let mode = "ok";

    const mockFetch = async (_url, init) => {
      const body = JSON.parse(init.body);
      assert.ok("cmdSigDatas" in body, "Chainweaver uses cmdSigDatas");
      if (body.cmdSigDatas.length === 0) {
        return new Response(JSON.stringify({ error: { type: "emptyList" } }), { status: 200 });
      }
      if (mode === "conflict") {
        return new Response("another signing dialog is open", { status: 409 });
      }
      inFlight++;
      maxInFlight = Math.max(maxInFlight, inFlight);
      await new Promise((r) => setTimeout(r, 15));
      inFlight--;
      const responses = body.cmdSigDatas.map((item) => {
        const cmdObj = { cmd: item.cmd, hash: runtime.hash(item.cmd), sigs: item.sigs };
        const sig = mode === "forge" ? forgedSig(cmdObj, kp.secretKey) : realSig(cmdObj, kp.secretKey);
        return {
          commandSigData: { cmd: item.cmd, sigs: [{ pubKey: kp.publicKey, sig }] },
          outcome: { result: "success", hash: "ignored" },
        };
      });
      return new Response(JSON.stringify({ responses }), { status: 200 });
    };

    const wallet = chainweaverWallet({ fetch: mockFetch, runtime });
    assert.equal(await wallet.detect(), true);
    await wallet.connect("testnet06");

    // Two concurrent sign calls must execute strictly sequentially.
    const c1 = makeCommand(kp.publicKey, "(+ 1 1)");
    const c2 = makeCommand(kp.publicKey, "(+ 2 2)");
    const [[s1], [s2]] = await Promise.all([wallet.sign([c1]), wallet.sign([c2])]);
    assert.equal(maxInFlight, 1);
    assert.equal(runtime.isSigned(s1), true);
    assert.equal(runtime.isSigned(s2), true);

    // HTTP 409 surfaces server text as WalletError.
    mode = "conflict";
    await assert.rejects(
      () => wallet.sign([c1]),
      (err) => err.name === "WalletError" && err.message.includes("another signing dialog is open"),
    );

    // Forged signature refused by Rust.
    mode = "forge";
    await assert.rejects(() => wallet.sign([c1]), (err) => err.name === "SignatureError");
  });
});

describe("walletConnectWallet", () => {
  it("connects on kadena namespace, uses KIP-38 accounts, signs with kadena_quicksign_v1, and refuses bad sigs", async () => {
    const kp = runtime.keygen();
    const other = runtime.keygen();
    const listeners = new Map();
    let displayedUri = "";
    let forge = false;

    const session = {
      topic: "topic-1",
      namespaces: {
        kadena: {
          accounts: [`kadena:testnet06:${kp.publicKey}`],
          methods: ["kadena_quicksign_v1", "kadena_getAccounts_v2", "kadena_getNetwork_v1"],
          events: [],
        },
      },
    };

    const mockClient = {
      session: {
        getAll: () => [],
        get: () => session,
      },
      on(event, fn) {
        listeners.set(event, fn);
      },
      async connect() {
        return {
          uri: "wc:example-uri",
          approval: async () => session,
        };
      },
      async request({ chainId, request }) {
        assert.equal(chainId, "kadena:testnet06");
        if (request.method === "kadena_getAccounts_v2") {
          return [
            {
              accountName: `k:${kp.publicKey}`,
              label: "wc-main",
              networkId: "testnet06",
              contract: "coin",
              keyset: { keys: [kp.publicKey], pred: "keys-all" },
              existsOnChains: ["0", "1"],
            },
          ];
        }
        if (request.method === "kadena_getNetwork_v1") {
          return { networkName: "Testnet", networkId: "testnet06", urls: ["https://api.testnet.chainweb.com"] };
        }
        if (request.method === "kadena_quicksign_v1") {
          const responses = request.params.commandSigDatas.map((item) => {
            const cmdObj = { cmd: item.cmd, hash: runtime.hash(item.cmd), sigs: item.sigs };
            const sig = forge ? forgedSig(cmdObj, kp.secretKey) : realSig(cmdObj, kp.secretKey);
            return {
              commandSigData: { cmd: item.cmd, sigs: [{ pubKey: kp.publicKey, sig }] },
              outcome: { result: "success", hash: "ignored" },
            };
          });
          return { responses };
        }
        throw new Error(`unexpected request ${request.method}`);
      },
      async disconnect() {},
    };

    const wallet = walletConnectWallet({
      projectId: "proj-1",
      client: mockClient,
      onDisplayUri: (uri) => {
        displayedUri = uri;
      },
      runtime,
    });

    const accounts = await wallet.connect("testnet06");
    assert.equal(displayedUri, "wc:example-uri");
    assert.equal(accounts[0].accountName, `k:${kp.publicKey}`);
    assert.deepEqual(accounts[0].existsOnChains, ["0", "1"]);
    assert.equal((await wallet.network()).networkId, "testnet06");

    const cmd = makeCommand(kp.publicKey);
    const [signed] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);

    forge = true;
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");
    forge = false;

    let disconnected = false;
    wallet.on("disconnect", () => {
      disconnected = true;
    });
    listeners.get("session_delete")?.({ topic: "topic-1" });
    assert.equal(disconnected, true);
  });
});

describe("magicWallet", () => {
  it("logs in, signs via signTransactionWithSpireKey, and refuses tampered cmd or forged sig", async () => {
    const kp = runtime.keygen();
    const other = runtime.keygen();
    let mode = "ok";

    const mockMagic = {
      user: {
        isLoggedIn: async () => true,
        logout: async () => true,
      },
      kadena: {
        loginWithSpireKey: async () => ({
          accountName: `k:${kp.publicKey}`,
          alias: "magic-user",
          networkId: "testnet06",
          chainIds: ["0"],
          keyset: { keys: [kp.publicKey], pred: "keys-all" },
        }),
        signTransactionWithSpireKey: async (tx) => {
          const cmdObj = {
            cmd: tx.cmd,
            hash: tx.hash,
            sigs: tx.sigs.map((s) => ({ pubKey: s.pubKey, sig: s.sig ?? null })),
          };
          const sig = mode === "forge" ? forgedSig(cmdObj, kp.secretKey) : realSig(cmdObj, kp.secretKey);
          return {
            transactions: [
              {
                cmd: mode === "tamper" ? tx.cmd.replace("(+ 1 2)", "(+ 1 9)") : tx.cmd,
                hash: "ignored",
                sigs: [{ pubKey: kp.publicKey, sig }],
              },
            ],
          };
        },
      },
    };

    const wallet = magicWallet({ apiKey: "pk_test", magic: mockMagic, runtime });
    const accounts = await wallet.connect("testnet06");
    assert.equal(accounts[0].accountName, `k:${kp.publicKey}`);
    assert.equal(accounts[0].label, "magic-user");

    const cmd = makeCommand(kp.publicKey);
    const [signed] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);

    mode = "tamper";
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");

    mode = "forge";
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");

    await wallet.disconnect();
    await assert.rejects(() => wallet.sign([cmd]), (err) => err instanceof WalletError || err.name === "WalletError");
  });
});
