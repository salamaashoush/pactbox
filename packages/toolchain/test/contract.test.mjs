// One contract for both toolchain packages: run with PACT_TOOLCHAIN set to
// a built package directory (dist/wasm or dist/node).

import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { describe, test } from "node:test";
import { pathToFileURL } from "node:url";

const dir = process.env.PACT_TOOLCHAIN;
assert.ok(dir, "PACT_TOOLCHAIN names the package directory to test");
const tc = await import(pathToFileURL(join(dir, "index.js")).href);
const devWalletPkg = await import(pathToFileURL(join(dir, "../../..", "dev-wallet/dist/index.js")).href);
const dwNative = await devWalletPkg.loadNative();

const MODULE = `
(module counter GOV
  (defcap GOV () true)
  (defschema row count:integer)
  (deftable counts:{row})
  (defun bump:integer (key:string)
    (with-default-read counts key { 'count: 0 } { 'count := c }
      (write counts key { 'count: (+ c 1) })
      (+ c 1)))
)
(create-table counts)
`;

const SCRIPT = `
(begin-tx)
(load "counter.pact")
(commit-tx)
(begin-tx)
(expect "first bump" 1 (counter.bump "a"))
(expect "second bump" 2 (counter.bump "a"))
(expect-failure "a key must be a string" (counter.bump 1))
(commit-tx)
`;

const SENDER00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
const SENDER00_SECRET = "251a920c403ae8c8f65f59142316af3c82b631fba46ddea92ee8c95035bd2898";

/** The KIP-15 request a wallet answers for `commands`. */
function quicksignOf(commands) {
  return JSON.stringify({
    commandSigDatas: commands.map((c) => ({ cmd: c.cmd, sigs: c.sigs.map((s) => ({ pubKey: s.pubKey, sig: null })) })),
  });
}

/** `commands` with the signatures of a wallet's KIP-15 `response` placed. */
function signedBy(commands, response) {
  const { responses } = JSON.parse(response);
  return commands.map((c, i) => ({ ...c, sigs: responses[i].commandSigData.sigs }));
}

function scaffoldedProject() {
  const p = new tc.Playground();
  for (const file of tc.scaffold("todos")) {
    p.setFile(file.path, file.contents.replace('chains = "petersen"', "chains = 2"));
  }
  return p;
}

describe("REPL, checker, formatter and utilities", () => {
  test("runs scripts, units, eval and transcendentals", () => {
    const p = new tc.Playground();
    p.setFile("counter.pact", MODULE);
    p.setFile("main.repl", SCRIPT);
    assert.deepEqual([...p.files()].sort(), ["counter.pact", "main.repl"]);

    const run = p.runScript("main.repl");
    assert.equal(run.ok, true);
    assert.equal(run.tests.length, 3);
    assert.equal(run.tests[0].name, "first bump");
    assert.ok(run.tests.every((t) => t.passed));
    const counter = run.coverage.find((file) => file.path === "counter.pact");
    assert.deepEqual(counter.functions, { hit: 1, total: 2 });
    assert.deepEqual(counter.lines, { hit: 4, total: 6 });
    assert.equal(counter.lineStates.find((line) => line.line === 2).state, "uncovered");
    assert.equal(counter.lineStates.find((line) => line.line === 7).state, "covered");

    const unit = p.runUnit("main.repl", 6);
    assert.equal(unit.ok, true);
    assert.deepEqual(unit.tests.map((t) => t.name), ["second bump"]);

    const evalRes = p.eval('(counter.bump "a")');
    assert.equal(evalRes.ok, true);
    assert.equal(evalRes.output.at(-1).text, "3");

    const math = p.eval("[(sqrt 2.0) (exp 1) (ln 10) (^ 2.0 0.5) (log 10 1000)]");
    assert.equal(math.ok, true);
    assert.ok(math.output[0].text.startsWith("[1.4142135623730951454746218587388284504413604736328125"));
    assert.ok(math.output[0].text.endsWith(" 3]"));

    p.reset();
    p.removeFile("counter.pact");
    assert.deepEqual(p.files(), ["main.repl"]);
  });

  test("checks types, formats, outlines, lists tests and reads builtin docs", () => {
    const p = new tc.Playground();
    const diags = p.check("bad.pact", '(module m G (defcap G () true) (defun f:integer () "doc" "s"))');
    assert.ok(diags.some((d) => d.kind === "type"));

    const fmt = tc.format("(defun f ()  (+ 1   2))", true, 80);
    assert.ok("text" in fmt);
    assert.equal(tc.format(fmt.text, true, 80).text, fmt.text);
    assert.ok("error" in tc.format("(defun", true, 80));

    const units = tc.listTests("main.repl", SCRIPT);
    assert.ok(units.length > 0);

    const mods = tc.outline('(namespace "free")\n(module token GOV\n  (defcap GOV () true)\n)\n');
    assert.equal(mods[0].name, "free.token");
    assert.equal(mods[0].defs[0].name, "GOV");

    assert.equal(tc.isIncomplete("(+ 1"), true);
    assert.equal(tc.isIncomplete("(+ 1 2)"), false);
    assert.ok(tc.builtinDoc("+").length > 0);
    assert.equal(tc.builtinDoc("no-such-builtin-name"), null);
    assert.ok(tc.builtinPages().length > 50);

    const k = tc.keygen();
    assert.equal(k.publicKey.length, 64);
    assert.equal(k.secretKey.length, 64);
    assert.equal(tc.sumDecimals(["99999999.99991524", "110000000.0", "0.00000001"]), "209999999.99991525");
    assert.equal(tc.sumDecimals(["1.0", "x"]), null);
    assert.equal(tc.networks()[0].id, "testnet06");
    assert.equal(tc.networks()[1].id, "mainnet01");
    assert.ok(tc.version().length > 0);
    assert.equal(tc.takePanic(), null);
    assert.throws(() => tc.scaffold("1todos"), tc.ToolchainError);
  });
});

describe("language server", () => {
  test("handles initialize, didOpen, idle diagnostics and hover", () => {
    const lsp = new tc.LanguageServer();
    const init = lsp.handle({ jsonrpc: "2.0", id: 1, method: "initialize", params: { capabilities: {} } });
    assert.equal(init[0].result.capabilities.hoverProvider, true);
    lsp.handle({ jsonrpc: "2.0", method: "initialized", params: {} });
    const uri = "file:///playground/counter.pact";
    lsp.handle({
      jsonrpc: "2.0",
      method: "textDocument/didOpen",
      params: { textDocument: { uri, languageId: "pact", version: 1, text: MODULE } },
    });
    const pub = lsp.idle();
    assert.ok(pub.some((m) => m.method === "textDocument/publishDiagnostics"));
    const hover = lsp.handle(
      JSON.stringify({
        jsonrpc: "2.0",
        id: 2,
        method: "textDocument/hover",
        params: { textDocument: { uri }, position: { line: 6, character: 6 } },
      }),
    );
    assert.equal(hover[0].id, 2);
    assert.equal(typeof hover[0].result.contents, "object");
  });
});

describe("in-process network, deploy, codegen and dev wallet", () => {
  test("plan, deploy, inspect modules, surface, table rows and codegen", () => {
    const p = scaffoldedProject();
    const setup = p.deploySetup();
    assert.ok(setup.networks.some((n) => n.kind === "local" && n.usable));

    const planned = p.plan("");
    assert.ok(planned.outcomes.every((o) => ["planned", "deferred", "skipped"].includes(o.status)));
    assert.equal(p.describe(0, "todos.todos"), null);

    const deployed = p.deploy("");
    assert.equal(deployed.ok, true);
    assert.ok(p.describe(0, "todos.todos").hash);
    assert.ok(p.modules(0).modules.includes("todos.todos"));

    const surface = p.surface(0, "coin");
    assert.equal(surface.checked, true);
    assert.equal(surface.governance.capability, "coin.GOVERNANCE");
    assert.equal(
      surface.defs.find((d) => d.name === "get-balance").signature,
      "(account:string) -> decimal",
    );

    const rows = p.rows(0, "coin", "coin-table", 1, 2);
    assert.ok(rows.total >= 10);
    assert.equal(rows.rows.length, 2);

    const generated = p.codegen();
    assert.deepEqual(generated.errors, []);
    assert.ok(generated.files["todos.ts"].includes("@pact-toolbox/wasm"));
    assert.ok(generated.files["index.ts"].includes("export { todos }"));

    const nodeGen = p.codegen({ runtime: "node" });
    assert.ok(nodeGen.files["todos.ts"].includes("@pact-toolbox/node"));

    p.resetNetwork();
    assert.equal(p.describe(0, "todos.todos"), null);
  });

  test("wallet-signed deploy, calls, faucet and network gate", () => {
    const p = scaffoldedProject();
    const wallet = new dwNative.DevWallet("development");
    const dev = p.devAccounts();
    assert.deepEqual(dev.chains, [0, 1]);
    wallet.holdDevAccounts(dev.accounts);

    let halt = p.deployBegin("");
    let signed = 0;
    while (!("done" in halt)) {
      assert.equal(halt.sign.chains.length, 2);
      assert.equal(halt.sign.commands.length, 2);
      const request = quicksignOf(halt.sign.commands);
      const review = wallet.review(request);
      assert.equal(review.length, 2);
      assert.ok(review.every((r) => r.verdict === "silent"));
      signed += 1;
      const commands = signedBy(
        halt.sign.commands,
        wallet.sign(
          request,
          review.map(() => true),
        ),
      );
      halt = p.deployAnswer({ ok: true, commands });
    }
    assert.ok(signed > 0);
    assert.equal(halt.done.ok, true);

    const declined = scaffoldedProject();
    declined.devAccounts();
    let refused = declined.deployBegin("");
    while (!("done" in refused)) refused = declined.deployAnswer({ ok: false, error: "declined in the test" });
    assert.equal(refused.done.ok, false);
    assert.ok(refused.done.outcomes.some((o) => o.status === "failed" && o.detail.includes("declined in the test")));
    declined.free();

    const baseReq = {
      chain: 0,
      module: "coin",
      function: "transfer",
      args: ["sender00", "sender01", "1"],
      sender: "sender00",
      gasLimit: 2000,
      signers: [
        {
          public: SENDER00,
          caps: [
            { name: "coin.GAS", args: [] },
            { name: "coin.TRANSFER", args: ["sender00", "sender01", "1"] },
          ],
        },
      ],
    };
    const sim = p.call({ ...baseReq, mode: "simulate" });
    assert.equal(sim.shown.value, '"Write succeeded"');
    const built = p.call({ ...baseReq, mode: "build" });
    assert.equal(built.command.sigs[0].sig, null);
    const [signedCommand] = signedBy([built.command], wallet.sign(quicksignOf([built.command]), [true]));
    const forged = { ...signedCommand, cmd: signedCommand.cmd.replaceAll("sender01", "sender02") };
    assert.throws(() => p.submit(built.command, forged), /hash|another command/);
    assert.throws(() => p.submit(built.command, built.command), /did not sign/);
    const sent = p.submit(built.command, signedCommand);
    assert.equal(sent.result.result.status, "success");
    assert.equal(sent.shown.gas, sim.shown.gas);
    assert.equal(sent.shown.requestKey, sent.result.reqKey);
    assert.equal(typeof sent.shown.blockHeight, "number");

    const polled = p.poll(0, [sent.result.reqKey]);
    assert.equal(polled[sent.result.reqKey].result.status, "success");

    const funded = p.fund(1, `k:${SENDER00}`, SENDER00, "20.0");
    assert.equal(funded.result.result.status, "success");

    assert.throws(() => wallet.allowNetwork("mainnet01", true), /mainnet01/);
    wallet.allowNetwork("testnet06", true);

    // Sealing and unlocking a real keystore record (uses full Argon2id).
    const record = dwNative.sealKey("tester", SENDER00_SECRET, "correct horse");
    const info = dwNative.keyRecord(record);
    assert.equal(info.name, "tester");
    assert.equal(info.public, SENDER00);
    assert.throws(() => wallet.unlock(record, "wrong"));
    const opened = wallet.unlock(record, "correct horse");
    assert.equal(opened.public, SENDER00);

    // Playground.local() runs a Pact request locally without mutating chain state.
    const localYaml = [
      'code: "(coin.get-balance \\"sender00\\")"',
      "publicMeta:",
      '  chainId: "0"',
      "  sender: sender00",
      "  gasLimit: 2000",
      "  gasPrice: 0.00000001",
      "  ttl: 600",
      "signers:",
      `  - public: ${SENDER00}`,
      "    caps:",
      "      - name: coin.GAS",
      "        args: []",
      "networkId: development",
    ].join("\n");
    const localRes = p.local(localYaml, false);
    assert.equal(localRes.result.status, "success");
    const preflightRes = p.local(localYaml, true);
    assert.equal(preflightRes.result.status, "success");

    // Explicit free() is safe and idempotent on both wasm and node.
    p.free();
    p.free();
    const lsp = new tc.LanguageServer();
    lsp.free();
    lsp.free();
  });

  test("remote surface, call builder, quicksign verifier, and sans-I/O remote deploy", () => {
    const p = new tc.Playground();
    const remoteManifest = [
      "[project]",
      'name = "demo"',
      'namespace = "demo"',
      'contracts = ["demo.pact"]',
      "",
      "[keysets.admin]",
      'keys = ["admin"]',
      'pred = "keys-all"',
      "",
      "[networks.testnet]",
      'network-id = "testnet06"',
      'url = "https://api.testnet06.chainweb.com"',
      "chains = [0]",
      'namespace = { principal = "admin" }',
      `gas-payer = { account = "k:${SENDER00}", signer = "admin" }`,
      'signers.admin = { keystore = "admin" }',
    ].join("\n");
    const remoteContract = [
      "(module demo GOVERNANCE",
      '  (defcap GOVERNANCE () (enforce-keyset "demo.admin"))',
      "  (defun add:integer (a:integer b:integer) (+ a b))",
      ")",
    ].join("\n");
    p.setFile("pact.toml", remoteManifest);
    p.setFile("demo.pact", remoteContract);

    // Without wallet key, remote network is usable but signer reports missing key.
    let setup = p.deploySetup();
    const remoteNet = setup.networks.find((n) => n.name === "testnet");
    assert.ok(remoteNet && remoteNet.kind === "remote" && remoteNet.usable);
    assert.equal(remoteNet.networkId, "testnet06");
    assert.deepEqual(remoteNet.chains, [0]);
    assert.ok(setup.signers.testnet[0].error !== null);

    // After registering wallet key, signer resolves cleanly.
    p.setSignerKeys({ admin: SENDER00 });
    setup = p.deploySetup();
    assert.equal(setup.signers.testnet[0].public, SENDER00);
    assert.equal(setup.signers.testnet[0].error, null);

    // surfaceFromSource + buildRemoteCall + verifySigned + shownResult work without devnet.
    const surface = p.surfaceFromSource("free.demo", "hash123", remoteContract, null);
    assert.equal(surface.name, "free.demo");
    assert.ok(surface.defs.some((d) => d.name === "add" && d.kind === "defun"));

    const built = p.buildRemoteCall(
      {
        chain: 0,
        module: "free.demo",
        function: "add",
        args: ["2", "3"],
        mode: "build",
        sender: `k:${SENDER00}`,
        signers: [{ public: SENDER00, caps: [{ name: "coin.GAS", args: [] }] }],
      },
      remoteContract,
      "testnet06",
      1_700_000_000_000,
      null,
    );
    assert.equal(built.call, "(free.demo.add 2 3)");
    assert.equal(JSON.parse(built.command.cmd).networkId, "testnet06");
    assert.deepEqual(built.command.sigs, [{ pubKey: SENDER00, sig: null }]);

    const wallet = new dwNative.DevWallet("testnet06");
    wallet.allowNetwork("testnet06", true);
    const sealed = dwNative.sealKey("admin", SENDER00_SECRET, "pass");
    wallet.unlock(sealed, "pass");
    const [signedCall] = signedBy([built.command], wallet.sign(quicksignOf([built.command]), [true]));
    const verified = p.verifySigned(built.command, signedCall);
    assert.equal(verified.hash, built.command.hash);
    assert.equal(verified.sigs[0].sig, signedCall.sigs[0].sig);
    assert.throws(() => p.verifySigned(built.command, built.command), /did not sign/);

    const shown = p.shownResult(
      JSON.stringify({
        gas: 42,
        result: { status: "success", data: { int: 5 } },
        reqKey: verified.hash,
        logs: "wsATyGqckuIvlm89hhd2j4t6RMkCrcwJe_oeCYr7Th8",
        metaData: null,
        continuation: null,
        txId: null,
      }),
    );
    assert.equal(shown.value, "5");
    assert.equal(shown.gas, 42);

    // Sans-I/O remote deploy dry-run yields a local probe request first.
    const request = { network: "testnet", chains: [0], genesis: "genesis0", dryRun: true, nowMs: 1_700_000_000_000 };
    const halt = p.remoteDeployBegin(request);
    assert.ok("need" in halt);
    assert.equal(halt.need.kind, "local");
    assert.equal(halt.need.chain, 0);
    assert.equal(JSON.parse(halt.need.command.cmd).networkId, "testnet06");

    // The chains a node serves replace the network's own.
    const served = p.remoteDeployBegin({ ...request, chains: [3] });
    assert.ok("need" in served);
    assert.equal(served.need.chain, 3);
    p.free();
  });
});

const isNodeAddon = basename(dir) === "node";

describe("test networks", () => {
  test("lease forks of the deployed project apart from the node, with their own clock and snapshots", () => {
    const p = scaffoldedProject();
    const now = Date.UTC(2026, 11, 1);
    const lease = p.testLease("1", now);
    assert.equal(lease.networkId, "development");
    assert.deepEqual(lease.capabilities, { snapshot: true, time: true, mine: true });
    assert.equal(lease.generation, 1);
    assert.ok(lease.accounts.some((a) => a.name === "alice"));
    const snap = p.testRequest("1", "POST", "/dev/snapshot", "{}", now);
    assert.equal(snap.status, 200);
    const time = p.testRequest("1", "POST", "/dev/time", '{"advance":60}', now);
    assert.ok(JSON.parse(time.body).time >= (now + 60_000) * 1000, time.body);
    assert.equal(p.testRequest("1", "POST", "/dev/revert", snap.body, now).status, 200);
    assert.equal(p.testRequest("1", "GET", "/dev/snapshot", null, now).status, 405);
    assert.equal(p.describe(0, "todos.todos"), null, "the node never sees the tests' deploy");
    assert.throws(() => p.testRequest("2", "POST", "/dev/snapshot", "{}", now), tc.ToolchainError);
  });
});

describe("Node-only toolchain exports and WASM guards", () => {
  test("runCli, projectInfo, and startHost behave properly for target", async () => {
    if (!isNodeAddon) {
      assert.throws(() => tc.runCli(["pact", "--version"]), tc.ToolchainError);
      assert.throws(() => tc.projectInfo("."), tc.ToolchainError);
      await assert.rejects(() => tc.startHost({ root: "." }), tc.ToolchainError);
      return;
    }

    assert.equal(tc.runCli(["pact", "--version"]), 0);

    const root = mkdtempSync(join(tmpdir(), "pact-tc-contract-"));
    try {
      for (const file of tc.scaffold("demo")) {
        const target = join(root, file.path);
        const contents = file.contents.replace('chains = "petersen"', "chains = 2");
        if (file.path.includes("/")) {
          const { mkdirSync } = await import("node:fs");
          const { dirname } = await import("node:path");
          mkdirSync(dirname(target), { recursive: true });
        }
        writeFileSync(target, contents);
      }

      const info = tc.projectInfo(root);
      assert.equal(info.name, "demo");
      assert.ok(Array.isArray(info.devSecrets) && info.devSecrets.length > 0);
      assert.ok(Object.values(info.networks).some((n) => n.local));

      const host = await tc.startHost({ root, chains: "2" });
      try {
        assert.ok(host.handle.control.startsWith("http://127.0.0.1:"));
        assert.equal(host.handle.chains.length, 2);
        const redep = await host.redeploy();
        assert.ok(redep.revision >= 1);
      } finally {
        await host.close();
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
