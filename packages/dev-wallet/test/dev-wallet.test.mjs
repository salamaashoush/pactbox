import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { DevWallet, TESTNET, inlineBackend, memoryStore, workerBackend } from "@pactbox/dev-wallet";
import { WalletRegistry } from "@pactbox/wallet";
import {
  createDevWalletProvider,
  devWalletAdapter,
  injectDevWalletProvider,
} from "@pactbox/wallet-dev";
import { eckoWallet } from "@pactbox/wallet-ecko";

const runtimePath = process.env.PACT_RUNTIME;
if (!runtimePath) throw new Error("PACT_RUNTIME must point at dist/wasm or dist/node");
const runtime = await import(pathToFileURL(resolve(runtimePath, "index.js")).href);

const localNet = runtime.network("development", { url: "http://127.0.0.1:8080" });
const testnet = runtime.network(TESTNET, { url: "https://api.testnet.chainweb.com" });
const mainnet = runtime.network("mainnet01", { url: "https://api.chainweb.com" });

function cmdFor(pubKey, net, code = "(+ 1 2)") {
  return runtime
    .exec(code)
    .signer(pubKey)
    .meta({ chainId: "0", sender: `k:${pubKey}` })
    .build(net);
}

describe("@pactbox/dev-wallet & @pactbox/wallet-dev", () => {
  it("creates, seals and signs with an SLH-DSA key in the wallet, under its q: account", async () => {
    const vectors = JSON.parse(
      await import("node:fs").then((fs) => fs.readFileSync(new URL("../../runtime/test/vectors.json", import.meta.url), "utf8")),
    );
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    const adapter = devWalletAdapter(wallet, { runtime });
    wallet.onApproval(async (reviews) => {
      assert.equal(reviews[0].signers[0].scheme, "SLH-DSA-SHA2-128s");
      return reviews.map(() => true);
    });

    const stored = await wallet.create("pq", "pass", "", "SLH-DSA-SHA2-128s");
    assert.equal(stored.scheme, "SLH-DSA-SHA2-128s");
    assert.equal(stored.keysetKey, `q${stored.public}`);
    assert.equal(stored.account, `q:${stored.public}`);
    assert.match(stored.record, /"scheme":"SLH-DSA-SHA2-128s"/);
    const held = wallet.held.find((k) => k.name === "pq");
    assert.equal(held?.scheme, "SLH-DSA-SHA2-128s");

    const [account] = await adapter.connect("development");
    assert.equal(account.accountName, stored.account);
    assert.deepEqual(account.keyset.keys, [stored.keysetKey]);
    assert.equal(account.keys[0].scheme, "SLH-DSA-SHA2-128s");

    const command = runtime
      .exec("(+ 1 2)")
      .signer(stored.keysetKey)
      .meta({ chainId: "0", sender: stored.account })
      .build(localNet);
    const [signed] = await adapter.sign([command]);
    assert.equal(runtime.isSigned(signed), true);
    assert.equal(signed.sigs[0].sig.length, 10475, "an SLH-DSA-SHA2-128s signature in base64url");

    // A published development account of any scheme is held by its secret's length.
    const pqDev = vectors.slhDsa;
    await wallet.holdDevAccounts([
      { name: "carol", account: `q:${pqDev.keysetKey.slice(1)}`, public: pqDev.keysetKey.slice(1), secret: pqDev.secret },
    ]);
    assert.equal(wallet.held.find((k) => k.name === "carol")?.keysetKey, pqDev.keysetKey);
    wallet.destroy();
  });

  it("enforces Rust network gating: local dev silent, mainnet always refused, testnet opt-in only for sealed keys", async () => {
    const devKey = runtime.keygen();
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    const adapter = devWalletAdapter(wallet, { runtime });

    await wallet.holdDevAccounts([
      {
        name: "alice",
        account: `k:${devKey.publicKey}`,
        public: devKey.publicKey,
        secret: devKey.secretKey,
      },
    ]);

    // 1. Local dev account signs silently with no approval callback needed.
    const localAccounts = await adapter.connect("development");
    assert.equal(localAccounts.length, 1);
    assert.equal(localAccounts[0].accountName, `k:${devKey.publicKey}`);

    const localCmd = cmdFor(devKey.publicKey, localNet);
    const [signedLocal] = await adapter.sign([localCmd]);
    assert.equal(runtime.isSigned(signedLocal), true);
    assert.equal(wallet.log.at(-1)?.outcome, "signed");
    assert.equal(wallet.log.at(-1)?.silent, true);

    // 2. Mainnet cannot be enabled in Rust, ever.
    await assert.rejects(() => wallet.allowNetwork("mainnet01", true), /mainnet01/);

    // 3. Dev account is refused on testnet06 even when testnet is enabled.
    await wallet.setTestnet(true);
    const testnetDevAccounts = await adapter.connect(TESTNET);
    assert.equal(testnetDevAccounts.length, 0);
    const devOnTestnet = cmdFor(devKey.publicKey, testnet);
    await assert.rejects(() => adapter.sign([devOnTestnet]), (err) => err.name === "WalletError");
    assert.equal(wallet.log.at(-1)?.outcome, "refused");

    // 4. Create a sealed keystore record (Argon2id + XChaCha20-Poly1305) and sign on testnet with approval.
    const stored = await wallet.create("deployer", "caf\u00e9");
    assert.equal(stored.name, "deployer");
    assert.equal((await wallet.records()).length, 1);

    // Duplicate import is rejected instead of silently overwriting.
    await assert.rejects(() => wallet.import(stored.record), /exists/);

    // Mainnet and disabled testnet never expose unlocked sealed keys via adapter.
    await adapter.connect("mainnet01");
    assert.deepEqual(await adapter.accounts(), []);
    await wallet.setTestnet(false);
    await adapter.connect(TESTNET);
    assert.deepEqual(await adapter.accounts(), []);
    await wallet.setTestnet(true);

    // Testnet accounts now include the unlocked sealed key.
    const testnetAccounts = await adapter.accounts();
    assert.equal(testnetAccounts.length, 1);
    assert.equal(testnetAccounts[0].label, "deployer");

    // Log-only updates do not emit spurious "accounts" events.
    let accountChangeEvents = 0;
    const offAccounts = adapter.on("accounts", () => accountChangeEvents++);

    let asked = 0;
    wallet.onApproval(async (reviews) => {
      asked += reviews.length;
      return reviews.map(() => true);
    });
    const testnetCmd = cmdFor(stored.public, testnet);
    const [signedTestnet] = await adapter.sign([testnetCmd]);
    assert.equal(asked, 1);
    assert.equal(runtime.isSigned(signedTestnet), true);
    assert.equal(wallet.log.at(-1)?.outcome, "signed");
    assert.equal(wallet.log.at(-1)?.silent, false);
    assert.equal(accountChangeEvents, 0);
    offAccounts();

    // Unknown key produces noSig and returns the command unchanged without throwing.
    const stranger = runtime.keygen();
    const unknownCmd = cmdFor(stranger.publicKey, localNet);
    const [unsignedUnknown] = await adapter.sign([unknownCmd]);
    assert.equal(runtime.isSigned(unsignedUnknown), false);
    assert.equal(wallet.log.at(-1)?.outcome, "no key");

    // 5. Mainnet is still refused in Rust even for an unlocked sealed key with approval returning true.
    const mainnetCmd = cmdFor(stored.public, mainnet);
    await assert.rejects(
      () => adapter.sign([mainnetCmd]),
      (err) => err.name === "WalletError" && /mainnet01/.test(err.message),
    );
    assert.equal(wallet.log.at(-1)?.outcome, "refused");
    assert.match(wallet.log.at(-1)?.reason ?? "", /mainnet01/);

    // Log getter returns a defensive copy.
    const logSnapshot = wallet.log;
    assert.notEqual(logSnapshot, wallet.log);

    // 6. Locking drops unlocked sealed keys; NFKC-equivalent passphrase unlocks again; wrong passphrase fails.
    await wallet.lock();
    assert.equal(wallet.held.some((k) => k.name === "deployer"), false);
    await assert.rejects(() => wallet.unlock("deployer", "wrong-pass"));
    await wallet.unlock("deployer", "cafe\u0301");
    assert.equal(wallet.held.some((k) => k.name === "deployer"), true);

    // 7. Forget removes stored record and locks the wallet.
    await wallet.forget("deployer");
    assert.equal((await wallet.records()).length, 0);
    assert.equal(wallet.held.some((k) => k.name === "deployer"), false);

    wallet.destroy();
  });

  it("workerBackend rejects pending calls on worker error and never respawns after destroy", async () => {
    let spawnedCount = 0;
    let lastWorker = null;
    const backend = workerBackend(() => {
      spawnedCount++;
      const fake = {
        onmessage: null,
        onerror: null,
        onmessageerror: null,
        terminated: false,
        postMessage() {},
        terminate() {
          this.terminated = true;
        },
      };
      lastWorker = fake;
      return fake;
    });

    const p1 = backend.call("start", "development");
    assert.equal(spawnedCount, 1);
    lastWorker.onerror({ message: "boom" });
    await assert.rejects(p1, /boom/);
    assert.equal(lastWorker.terminated, true);

    const p2 = backend.call("start", "development");
    assert.equal(spawnedCount, 2);
    backend.destroy();
    await assert.rejects(p2, /destroyed/);
    assert.equal(lastWorker.terminated, true);

    // Subsequent calls reject immediately without spawning a zombie worker.
    await assert.rejects(() => backend.call("held"), /destroyed/);
    assert.equal(spawnedCount, 2);
  });

  it("supports exportRecord round-trip, inline onUnlockRequest, persisted log, and partial approval", async () => {
    const storageMap = new Map();
    const settingsStorage = {
      getItem: (k) => storageMap.get(k) ?? null,
      setItem: (k, v) => {
        storageMap.set(k, v);
      },
    };
    const localNet = runtime.network("development", { url: "http://127.0.0.1:1848", local: true });
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage,
      backend: inlineBackend(),
    });

    const created = await wallet.create("backup-key", "secret-pass");
    const exportedJson = await wallet.exportRecord("backup-key");
    assert.equal(exportedJson, created.record);

    // Import into a brand-new DevWallet instance and test inline unlock during sign().
    const wallet2 = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage,
      backend: inlineBackend(),
    });
    const imported = await wallet2.import(exportedJson);
    assert.equal(imported.public, created.public);
    assert.equal(wallet2.held.some((k) => k.name === "backup-key"), false);

    let promptedNames = null;
    wallet2.onUnlockRequest(async (names) => {
      promptedNames = [...names];
      await wallet2.unlock("backup-key", "secret-pass");
      return true;
    });
    // Approve first command, decline second in a 2-command batch.
    wallet2.onApproval(async (reviews) => reviews.map((_, idx) => idx === 0));

    const adapter2 = devWalletAdapter(wallet2, { runtime });
    await adapter2.connect("development");

    const cmd1 = cmdFor(created.public, localNet);
    const cmd2 = cmdFor(created.public, localNet);
    await assert.rejects(
      () => adapter2.sign([cmd1, cmd2]),
      (err) => err.name === "WalletError",
    );
    assert.deepEqual(promptedNames, ["backup-key"]);
    assert.equal(wallet2.held.some((k) => k.name === "backup-key"), true);

    // Log persisted to settingsStorage & restored on a fresh instance, and clearLog clears it.
    assert.ok(wallet2.log.length >= 2);
    const wallet3 = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage,
      backend: inlineBackend(),
    });
    assert.equal(wallet3.log.length, wallet2.log.length);
    wallet3.clearLog();
    assert.equal(wallet3.log.length, 0);

    wallet.destroy();
    wallet2.destroy();
    wallet3.destroy();
  });

  it("serves a DevWallet to another page through its injected window.kadena", async () => {
    const devKey = runtime.keygen();
    const localNet = runtime.network("development", { url: "http://127.0.0.1:1848", local: true });
    const hostWallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    await hostWallet.holdDevAccounts([
      {
        name: "alice",
        account: `k:${devKey.publicKey}`,
        public: devKey.publicKey,
        secret: devKey.secretKey,
      },
    ]);

    // The page is another window (a preview iframe); the host hands it its provider.
    const pageWin = new EventTarget();
    const detach = injectDevWalletProvider(hostWallet, {
      targetWindow: pageWin,
      urls: [localNet.url],
      id: "playground",
      name: "Test Playground Wallet",
    });
    const registry = new WalletRegistry([], { storage: null, runtime, targetWindow: pageWin });
    const detected = await registry.detect();
    assert.equal(detected.find((d) => d.wallet.id === "playground")?.available, true);

    const accounts = await registry.connect("playground", "development");
    assert.equal(accounts.length, 1);
    assert.equal(accounts[0].accountName, `k:${devKey.publicKey}`);
    assert.equal(accounts[0].label, "alice");
    const clientWallet = registry.active;

    const net = await clientWallet.network();
    assert.equal(net.networkId, "development");
    assert.deepEqual(net.urls, [localNet.url]);

    // Sign a command through the provider and verify the signature in Rust.
    const cmd = cmdFor(devKey.publicKey, localNet);
    const [signed] = await clientWallet.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);

    // Account changes in the wallet reach the page.
    let changeEvents = 0;
    const off = clientWallet.on("accounts", () => {
      changeEvents++;
    });
    await hostWallet.create("extra", "pw");
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(changeEvents >= 1);
    const updated = await clientWallet.accounts();
    assert.equal(updated.length, 2);

    off();
    await clientWallet.disconnect();
    registry.dispose();
    detach();
    assert.equal(pageWin.kadena, undefined);
    hostWallet.destroy();
  });

  it("announces standard KadenaProvider via kadena:announceProvider + window.kadena without colliding with eckoWallet", async () => {
    const devKey = runtime.keygen();
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    await wallet.holdDevAccounts([
      {
        name: "alice",
        account: `k:${devKey.publicKey}`,
        public: devKey.publicKey,
        secret: devKey.secretKey,
      },
    ]);

    // Minimal EventTarget acting as a browser Window for EIP-6963 discovery.
    const fakeWin = new EventTarget();
    const detach = injectDevWalletProvider(wallet, {
      targetWindow: fakeWin,
      urls: [localNet.url],
      id: "dev",
      name: "Development wallet",
    });

    // 1. Standard window.kadena is installed and marked as Pact Dev Wallet.
    assert.equal(fakeWin.kadena?.isKadena, true);
    assert.equal(fakeWin.kadena?.isPactDevWallet, true);

    // 2. eckoWallet() MUST NOT falsely detect our injected Dev Wallet as eckoWALLET.
    const ecko = eckoWallet({ provider: () => fakeWin.kadena, detectTimeoutMs: 0, runtime });
    assert.equal(await ecko.detect(), false);

    // 3. WalletRegistry automatically discovers the announced provider via kadena:requestProvider.
    const registry = new WalletRegistry([ecko], {
      storage: null,
      runtime,
      targetWindow: fakeWin,
    });
    const detected = await registry.detect();
    const devEntry = detected.find((d) => d.wallet.id === "dev");
    const eckoEntry = detected.find((d) => d.wallet.id === "ecko");
    assert.equal(devEntry?.available, true);
    assert.equal(eckoEntry?.available, false);

    // 4. Connect and sign through the standard KadenaProvider + Rust KIP-15 verification.
    const accounts = await registry.connect("dev", "development");
    assert.equal(accounts.length, 1);
    assert.equal(accounts[0].accountName, `k:${devKey.publicKey}`);
    assert.equal(accounts[0].label, "alice");

    const cmd = cmdFor(devKey.publicKey, localNet);
    const [signed] = await registry.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);

    // 5. Raw window.kadena callers work directly too.
    const status = await fakeWin.kadena.request({ method: "kda_checkStatus", networkId: "development" });
    assert.equal(status.status, "success");
    const net = await fakeWin.kadena.request({ method: "kda_getNetwork" });
    assert.equal(net.networkId, "development");

    // 6. A second page gets its own provider from the same wallet.
    const iframeWin = new EventTarget();
    const detachPg = injectDevWalletProvider(wallet, {
      targetWindow: iframeWin,
      urls: [localNet.url],
      id: "playground",
      name: "Playground Dev Wallet",
    });
    const iframeRegistry = new WalletRegistry([], {
      storage: null,
      runtime,
      targetWindow: iframeWin,
    });
    const pgAccounts = await iframeRegistry.connect("playground", "development");
    assert.equal(pgAccounts.length, 1);
    const [pgSigned] = await iframeRegistry.sign([cmd]);
    assert.equal(runtime.isSigned(pgSigned), true);

    iframeRegistry.dispose();
    detachPg();
    registry.dispose();
    detach();
    assert.equal(fakeWin.kadena, undefined);
    wallet.destroy();
  });

  it("enforces wallet-side onConnectRequest and onSignRequest approval callbacks over the Kadena protocol", async () => {
    const alice = runtime.keygen();
    const bob = runtime.keygen();
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    await wallet.holdDevAccounts([
      { name: "alice", account: `k:${alice.publicKey}`, public: alice.publicKey, secret: alice.secretKey },
      { name: "bob", account: `k:${bob.publicKey}`, public: bob.publicKey, secret: bob.secretKey },
    ]);

    let allowConnect = false;
    let allowSign = false;
    let lastConnection;
    let connectRequests = 0;
    let signRequests = 0;

    const iframeWin = new EventTarget();
    const detachPg = injectDevWalletProvider(wallet, {
      targetWindow: iframeWin,
      id: "playground",
      appName: "demo-dapp",
      onConnectRequest: async (req) => {
        connectRequests++;
        assert.equal(req.appName, "demo-dapp");
        if (!allowConnect) return null;
        return req.accounts.filter((a) => a.label === "bob");
      },
      onSignRequest: async (req) => {
        signRequests++;
        assert.equal(req.appName, "demo-dapp");
        assert.equal(req.reviews.length, 1);
        return allowSign;
      },
      onConnectionChange: (connection) => {
        lastConnection = connection;
      },
    });

    const reg = new WalletRegistry([], { storage: null, runtime, targetWindow: iframeWin });

    // 1. Rejected connection throws cleanly and leaves no session.
    await assert.rejects(() => reg.connect("playground", "development"), /rejected/i);
    assert.equal(connectRequests, 1);
    assert.equal(lastConnection, undefined);

    // 2. Approved connection exposes only the chosen account (bob).
    allowConnect = true;
    const accounts = await reg.connect("playground", "development");
    assert.equal(connectRequests, 2);
    assert.equal(accounts.length, 1);
    assert.equal(accounts[0].label, "bob");
    assert.deepEqual(lastConnection?.accounts.map((a) => a.label), ["bob"]);

    // 3. Rejected signing refuses without signing.
    const cmd = cmdFor(bob.publicKey, localNet);
    await assert.rejects(() => reg.sign([cmd]), /rejected/i);
    assert.equal(signRequests, 1);

    // 4. Approved signing returns Rust-verified signed command.
    allowSign = true;
    const [signed] = await reg.sign([cmd]);
    assert.equal(signRequests, 2);
    assert.equal(runtime.isSigned(signed), true);

    // 5. Disconnect reaches the host.
    await reg.disconnect();
    assert.equal(lastConnection, undefined);

    reg.dispose();
    detachPg();
    wallet.destroy();
  });

  it("propagates host network and active account switches via Kadena wallet protocol events", async () => {
    const alice = runtime.keygen();
    const bob = runtime.keygen();
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    await wallet.holdDevAccounts([
      { name: "alice", public: alice.publicKey, secret: alice.secretKey, account: `k:${alice.publicKey}` },
      { name: "bob", public: bob.publicKey, secret: bob.secretKey, account: `k:${bob.publicKey}` },
    ]);

    const iframeWin = new EventTarget();
    const provider = createDevWalletProvider(wallet, {
      appName: "sync-dapp",
      onConnectRequest: async (req) => req.accounts,
    });
    const detachPg = injectDevWalletProvider(provider, { targetWindow: iframeWin, id: "playground" });

    const reg = new WalletRegistry([], { storage: null, runtime, targetWindow: iframeWin });
    const initial = await reg.connect("playground", "development");
    assert.equal(initial[0].label, "alice");

    const networkPayloads = [];
    let accountEvents = 0;
    let regNetworkEvents = 0;
    let regAccountEvents = 0;
    iframeWin.kadena.on("res_networkChange", (payload) => networkPayloads.push(payload));
    iframeWin.kadena.on("res_accountChange", () => accountEvents++);
    reg.active.on("network", () => regNetworkEvents++);
    reg.active.on("accounts", () => regAccountEvents++);

    // Switching active account on host promotes bob to index 0 and fires res_accountChange.
    provider.setActiveAccount("bob");
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(accountEvents, 1);
    assert.ok(regAccountEvents >= 1);
    const updatedAccounts = await reg.active.accounts();
    assert.equal(updatedAccounts[0].label, "bob");
    assert.equal(reg.accounts[0].label, "bob");

    // Switching network on host fires res_networkChange with the new networkId and chainId.
    provider.setNetwork({
      networkId: "testnet06",
      networkName: "Testnet (testnet06)",
      urls: ["https://api.testnet.chainweb.com"],
      chainId: 3,
    });
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(networkPayloads.length, 1);
    assert.equal(networkPayloads[0].networkId, "testnet06");
    assert.equal(networkPayloads[0].chainId, "3");
    assert.ok(regNetworkEvents >= 1);
    const netInfo = await iframeWin.kadena.request({ method: "kda_getNetwork" });
    assert.equal(netInfo.networkId, "testnet06");
    // testnet06 is not enabled in the wallet, so the app is disconnected
    // rather than left showing development's accounts.
    assert.equal(reg.active, null);
    await assert.rejects(reg.connect("playground", "testnet06"), /testnet06/);

    reg.dispose();
    detachPg();
    wallet.destroy();
  });

  it("allows custom non-mainnet network IDs via allowNetwork and rejects disallowed networks cleanly", async () => {
    const wallet = new DevWallet({
      backend: inlineBackend(),
      store: memoryStore(),
      settingsStorage: null,
    });
    const rec = await wallet.create("ops", "pass");
    await wallet.allowNetwork("fast-devnet", true);
    assert.equal(wallet.isNetworkAllowed("fast-devnet"), true);
    assert.equal(wallet.isNetworkAllowed("mainnet01"), false);

    // The provider exposes unlocked user keys on allowed custom network IDs and rejects disallowed networks.
    const pageWin = new EventTarget();
    const detach = injectDevWalletProvider(wallet, { targetWindow: pageWin });
    const pg = new WalletRegistry([], { storage: null, runtime, targetWindow: pageWin });
    await pg.detect();
    const dev = pg.get("dev");

    const customAccounts = await dev.connect("fast-devnet");
    assert.equal(customAccounts.length, 1);
    assert.equal(customAccounts[0].accountName, `k:${rec.public}`);
    assert.equal(customAccounts[0].networkId, "fast-devnet");

    await assert.rejects(() => dev.connect("mainnet01"), /does not sign for mainnet01/);
    await assert.rejects(() => dev.connect(TESTNET), /Signing for testnet06 is disabled/);

    // Lock preserves allowed custom networks when re-initializing worker.
    await wallet.lock();
    assert.equal(wallet.isNetworkAllowed("fast-devnet"), true);
    await wallet.unlock("ops", "pass");
    const afterLock = await dev.connect("fast-devnet");
    assert.equal(afterLock.length, 1);

    pg.dispose();
    detach();
    wallet.destroy();
  });

  it("enforces security lockdown: fail-closed requireApproval, unlock cancel, session scoping, single prompt for sealed keys", async () => {
    const alice = runtime.keygen();
    const bob = runtime.keygen();

    // 1. DevWallet rejects mainnet01 as local network.
    assert.throws(() => new DevWallet({ local: "mainnet01", backend: inlineBackend(), store: memoryStore(), settingsStorage: null }), /mainnet01/);

    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    await wallet.holdDevAccounts([
      { name: "alice", account: `k:${alice.publicKey}`, public: alice.publicKey, secret: alice.secretKey },
      { name: "bob", account: `k:${bob.publicKey}`, public: bob.publicKey, secret: bob.secretKey },
    ]);

    // 2. requireApproval: true with NO approver fails closed (must NOT silently sign local dev command).
    const aliceCmd = cmdFor(alice.publicKey, localNet);
    const reqJson = JSON.stringify(runtime.quicksignRequest([aliceCmd], "kip15"));
    const failClosedResp = JSON.parse(await wallet.sign(reqJson, { requireApproval: true }));
    assert.equal(failClosedResp.responses[0].outcome.result, "failure");

    // 3. Cancelled onUnlockRequest aborts signing instead of proceeding.
    const sealedRec = await wallet.create("vault", "vault-pass");
    await wallet.lock();
    wallet.onUnlockRequest(async () => false);
    const vaultCmd = cmdFor(sealedRec.public, localNet);
    await assert.rejects(
      () => wallet.sign(JSON.stringify(runtime.quicksignRequest([vaultCmd], "kip15"))),
      /cancelled|locked/i,
    );

    // 4. The provider enforces session auth on accounts & sign, scopes keys to approved accounts,
    //    never leaks unshared accounts on notifyAccountChange, and unlocks sealed keys with a single prompt.
    let unlockCalls = 0;
    let walletApprovalCalls = 0;
    let providerSignCalls = 0;
    wallet.onUnlockRequest(async (names) => {
      unlockCalls++;
      for (const n of names) await wallet.unlock(n, "vault-pass");
      return true;
    });
    wallet.onApproval(async (reviews) => {
      walletApprovalCalls++;
      return reviews.map(() => true);
    });

    const provider = createDevWalletProvider(wallet, {
      onConnectRequest: async (req) => req.accounts.filter((a) => a.label === "bob" || a.label === "vault"),
      onSignRequest: async () => {
        providerSignCalls++;
        return true;
      },
    });
    const pageWin = new EventTarget();
    const detach = injectDevWalletProvider(provider, { targetWindow: pageWin });
    const registry = new WalletRegistry([], { storage: null, runtime, targetWindow: pageWin });
    await registry.detect();
    const pg = registry.get("dev");

    // An unconnected page cannot sign.
    await assert.rejects(
      () =>
        provider.request({
          method: "kda_requestQuickSign",
          data: runtime.quicksignRequest([aliceCmd], "kip15"),
        }),
      /not connected/i,
    );

    // Unlock vault briefly so user approves [bob, vault], then lock vault again to test inline unlock.
    await wallet.unlock("vault", "vault-pass");
    const approved = await pg.connect("development");
    assert.deepEqual(approved.map((a) => a.label).sort(), ["bob", "vault"]);

    // Signing for unapproved account `alice` MUST be refused.
    await assert.rejects(() => pg.sign([aliceCmd]), /not shared/i);

    // Host switching active account to unapproved `alice` MUST NOT add `alice` to session accounts.
    provider.setActiveAccount("alice");
    await new Promise((r) => setTimeout(r, 20));
    const afterSwitch = await pg.accounts();
    assert.equal(afterSwitch.some((a) => a.label === "alice"), false);

    // Lock vault; signing vaultCmd through the provider unlocks it AND prompts ONLY onSignRequest (never double-prompts wallet.onApproval).
    await wallet.lock();
    const [signedVault] = await pg.sign([vaultCmd]);
    assert.equal(runtime.isSigned(signedVault), true);
    assert.equal(unlockCalls, 1);
    assert.equal(providerSignCalls, 1);
    assert.equal(walletApprovalCalls, 0);

    // Switching to mainnet01 empties approved accounts instead of carrying over development accounts.
    provider.setNetwork({ networkId: "mainnet01", networkName: "Mainnet", urls: [] });
    await new Promise((r) => setTimeout(r, 20));
    assert.deepEqual(await pg.accounts(), []);

    await pg.disconnect();
    registry.dispose();
    detach();
    wallet.destroy();
  });

  it("creates, seals, imports, reviews, and signs Ed448 keys with k:<blake2b-digest> accounts", async () => {
    const localNet = runtime.network("development", { url: "http://127.0.0.1:1848", local: true });
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    wallet.onApproval(async (reviews) => {
      assert.equal(reviews.length, 1);
      assert.equal(reviews[0].signers[0].scheme, "ED448");
      return [true];
    });

    const created = await wallet.create("ed448-main", "pass-448", "", "ED448");
    assert.equal(created.scheme, "ED448");
    assert.equal(created.public.length, 114);
    assert.equal(created.keysetKey.length, 64);
    assert.equal(created.account, `k:${created.keysetKey}`);

    const adapter = devWalletAdapter(wallet, { runtime });
    const accounts = await adapter.connect("development");
    const acc = accounts.find((a) => a.accountName === created.account);
    assert.ok(acc, "Ed448 account exposed by dev wallet adapter");
    assert.deepEqual(acc.keyset, { keys: [created.keysetKey], pred: "keys-all" });
    assert.deepEqual(acc.publicKeys, [created.public]);
    assert.equal(acc.keys?.[0]?.scheme, "ED448");

    const cmd = runtime
      .exec("(+ 1 2)")
      .signer({ publicKey: created.public, scheme: "ED448" }, [runtime.capability("coin.GAS")])
      .meta({ chainId: "0", sender: created.account })
      .build(localNet);
    const [signed] = await adapter.sign([cmd]);
    assert.equal(runtime.isSigned(signed), true);
    assert.equal(signed.sigs[0].sig.length, 228);

    // Export and import into a fresh DevWallet instance.
    const exported = await wallet.exportRecord("ed448-main");
    const wallet2 = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    const imported = await wallet2.import(exported);
    assert.equal(imported.scheme, "ED448");
    assert.equal(imported.public, created.public);
    assert.equal(imported.keysetKey, created.keysetKey);
    assert.equal(imported.account, created.account);

    await adapter.disconnect();
    wallet.destroy();
    wallet2.destroy();
  });

  it("supports optional interactive connect and sign approval gates on devWalletAdapter", async () => {
    const wallet = new DevWallet({
      local: "development",
      store: memoryStore(),
      settingsStorage: null,
      backend: inlineBackend(),
    });
    const aliceKp = runtime.keygen();
    const bobKp = runtime.keygen();
    const alice = { name: "alice", account: `k:${aliceKp.publicKey}`, public: aliceKp.publicKey, secret: aliceKp.secretKey };
    const bob = { name: "bob", account: `k:${bobKp.publicKey}`, public: bobKp.publicKey, secret: bobKp.secretKey };
    await wallet.holdDevAccounts([alice, bob]);

    let connectCalls = 0;
    let signCalls = 0;
    let allowSign = false;

    const adapter = devWalletAdapter(wallet, {
      runtime,
      origin: "https://dapp.local",
      appName: "Test dApp",
      onConnectRequest: async (req) => {
        connectCalls += 1;
        assert.equal(req.appName, "Test dApp");
        assert.equal(req.networkId, "development");
        // Share only alice, hiding bob.
        return req.accounts.filter((a) => a.label === "alice");
      },
      onSignRequest: async (req) => {
        signCalls += 1;
        assert.equal(req.appName, "Test dApp");
        assert.equal(req.reviews.length, 1);
        return allowSign;
      },
    });

    const connected = await adapter.connect("development");
    assert.equal(connectCalls, 1);
    assert.equal(connected.length, 1);
    assert.equal(connected[0].label, "alice");
    assert.equal((await adapter.accounts()).length, 1);

    const aliceCmd = runtime
      .exec("(+ 1 2)")
      .signer(aliceKp.publicKey, [runtime.capability("coin.GAS")])
      .meta({ chainId: "0", sender: alice.account })
      .build(localNet);

    // Rejected by user -> throws WalletError.
    await assert.rejects(() => adapter.sign([aliceCmd]), /rejected/i);
    assert.equal(signCalls, 1);

    // Approved by user -> signed cleanly.
    allowSign = true;
    const [signed] = await adapter.sign([aliceCmd]);
    assert.equal(signCalls, 2);
    assert.equal(runtime.isSigned(signed), true);

    // Unshared bob account cannot be signed even when approved.
    const bobCmd = runtime
      .exec("(+ 1 2)")
      .signer(bobKp.publicKey, [runtime.capability("coin.GAS")])
      .meta({ chainId: "0", sender: bob.account })
      .build(localNet);
    await assert.rejects(() => adapter.sign([bobCmd]), /not shared/i);

    await adapter.disconnect();
    wallet.destroy();
  });
});
