import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { DevWallet, TESTNET, inlineBackend, memoryStore } from "@pact-toolbox/dev-wallet";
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
    const [notSignedDev] = await adapter.sign([devOnTestnet]);
    assert.equal(runtime.isSigned(notSignedDev), false);
    assert.equal(wallet.log.at(-1)?.outcome, "refused");

    // 4. Create a sealed keystore record (Argon2id + XChaCha20-Poly1305) and sign on testnet with approval.
    const stored = await wallet.create("deployer", "caf\u00e9");
    assert.equal(stored.name, "deployer");
    assert.equal((await wallet.records()).length, 1);

    // Testnet accounts now include the unlocked sealed key.
    const testnetAccounts = await adapter.accounts();
    assert.equal(testnetAccounts.length, 1);
    assert.equal(testnetAccounts[0].label, "deployer");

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

    // 5. Mainnet is still refused in Rust even for an unlocked sealed key with approval returning true.
    const mainnetCmd = cmdFor(stored.public, mainnet);
    const [notSignedMainnet] = await adapter.sign([mainnetCmd]);
    assert.equal(runtime.isSigned(notSignedMainnet), false);
    assert.equal(wallet.log.at(-1)?.outcome, "refused");
    assert.match(wallet.log.at(-1)?.reason ?? "", /mainnet01/);

    // 6. Locking drops unlocked sealed keys; NFKC-equivalent passphrase unlocks again; wrong passphrase fails.
    await wallet.lock();
    assert.equal(wallet.held.some((k) => k.name === "deployer"), false);
    await assert.rejects(() => wallet.unlock("deployer", "wrong-pass"));
    await wallet.unlock("deployer", "cafe\u0301");
    assert.equal(wallet.held.some((k) => k.name === "deployer"), true);

    wallet.destroy();
  });
});
