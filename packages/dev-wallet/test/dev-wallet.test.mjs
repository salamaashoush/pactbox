import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { DevWallet, TESTNET, inlineBackend, memoryStore, workerBackend } from "@pact-toolbox/dev-wallet";
import { devWalletAdapter } from "@pact-toolbox/wallet-dev";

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

describe("@pact-toolbox/dev-wallet & @pact-toolbox/wallet-dev", () => {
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
});
