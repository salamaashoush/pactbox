import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { WalletError, WalletRegistry, applyQuicksignResponse, keypairWallet, providerToWallet } from "@pactbox/wallet";
import { eckoWallet } from "@pactbox/wallet-ecko";
import { chainweaverWallet } from "@pactbox/wallet-chainweaver";
import { walletConnectWallet } from "@pactbox/wallet-walletconnect";
import { magicWallet } from "@pactbox/wallet-magic";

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
  it("keeps an Ed448 key under its k:<blake2b-digest> account and signs with it on both runtimes", async () => {
    const { readFileSync } = await import("node:fs");
    const vectors = JSON.parse(readFileSync(new URL("../../runtime/test/vectors.json", import.meta.url), "utf8"));
    const kp = keypairWallet({ keys: [{ secret: vectors.ed448.secret, label: "ed448" }], networkId: "development", runtime });
    const [account] = await kp.connect("development");
    assert.equal(account.accountName, `k:${vectors.ed448.keysetKey}`);
    assert.deepEqual(account.keyset.keys, [vectors.ed448.keysetKey]);
    assert.deepEqual(account.publicKeys, [vectors.ed448.publicKey]);
    assert.equal(account.keys[0].scheme, "ED448");
    const command = runtime
      .exec("(+ 1 2)")
      .signer({ publicKey: account.keys[0].publicKey, scheme: "ED448" })
      .meta({ chainId: "0", sender: account.accountName })
      .build(runtime.network("development", { url: "http://x" }));
    const [signed] = await kp.sign([command]);
    assert.equal(runtime.isSigned(signed), true);
  });

  it("keeps an SLH-DSA key under its q: account and signs with it where the runtime signs", async () => {
    const { readFileSync } = await import("node:fs");
    const vectors = JSON.parse(readFileSync(new URL("../../runtime/test/vectors.json", import.meta.url), "utf8"));
    const kp = keypairWallet({ keys: [{ secret: vectors.slhDsa.secret, label: "pq" }], networkId: "development", runtime });
    if (runtimePath.endsWith("wasm")) {
      await assert.rejects(() => kp.connect("development"), (e) => /does not make them/.test(e.message));
      return;
    }
    const [account] = await kp.connect("development");
    const publicKey = vectors.slhDsa.keysetKey.slice(1);
    assert.equal(account.accountName, `q:${publicKey}`);
    assert.deepEqual(account.keyset.keys, [vectors.slhDsa.keysetKey]);
    assert.deepEqual(account.publicKeys, [publicKey]);
    assert.equal(account.keys[0].scheme, "SLH-DSA-SHA2-128s");
    const command = runtime
      .exec("(+ 1 2)")
      .signer(account.keyset.keys[0])
      .meta({ chainId: "0", sender: account.accountName })
      .build(runtime.network("development", { url: "http://x" }));
    const [signed] = await kp.sign([command]);
    assert.equal(runtime.isSigned(signed), true);
  });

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
    assert.equal(storage.getItem("pactbox:wallet"), "keypair");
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

    // Skips already-signed slots and rejects mismatched networkId.
    const [resigned] = await kp.sign([s1]);
    assert.deepEqual(resigned.sigs, s1.sigs);
    const localCmd = runtime
      .exec("(+ 1 1)")
      .signer(k1.publicKey)
      .meta({ chainId: "0", sender: `k:${k1.publicKey}` })
      .build(runtime.network("development", { url: "http://127.0.0.1:8080" }));
    await assert.rejects(() => kp.sign([localCmd]), (err) => err.name === "WalletError");

    // selectAccount rejects accounts not belonging to the active wallet.
    assert.throws(
      () =>
        registry.selectAccount({
          accountName: "k:unknown",
          networkId: "testnet06",
          contract: "coin",
          keyset: { keys: [], pred: "keys-all" },
          existsOnChains: [],
          publicKeys: [],
        }),
      WalletError,
    );

    off();
    await registry.disconnect();
    assert.equal(registry.active, null);
    assert.equal(storage.getItem("pactbox:wallet"), null);
    assert.throws(() => registry.selectAccount(accounts[0]), WalletError);

    // unregister() disconnects active wallet and clears persisted storage.
    await registry.connect("keypair", "testnet06");
    assert.equal(storage.getItem("pactbox:wallet"), "keypair");
    registry.unregister("keypair");
    assert.equal(registry.active, null);
    assert.equal(storage.getItem("pactbox:wallet"), null);
  });

  it("keeps a wallet connected when a second connect to it supersedes the first", async () => {
    let disconnects = 0;
    const account = {
      accountName: "k:abc",
      networkId: "development",
      contract: "coin",
      keyset: { keys: ["abc"], pred: "keys-all" },
      existsOnChains: [],
      publicKeys: ["abc"],
    };
    const shared = {
      id: "shared",
      name: "Shared provider",
      kind: "injected",
      detect: async () => true,
      connect: async () => {
        await new Promise((r) => setTimeout(r, 5));
        return [account];
      },
      disconnect: async () => {
        disconnects++;
      },
      accounts: async () => [account],
      network: async () => ({ networkName: "development", networkId: "development", urls: [] }),
      sign: async (commands) => commands,
      on: () => () => {},
    };
    const registry = new WalletRegistry([shared], { storage: null, runtime, discover: false });
    const first = registry.connect("shared", "development");
    const second = registry.connect("shared", "development");
    await assert.rejects(first, /superseded/);
    assert.deepEqual(await second, [account]);
    assert.equal(disconnects, 0);
    assert.equal(registry.active, shared);
  });

  it("applyQuicksignResponse throws on per-command failure or length mismatch and preserves noSig", () => {
    const k1 = runtime.keygen();
    const k2 = runtime.keygen();
    const c1 = makeCommand(k1.publicKey, "(+ 1 1)");
    const c2 = makeCommand(k2.publicKey, "(+ 2 2)");

    // Per-command failure surfaces WalletError with the wallet's message.
    assert.throws(
      () =>
        applyQuicksignResponse(runtime, [c1], {
          responses: [
            {
              commandSigData: { cmd: c1.cmd, sigs: c1.sigs },
              outcome: { result: "failure", msg: "User declined tx" },
            },
          ],
        }),
      (err) => err.name === "WalletError" && err.message.includes("User declined tx"),
    );

    // Fewer outcomes than commands throws WalletError.
    assert.throws(
      () =>
        applyQuicksignResponse(runtime, [c1, c2], {
          responses: [
            {
              commandSigData: { cmd: c1.cmd, sigs: c1.sigs },
              outcome: { result: "noSig" },
            },
          ],
        }),
      (err) => err.name === "WalletError",
    );

    // noSig preserves original command unchanged alongside a signed command.
    const sig1 = realSig(c1, k1.secretKey);
    const out = applyQuicksignResponse(runtime, [c1, c2], {
      responses: [
        {
          commandSigData: { cmd: c1.cmd, sigs: [{ pubKey: k1.publicKey, sig: sig1 }] },
          outcome: { result: "success", hash: "ignored" },
        },
        {
          commandSigData: { cmd: c2.cmd, sigs: c2.sigs },
          outcome: { result: "noSig" },
        },
      ],
    });
    assert.equal(runtime.isSigned(out[0]), true);
    assert.equal(runtime.isSigned(out[1]), false);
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

    // Events forwarded & network change updates connectedNetwork.
    let acctEvents = 0;
    let netEvents = 0;
    let disconnectEvents = 0;
    wallet.on("accounts", () => acctEvents++);
    wallet.on("network", () => netEvents++);
    wallet.on("disconnect", () => disconnectEvents++);
    listeners.get("res_accountChange")?.();
    listeners.get("res_networkChange")?.({ networkId: "mainnet01" });
    assert.equal(acctEvents, 1);
    assert.equal(netEvents, 1);

    // Mixed-network batch refused.
    const otherNetCmd = runtime
      .exec("(+ 1 1)")
      .signer(kp.publicKey)
      .meta({ chainId: "0", sender: `k:${kp.publicKey}` })
      .build(runtime.network("development", { url: "http://127.0.0.1:8080" }));
    await assert.rejects(() => wallet.sign([cmd, otherNetCmd]), (err) => err.name === "WalletError");

    listeners.get("res_disconnect")?.();
    assert.equal(disconnectEvents, 1);

    // Signing while disconnected throws WalletError.
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "WalletError");
  });

  it("explains the active network mismatch when eckoWALLET rejects kda_connect with Network invalid", async () => {
    const provider = {
      isKadena: true,
      async request(args) {
        if (args.method === "kda_connect") {
          return { status: "fail", message: "Network invalid" };
        }
        if (args.method === "kda_getNetwork") {
          return { name: "Mainnet", networkId: "mainnet01", url: "https://api.chainweb.com" };
        }
        throw new Error(`unexpected method ${args.method}`);
      },
    };
    const wallet = eckoWallet({ provider: () => provider, detectTimeoutMs: 0, runtime });
    await assert.rejects(
      () => wallet.connect("development"),
      (err) =>
        err.name === "WalletError" &&
        err.message.includes("Mainnet (mainnet01)") &&
        err.message.includes('"development"'),
    );

    // Falls back gracefully when kda_getNetwork is unavailable (e.g. locked wallet).
    const lockedProvider = {
      isKadena: true,
      async request(args) {
        if (args.method === "kda_connect") {
          return { status: "fail", message: "Network invalid" };
        }
        throw new Error("Wallet locked");
      },
    };
    const lockedWallet = eckoWallet({ provider: () => lockedProvider, detectTimeoutMs: 0, runtime });
    await assert.rejects(
      () => lockedWallet.connect("development"),
      (err) => err.name === "WalletError" && err.message.includes('"development"'),
    );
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

    // Signing while disconnected throws WalletError.
    await wallet.disconnect();
    await assert.rejects(() => wallet.sign([c1]), (err) => err.name === "WalletError");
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
  it("defaults a public network's RPC URL to the runtime's host for it", async () => {
    const magic = {
      user: { isLoggedIn: async () => true, logout: async () => true },
      kadena: {
        loginWithSpireKey: async () => ({ accountName: "k:abcd", keyset: { keys: ["abcd"], pred: "keys-all" } }),
        signTransactionWithSpireKey: async () => ({ transactions: [] }),
      },
    };
    for (const [networkId, url] of [
      ["mainnet01", "https://api.chainweb-community.org"],
      ["testnet06", "https://api.testnet.chainweb-community.org"],
    ]) {
      const wallet = magicWallet({ apiKey: "pk_test", magic, runtime });
      await wallet.connect(networkId);
      assert.deepEqual((await wallet.network()).urls, [url]);
    }
  });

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
    await assert.rejects(() => wallet.network(), (err) => err.name === "WalletError");
    const accounts = await wallet.connect("testnet06");
    assert.equal(accounts[0].accountName, `k:${kp.publicKey}`);
    assert.equal(accounts[0].label, "magic-user");
    assert.equal((await wallet.network()).networkId, "testnet06");

    const cmd = makeCommand(kp.publicKey);
    const [signed] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);

    mode = "tamper";
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");

    mode = "forge";
    await assert.rejects(() => wallet.sign([cmd]), (err) => err.name === "SignatureError");

    await wallet.disconnect();
    await assert.rejects(() => wallet.sign([cmd]), (err) => err instanceof WalletError || err.name === "WalletError");

    // Non-public networks without rpcUrl must fail with WalletError instead of defaulting to mainnet.
    const noRpcMagic = magicWallet({ apiKey: "pk_test", runtime });
    await assert.rejects(
      () => noRpcMagic.connect("development"),
      (err) => err.name === "WalletError" && err.message.includes("rpcUrl"),
    );

    // Malformed SpireKey response throws WalletError instead of raw TypeError.
    const badMagic = magicWallet({
      apiKey: "pk_test",
      magic: {
        ...mockMagic,
        kadena: {
          ...mockMagic.kadena,
          signTransactionWithSpireKey: async () => ({ transactions: undefined }),
        },
      },
      runtime,
    });
    await badMagic.connect("testnet06");
    await assert.rejects(() => badMagic.sign([cmd]), (err) => err.name === "WalletError");
  });
});

describe("providerToWallet (announced Kadena providers)", () => {
  function announced(sign, network = { networkId: "testnet06" }) {
    const requests = [];
    const provider = {
      isKadena: true,
      async request(args) {
        requests.push(args);
        if (args.method === "kda_connect") return { status: "success", accounts: [] };
        if (args.method === "kda_getAccounts") return [];
        if (args.method === "kda_getNetwork") return network;
        if (args.method === "kda_requestQuickSign") return sign(args.data);
        throw new Error(`unexpected ${args.method}`);
      },
    };
    const info = { uuid: "u-1", id: "acme", name: "Acme", rdns: "com.example.acme", kind: "injected" };
    return { wallet: providerToWallet({ info, provider }, { runtime }), requests };
  }

  it("signs over KIP-15 only, verifies in Rust, and refuses forged signatures", async () => {
    const key = runtime.keygen();
    const cmd = makeCommand(key.publicKey);
    let forge = false;
    const { wallet, requests } = announced((data) => ({
      responses: data.commandSigDatas.map((d) => ({
        commandSigData: {
          cmd: d.cmd,
          sigs: [{ pubKey: key.publicKey, sig: forge ? forgedSig(cmd, key.secretKey) : realSig(cmd, key.secretKey) }],
        },
        outcome: { result: "success", hash: cmd.hash },
      })),
    }));
    await wallet.connect("testnet06");
    const [signed] = await wallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);
    const ask = requests.find((r) => r.method === "kda_requestQuickSign");
    assert.equal(ask.data.networkId, "testnet06");
    assert.equal(ask.data.cmdSigDatas, undefined, "one spelling: KIP-15's commandSigDatas");
    forge = true;
    await assert.rejects(() => wallet.sign([cmd]), (e) => e.name === "SignatureError");
  });

  it("refuses a command for another network before asking the wallet", async () => {
    const key = runtime.keygen();
    const mainnetCmd = runtime
      .exec("(+ 1 2)")
      .signer(key.publicKey)
      .meta({ chainId: "0", sender: `k:${key.publicKey}` })
      .build(runtime.network("mainnet01"));
    const { wallet, requests } = announced(() => assert.fail("the wallet must not be asked"));
    await wallet.connect("testnet06");
    await assert.rejects(() => wallet.sign([mainnetCmd]), /connected to "testnet06", not "mainnet01"/);
    assert.equal(requests.filter((r) => r.method === "kda_requestQuickSign").length, 0);
  });

  it("reports no network it was not told", async () => {
    const { wallet } = announced(() => ({}), {});
    await assert.rejects(() => wallet.network(), /did not report its network/);
  });

  it("does not invent a keys-all keyset when a single-account provider omits one", async () => {
    const key = runtime.keygen();
    const provider = {
      isKadena: true,
      async request(args) {
        if (args.method === "kda_connect") {
          return { status: "success", account: { account: "alice", publicKey: key.publicKey } };
        }
        throw new Error(`unexpected ${args.method}`);
      },
    };
    const info = { uuid: "u-2", id: "single", name: "Single", rdns: "com.example.single", kind: "injected" };
    const wallet = providerToWallet({ info, provider }, { runtime });
    const [account] = await wallet.connect("testnet06");
    assert.equal(account.accountName, "alice");
    assert.deepEqual(account.publicKeys, [key.publicKey]);
    assert.equal(account.keyset, undefined);
  });
});
