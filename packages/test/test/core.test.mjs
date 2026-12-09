import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const testEntry = pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "../dist/index.js")).href;
const nodeRuntimeEntry = pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "../../runtime/dist/node/index.js")).href;
const toolchainEntry = pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "../../toolchain/dist/node/index.js")).href;
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "@pactbox/test") {
      return { url: testEntry, shortCircuit: true };
    }
    if (specifier === "@pactbox/node") {
      return { url: nodeRuntimeEntry, shortCircuit: true };
    }
    if (specifier === "@pactbox/toolchain") {
      return { url: toolchainEntry, shortCircuit: true };
    }
    return nextResolve(specifier, context);
  },
});

const runtime = await import("../../runtime/dist/node/index.js");
const {
  advanceTime,
  createTestFixtures,
  createWorkerSession,
  defineFixture,
  getActiveNetwork,
  matchToEmit,
  matchToFail,
  matchToSucceed,
  mineBlocks,
  pactMatchers,
  setTime,
  unavailableFixture,
} = await import("../dist/index.js");
const { TEST_TARGET_ENV, startHost, testTarget } = await import("../../toolchain/dist/node/index.js");
const { withPactbox } = await import("../../rstest/dist/preset.js");
const { pactbox } = await import("../../vitest/dist/plugin.js");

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

function makeProject(local = 'accounts = ["alice", "bob"]', deployer = "alice", namespace = '{ principal = "admin" }') {
  const dir = mkdtempSync(join(tmpdir(), "pactbox-test-"));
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
${local}
namespace = ${namespace}

[networks.local.signers]
deployer = { dev = "${deployer}" }
`,
  );
  writeFileSync(join(dir, "pact/counter.pact"), COUNTER_V1);
  return dir;
}

async function execAndPoll(ctx, account, code) {
  const signerKey = account.scheme?.startsWith("SLH-DSA") ? account.keysetKey : account.publicKey;
  const tx = runtime
    .exec(code)
    .signer(signerKey, [runtime.capability("coin.GAS")])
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

describe("@pactbox/test + @pactbox/toolchain startHost", () => {
  it("deploys once, runs codegen, isolates 4 workers, supports snapshots/loadFixture/time/matchers and redeploy", async () => {
    const dir = makeProject();
    let host;
    try {
      host = await startHost({ root: dir });
      assert.ok(host.handle.control.startsWith("http://127.0.0.1:"));
      assert.equal(host.handle.networkId, "development");
      assert.deepEqual(host.handle.capabilities, { snapshot: true, time: true, mine: true });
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

      // Generated EventMatcher on a bound namespace picks up active worker bindings automatically in toEmit!
      const generatedCounterDesc = JSON.parse(
        /}>\((".*")\);\n$/s.exec(readFileSync(join(dir, "src/pact/counter.ts"), "utf8"))[1],
      );
      const counterMod = runtime.defineModule(generatedCounterDesc);
      const boundSnap = await ctx.snapshot.take();
      const boundBump = await execAndPoll(ctx, ctx.accounts.alice, `(${ns}.counter.bump "bound" 5)`);
      assert.equal(matchToEmit(boundBump, counterMod.event.INCREMENTED, ["bound", 5n]).pass, true);
      assert.equal(pactMatchers.toEmit(boundBump, counterMod.event.INCREMENTED, ["bound", 5n]).pass, true);
      await ctx.snapshot.revert(boundSnap);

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

      // accounts.create, accounts.balance, accounts.fund, and accounts.transfer work end-to-end.
      const charlie = await ctx.accounts.create("charlie", { chain: "0", fund: "50.0" });
      assert.ok(charlie.account.startsWith("k:"));
      assert.equal(await ctx.accounts.balance(charlie, "0"), "50.0");
      assert.equal(await ctx.accounts.balance(charlie.account, "1"), null);

      const funded = await ctx.accounts.fund(charlie, { chain: "0", amount: "25.0" });
      assert.equal(matchToSucceed(funded).pass, true, matchToSucceed(funded).message());
      assert.equal(await ctx.accounts.balance(charlie, "0"), "75.0");

      const zeroAcct = await ctx.accounts.create("zero-user", { chain: "0", fund: "0" });
      assert.equal(await ctx.accounts.balance(zeroAcct, "0"), "0.0");

      const xfer = await ctx.accounts.transfer({
        from: charlie,
        to: zeroAcct,
        amount: "12.5",
        chain: "0",
      });
      assert.equal(matchToSucceed(xfer).pass, true, matchToSucceed(xfer).message());
      assert.equal(await ctx.accounts.balance(zeroAcct, "0"), "12.5");

      // time.set(Date) and snapshot.release() work cleanly.
      const setSnap = await ctx.snapshot.take();
      const targetDate = new Date(Date.now() + 3_600_000);
      const settledMs = await ctx.time.set(targetDate);
      assert.ok(Math.abs(settledMs - targetDate.getTime()) < 5_000);
      await ctx.snapshot.revert(setSnap);
      assert.equal(await ctx.snapshot.release(setSnap), true);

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

  it("leases q: accounts on a post-quantum network, deployed and signed with SLH-DSA keys", async () => {
    // The ns contract makes principal namespaces for k: and w: keysets
    // only, so a q: deployer's project takes a namespace by its name.
    const dir = makeProject(
      'post-quantum = true\naccounts = ["alice", { name = "carol", scheme = "SLH-DSA-SHA2-128s" }]',
      "carol",
      '"home"',
    );
    let host;
    try {
      host = await startHost({ root: dir });
      const ns = host.handle.namespace;
      const session = await createWorkerSession(host.handle, "pq", { runtime });
      const ctx = createTestFixtures(session);
      const { carol } = ctx.accounts;
      assert.equal(carol.scheme, "SLH-DSA-SHA2-128s");
      assert.equal(carol.account, `q:${carol.publicKey}`);
      assert.equal(carol.keysetKey, `q${carol.publicKey}`);
      const bumped = await execAndPoll(ctx, carol, `(${ns}.counter.bump "pq" 3)`);
      assert.equal(matchToSucceed(bumped).pass, true, matchToSucceed(bumped).message());

      const dave = await ctx.accounts.create("dave", { chain: "0", fund: "10.0", scheme: "SLH-DSA-SHA2-256s" });
      assert.ok(dave.account.startsWith("q:"), dave.account);
      const byDave = await execAndPoll(ctx, dave, `(${ns}.counter.bump "dave" 1)`);
      assert.equal(matchToSucceed(byDave).pass, true, matchToSucceed(byDave).message());

      const ed = await ctx.accounts.create("ed", { chain: "0", fund: "10.0", scheme: "ED448" });
      assert.equal(ed.scheme, "ED448");
      assert.equal(ed.publicKey.length, 114);
      assert.equal(ed.keysetKey.length, 64);
      assert.equal(ed.account, `k:${ed.keysetKey}`);
      const byEd = await execAndPoll(ctx, ed, `(${ns}.counter.bump "ed448" 5)`);
      assert.equal(matchToSucceed(byEd).pass, true, matchToSucceed(byEd).message());
      const xfer = await ctx.accounts.transfer({ from: ed, to: ctx.accounts.alice, amount: "1.0", chain: "0" });
      assert.equal(matchToSucceed(xfer).pass, true, matchToSucceed(xfer).message());
    } finally {
      await host?.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("matchers handle generated EventMatchers, qualified names, deepEqual edge cases, circular refs and stateful regexes", () => {
    const coinDesc = JSON.parse(
      /}>\((".*")\);\n$/s.exec(
        readFileSync(new URL("../../../crates/pactbox-codegen/tests/golden/coin.ts", import.meta.url), "utf8"),
      )[1],
    );
    const coin = runtime.defineModule(coinDesc);

    const resultWithEvents = {
      result: { status: "success", data: "Write succeeded" },
      events: [
        { name: "TRANSFER", module: "coin", moduleHash: "h1", params: ["k:a", "k:b", { decimal: "2.5" }] },
        { name: "TRANSFER", module: "other", moduleHash: "h2", params: ["x", "y", { decimal: "1.0" }] },
      ],
    };

    // Real generated EventMatcher (`coin.event.TRANSFER`) works directly with matchToEmit!
    assert.equal(matchToEmit(resultWithEvents, coin.event.TRANSFER).pass, true);
    assert.equal(matchToEmit(resultWithEvents, coin.event.TRANSFER, ["k:a", "k:b", "2.5"]).pass, true);
    assert.equal(matchToEmit(resultWithEvents, coin.event.TRANSFER, ["k:a", "k:b", "9.9"]).pass, false);

    // EventMatcher receives matcher-context / explicit bindings in toEmit and matchToEmit.
    const seenBindings = [];
    const bindingAwareMatcher = {
      name: "INCREMENTED",
      match(events, bindings) {
        seenBindings.push(bindings);
        const ns = bindings?.home;
        if (!ns) return [];
        return events.filter((e) => e.module === `${ns}.counter` && e.name === "INCREMENTED").map((e) => e.params);
      },
    };
    const boundEventRes = {
      result: { status: "success", data: 10n },
      events: [{ name: "INCREMENTED", module: "n_bound123.counter", moduleHash: "h3", params: ["k", 10n] }],
    };
    assert.equal(
      pactMatchers.toEmit.call({ bindings: { home: "n_bound123" } }, boundEventRes, bindingAwareMatcher, ["k", 10n]).pass,
      true,
    );
    assert.equal(
      matchToEmit(boundEventRes, bindingAwareMatcher, ["k", 10n], undefined, { home: "n_bound123" }).pass,
      true,
    );
    assert.deepEqual(seenBindings, [{ home: "n_bound123" }, { home: "n_bound123" }]);

    // Module-qualified descriptor does NOT falsely match another module's same-named event.
    const onlyOther = {
      result: { status: "success", data: true },
      events: [{ name: "TRANSFER", module: "other", params: ["x", "y"] }],
    };
    assert.equal(matchToEmit(onlyOther, "coin.TRANSFER").pass, false);
    assert.equal(matchToEmit(onlyOther, { module: "coin", name: "TRANSFER" }).pass, false);
    assert.equal(matchToEmit(onlyOther, "TRANSFER").pass, true);

    // deepEqual edge cases & asymmetric matchers.
    const edgeRes = {
      result: { status: "success", data: true },
      events: [
        { name: "E", module: "m", params: [[1], { a: undefined }, new Date(1000)] },
      ],
    };
    assert.equal(matchToEmit(edgeRes, "m.E", [{ 0: 1 }, { a: undefined }, new Date(1000)]).pass, false);
    assert.equal(matchToEmit(edgeRes, "m.E", [[1], { b: undefined }, new Date(1000)]).pass, false);
    assert.equal(matchToEmit(edgeRes, "m.E", [[1], { a: undefined }, new Date(2000)]).pass, false);
    assert.equal(matchToEmit(edgeRes, "m.E", [[1], { a: undefined }, new Date(1000)]).pass, true);
    const anyDate = { asymmetricMatch: (v) => v instanceof Date };
    assert.equal(matchToEmit(edgeRes, "m.E", [[1], { a: undefined }, anyDate]).pass, true);

    // Stateful /g RegExp in matchToFail succeeds reliably on repeated calls.
    const failedRes = { result: { status: "failure", error: { message: "division by zero" } } };
    const globalRe = /division/g;
    assert.equal(matchToFail(failedRes, globalRe).pass, true);
    assert.equal(matchToFail(failedRes, globalRe).pass, true);

    // Circular object does not crash formatter.
    const circ = {};
    circ.self = circ;
    const out = pactMatchers.toSucceed(circ);
    assert.equal(out.pass, false);
    assert.ok(out.message().includes("[Circular]"));
  });

  it("protocol helpers validate arguments and mineBlocks asks every chain in one POST", async () => {
    await assert.rejects(() => advanceTime("http://x", -5), RangeError);
    await assert.rejects(() => advanceTime("http://x", Number.NaN), RangeError);
    await assert.rejects(() => setTime("http://x", -1), RangeError);
    await assert.rejects(() => mineBlocks("http://x", 0, [0]), RangeError);
    await assert.rejects(() => mineBlocks("http://x", 1, []), RangeError);

    const calls = [];
    await mineBlocks("http://x", 5, [0, 1, 2], async (url, init) => {
      calls.push({ url, body: JSON.parse(init.body) });
      return new Response("{}", { status: 200 });
    });
    assert.deepEqual(calls, [{ url: "http://x/make-blocks", body: { 0: 5, 1: 5, 2: 5 } }]);
  });

  it("skips time and snapshot fixtures where the network does not give them", () => {
    const all = { snapshot: true, time: true, mine: true };
    const none = { snapshot: false, time: false, mine: false };
    assert.equal(unavailableFixture(all, "development", "time"), undefined);
    assert.equal(unavailableFixture(all, "development", "snapshot"), undefined);
    assert.match(unavailableFixture(none, "testnet06", "time"), /`time` needs time and mine control.*testnet06/);
    assert.match(unavailableFixture(none, "testnet06", "snapshot"), /`snapshot` needs snapshot control/);
    assert.match(unavailableFixture({ ...all, mine: false }, "x", "time"), /needs mine control/);
  });

  it("the test target: pact test's env over the plugin's options over [test]", () => {
    const dir = makeProject();
    try {
      writeFileSync(
        join(dir, "pact.toml"),
        `${readFileSync(join(dir, "pact.toml"), "utf8")}
[test]
network = "local"
node = "http://127.0.0.1:1848"
`,
      );
      assert.deepEqual(testTarget(dir, {}, {}), { network: "local", node: "http://127.0.0.1:1848" });
      assert.deepEqual(testTarget(dir, { node: "http://127.0.0.1:9999" }, {}), {
        network: "local",
        node: "http://127.0.0.1:9999",
      });
      const env = { [TEST_TARGET_ENV]: JSON.stringify({ node: "http://127.0.0.1:1" }) };
      assert.deepEqual(testTarget(dir, { node: "http://127.0.0.1:9999" }, env), {
        network: "local",
        node: "http://127.0.0.1:1",
      });
      const plugin = pactbox({ root: dir });
      assert.equal(plugin.config({}).test.fileParallelism, false, "a devnet target runs files one at a time");
      const preset = withPactbox({ root: dir });
      assert.deepEqual(preset.pool, { maxWorkers: 1 });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("vitest plugin wires globalSetup, setupFiles, Node alias and full virtual:pactbox/network", () => {
    const dir = makeProject();
    const plugin = pactbox({ isolation: "test", chains: "pair", root: dir });
    assert.equal(plugin.name, "pactbox-vitest");
    const cfg = plugin.config({});
    rmSync(dir, { recursive: true, force: true });
    assert.equal(cfg.test.fileParallelism, undefined, "forked local networks run files in parallel");
    assert.equal(cfg.test.globalSetup.length, 1);
    assert.equal(cfg.test.setupFiles.length, 1);
    assert.equal(cfg.resolve?.alias["@pactbox/wasm"], "@pactbox/node");
    const resolved = plugin.resolveId("virtual:pactbox/network");
    assert.equal(resolved, "\0virtual:pactbox/network");
    const code = plugin.load(resolved);
    assert.ok(code && code.includes("getActiveNetwork"));
    assert.ok(code.includes("export const chains"));
    assert.ok(code.includes("export const accounts"));
    assert.ok(code.includes("export const onDeployed"));
    assert.ok(code.includes("getPrototypeOf"));
  });

  it("rstest preset writes real .pact/rstest/network.mjs file and wires Node alias", () => {
    const dir = makeProject();
    try {
      const preset = withPactbox({ root: dir, isolation: "test", chains: "pair" });
      assert.equal(preset.globalSetup.length, 1);
      assert.equal(preset.setupFiles.length, 1);
      assert.equal(preset.plugins.length, 1);
      const aliasTarget = preset.tools.rspack.resolve.alias["virtual:pactbox/network"];
      assert.ok(!aliasTarget.startsWith("data:"), "rstest must write a real file, not a data: URI");
      assert.ok(existsSync(aliasTarget));
      const contents = readFileSync(aliasTarget, "utf8");
      assert.ok(contents.includes("getActiveNetwork"));
      assert.ok(contents.includes("export const chains"));
      assert.ok(contents.includes("export const onDeployed"));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
