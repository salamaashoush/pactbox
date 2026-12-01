import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import * as runtime from "../../runtime/dist/node/index.js";
import {
  createTestFixtures,
  createWorkerSession,
  defineFixture,
  getActiveNetwork,
  matchToEmit,
  matchToFail,
  matchToSucceed,
} from "../dist/index.js";
import { startHost } from "../../toolchain/dist/node/index.js";
import { withPactToolbox } from "../../rstest/dist/preset.js";
import { pactToolbox } from "../../vitest/dist/plugin.js";

const COUNTER_V1 = `(namespace "home")

(module counter GOV
  (defcap GOV () true)

  (defcap INCREMENTED (by:string value:integer)
    @event
    true)

  (defschema row
    value:integer
    updated:time)

  (deftable counts:{row})

  (defun bump:integer (key:string delta:integer)
    (with-default-read counts key { "value": 0, "updated": (at 'block-time (chain-data)) }
      { "value" := current }
      (let ((next (+ current delta)))
        (write counts key { "value": next, "updated": (at 'block-time (chain-data)) })
        (emit-event (INCREMENTED key next))
        next)))

  (defun get-value:integer (key:string)
    (with-default-read counts key { "value": 0 }
      { "value" := current }
      current))

  (defun get-version:integer () 1)
)

(if (read-msg "upgrade") "upgraded" (create-table counts))
`;

const COUNTER_V2 = COUNTER_V1.replace(
  "(defun get-version:integer () 1)",
  "(defun get-version:integer () 2)",
);

function makeProject() {
  const dir = mkdtempSync(join(tmpdir(), "pact-toolbox-test-"));
  mkdirSync(join(dir, "pact"), { recursive: true });
  writeFileSync(
    join(dir, "pact.toml"),
    `[project]
name = "counter-demo"
namespace = "home"
contracts = ["pact/**/*.pact"]

[keysets.admin]
keys = ["deployer"]

[codegen]
out = "src/pact"
runtime = "node"

[networks.local]
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
namespace = { principal = "admin" }

[networks.local.signers]
deployer = { dev = "alice" }
`,
  );
  writeFileSync(join(dir, "pact/counter.pact"), COUNTER_V1);
  return dir;
}

async function execAndPoll(ctx, account, code) {
  const tx = runtime
    .exec(code)
    .signer(account.publicKey, [runtime.capability("coin.GAS")])
    .meta({ chainId: "0", sender: account.account, gasLimit: 150000, gasPrice: "0.00000001", ttl: 600 })
    .build(ctx.network);
  const signed = account.sign(tx);
  const sent = await ctx.client.send(signed);
  const results = await ctx.client.poll(sent);
  return results[sent[0].requestKey];
}

async function readLocal(ctx, code) {
  const cmd = runtime
    .exec(code)
    .meta({ chainId: "0", sender: ctx.accounts.sender00.account })
    .build(ctx.network);
  return ctx.client.local(cmd, { preflight: false });
}

describe("@pact-toolbox/test + @pact-toolbox/toolchain startHost", () => {
  it("deploys once, runs codegen, isolates 4 workers, supports snapshots/loadFixture/time/matchers and redeploy", async () => {
    const dir = makeProject();
    let host;
    try {
      host = await startHost({ root: dir });
      assert.ok(host.handle.control.startsWith("http://127.0.0.1:"));
      assert.equal(host.handle.networkId, "development");
      assert.deepEqual(host.handle.chains, [0, 1]);
      assert.ok(host.handle.namespace && host.handle.namespace.startsWith("n_"), `expected principal ns, got ${host.handle.namespace}`);
      assert.ok(existsSync(join(dir, "src/pact/counter.ts")), "codegen wrote src/pact/counter.ts");
      assert.ok(existsSync(join(dir, "src/pact/index.ts")), "codegen wrote src/pact/index.ts");

      const ns = host.handle.namespace;

      // Lease 4 isolated workers in parallel.
      const sessions = await Promise.all(
        ["1", "2", "3", "4"].map((id) => createWorkerSession(host.handle, id, { runtime })),
      );
      const urls = new Set(sessions.map((s) => s.lease.url));
      assert.equal(urls.size, 4, "each worker gets its own isolated loopback port");

      // Run 4 concurrent worker mutations and verify zero cross-worker leakage.
      await Promise.all(
        sessions.map(async (session, idx) => {
          const ctx = createTestFixtures(session);
          const delta = (idx + 1) * 10;
          const res = await execAndPoll(ctx, ctx.accounts.alice, `(${ns}.counter.bump "k" ${delta})`);
          assert.equal(matchToSucceed(res).pass, true, matchToSucceed(res).message());
          assert.equal(matchToEmit(res, `${ns}.counter.INCREMENTED`, ["k", BigInt(delta)]).pass, true);
          assert.equal(matchToEmit(res, `${ns}.counter.INCREMENTED`, ["k", 999n]).pass, false);

          const val = await readLocal(ctx, `(${ns}.counter.get-value "k")`);
          assert.equal(matchToSucceed(val).pass, true);
          assert.equal(val.result.data, BigInt(delta));
        }),
      );

      // Re-leasing worker 1 reverts it cleanly back to base.
      const s1 = await createWorkerSession(host.handle, "1", { runtime });
      const ctx = createTestFixtures(s1);
      assert.equal(getActiveNetwork().url, s1.lease.url);
      const resetVal = await readLocal(ctx, `(${ns}.counter.get-value "k")`);
      assert.equal(resetVal.result.data, 0n);

      // Matchers: toFail checks Pact failures cleanly.
      const bad = await readLocal(ctx, `(/ 1 0)`);
      assert.equal(matchToFail(bad).pass, true);
      assert.equal(matchToFail(bad, /div by zero/i).pass, true, matchToFail(bad, /div by zero/i).message());
      assert.equal(matchToFail(bad, "unrelated error").pass, false);

      // Per-test isolation: 10 shuffled iterations with snapshot/revert leave zero state behind.
      for (let i = 0; i < 10; i++) {
        const snap = await ctx.snapshot.take();
        const r = await execAndPoll(ctx, ctx.accounts.alice, `(${ns}.counter.bump "iso" ${i + 1})`);
        assert.equal(matchToSucceed(r).pass, true);
        const after = await readLocal(ctx, `(${ns}.counter.get-value "iso")`);
        assert.equal(after.result.data, BigInt(i + 1));
        await ctx.snapshot.revert(snap);
        const reverted = await readLocal(ctx, `(${ns}.counter.get-value "iso")`);
        assert.equal(reverted.result.data, 0n);
      }

      // loadFixture runs callback once and fast-forwards on subsequent calls!
      let fixtureRuns = 0;
      const seeded = defineFixture("seeded-counter", async (fctx) => {
        fixtureRuns += 1;
        const r = await execAndPoll(fctx, fctx.accounts.alice, `(${ns}.counter.bump "fx" 42)`);
        assert.equal(matchToSucceed(r).pass, true);
        return { initial: 42n };
      });
      const baseSnap = await ctx.snapshot.take();
      const first = await ctx.snapshot.loadFixture(seeded);
      assert.equal(first.initial, 42n);
      assert.equal(fixtureRuns, 1);
      // Mutate past fixture, revert to base, then reload fixture without re-running!
      await execAndPoll(ctx, ctx.accounts.alice, `(${ns}.counter.bump "fx" 100)`);
      assert.equal((await readLocal(ctx, `(${ns}.counter.get-value "fx")`)).result.data, 142n);
      await ctx.snapshot.revert(baseSnap);
      assert.equal((await readLocal(ctx, `(${ns}.counter.get-value "fx")`)).result.data, 0n);
      const second = await ctx.snapshot.loadFixture(seeded);
      assert.equal(second.initial, 42n);
      assert.equal(fixtureRuns, 1, "loadFixture must use snapshot replay rather than re-running");
      assert.equal((await readLocal(ctx, `(${ns}.counter.get-value "fx")`)).result.data, 42n);
      await ctx.snapshot.revert(baseSnap);

      // Time travel + client clock sync + revert restores clock!
      const tSnap = await ctx.snapshot.take();
      const beforeMs = ctx.time.now();
      const afterMs = await ctx.time.advance(86400);
      assert.ok(afterMs >= beforeMs + 86000 * 1000, `expected +1d advance: ${beforeMs} -> ${afterMs}`);
      // A tx built with the advanced client clock must still be accepted by the chain!
      const futureTx = await execAndPoll(ctx, ctx.accounts.alice, `(${ns}.counter.bump "future" 7)`);
      assert.equal(matchToSucceed(futureTx).pass, true, matchToSucceed(futureTx).message());
      await ctx.time.mine(2);
      await ctx.snapshot.revert(tSnap);
      assert.ok(Math.abs(ctx.time.now() - Date.now()) < 10_000, "clock offset reverted with snapshot");

      // accounts.create funds a fresh keypair account.
      const charlie = await ctx.accounts.create("charlie", { chain: "0", fund: "50.0" });
      assert.ok(charlie.account.startsWith("k:"));
      const bal = await readLocal(ctx, `(coin.get-balance "${charlie.account}")`);
      assert.equal(matchToSucceed(bal).pass, true);
      const balText =
        typeof bal.result.data === "object" && bal.result.data !== null && "decimal" in bal.result.data
          ? bal.result.data.decimal
          : String(bal.result.data);
      assert.equal(balText, "50.0");

      // Redeploy after contract edit upgrades the base and updates newly leased workers.
      writeFileSync(join(dir, "pact/counter.pact"), COUNTER_V2);
      const redeployed = await host.redeploy();
      assert.equal(redeployed.revision, 2);
      const s1v2 = await createWorkerSession(host.handle, "1", { runtime });
      assert.equal(s1v2.lease.generation, 2);
      const ctxV2 = createTestFixtures(s1v2);
      const ver = await readLocal(ctxV2, `(${ns}.counter.get-version)`);
      assert.equal(ver.result.data, 2n);
    } finally {
      await host?.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("vitest plugin wires globalSetup, setupFiles, Node alias and virtual:pact-toolbox/network", () => {
    const plugin = pactToolbox({ isolation: "test", chains: "pair" });
    assert.equal(plugin.name, "pact-toolbox-vitest");
    const cfg = plugin.config({});
    assert.equal(cfg.test.globalSetup.length, 1);
    assert.equal(cfg.test.setupFiles.length, 1);
    assert.equal(cfg.resolve?.alias["@pact-toolbox/wasm"], "@pact-toolbox/node");
    const resolved = plugin.resolveId("virtual:pact-toolbox/network");
    assert.equal(resolved, "\0virtual:pact-toolbox/network");
    const code = plugin.load(resolved);
    assert.ok(code && code.includes("getActiveNetwork"));
  });

  it("rstest preset wires globalSetup, setupFiles, Node alias and virtual:pact-toolbox/network", () => {
    const preset = withPactToolbox({ isolation: "test", chains: "pair" });
    assert.equal(preset.globalSetup.length, 1);
    assert.equal(preset.setupFiles.length, 1);
    assert.equal(preset.plugins.length, 1);
    assert.ok(preset.tools.rspack.resolve.alias["virtual:pact-toolbox/network"].includes("getActiveNetwork"));
  });
});
