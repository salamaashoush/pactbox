import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { registerHooks } from "node:module";
import { setTimeout as sleep } from "node:timers/promises";
import { describe, it } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rootRepo = join(here, "../../..");
const runtimeEntry = pathToFileURL(join(rootRepo, "packages/runtime/dist/node/index.js")).href;
const toolchainEntry = pathToFileURL(join(rootRepo, "packages/toolchain/dist/node/index.js")).href;
const pactBin = join(rootRepo, "packages/toolchain/dist/node/bin/pact.mjs");

// Resolve workspace `@pactbox/*` imports directly to built `dist/` folders.
// Note: `@pactbox/runtime` intentionally does NOT exist and MUST NOT be shimmed here.
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "@pactbox/node" || specifier === "@pactbox/wasm") {
      return { url: runtimeEntry, shortCircuit: true };
    }
    if (specifier === "@pactbox/toolchain") {
      return { url: toolchainEntry, shortCircuit: true };
    }
    return nextResolve(specifier, context);
  },
});

const unplugin = await import("../dist/index.js");
const viteAdapter = await import("../dist/vite.js");
const rsbuildAdapter = await import("../dist/rsbuild.js");
const rspackAdapter = await import("../dist/rspack.js");
const webpackAdapter = await import("../dist/webpack.js");
const nextAdapter = await import("../dist/next.js");
const webpackCore = await import("../dist/webpack-core.js");
const toolchain = await import("@pactbox/toolchain");

class FakeReplacement {
  constructor(resourceRegExp, newResource) {
    this.resourceRegExp = resourceRegExp;
    this.newResource = newResource;
  }
  apply(compiler) {
    (compiler.replaced ??= []).push(this);
  }
}
const fakeBundler = { NormalModuleReplacementPlugin: FakeReplacement };

function replacementFor(plugins, request) {
  return plugins.find((p) => p instanceof FakeReplacement && p.resourceRegExp.test(request))?.newResource;
}

function makeSampleProject() {
  const dir = mkdtempSync(join(tmpdir(), "pact-unplugin-test-"));
  writeFileSync(
    join(dir, "pact.toml"),
    `[project]
name = "counter"
namespace = "counter"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[codegen]
out = "src/pact"
runtime = "wasm"

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = 1
port = 0
genesis = "development"
accounts = ["alice", "bob"]
namespace = "counter"

[networks.local.signers]
deployer = { dev = "alice" }

[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
chains = [0]
namespace = "free"
gas-payer = { account = "k:0000000000000000000000000000000000000000000000000000000000000000", signer = "deployer" }

[networks.testnet.signers]
deployer = { env = "DEPLOYER_SECRET_KEY", public = "0000000000000000000000000000000000000000000000000000000000000000" }
`,
  );
  mkdirSync(join(dir, "pact"), { recursive: true });
  writeFileSync(
    join(dir, "pact/counter.pact"),
    `(namespace "counter")
(module counter "counter.admin"
  (defschema row value:integer)
  (deftable counts:{row})
  (defun read-count:integer ()
    (with-default-read counts "n" { "value": 0 } { "value" := v } v))
  (defun bump:integer ()
    (let ((next (+ 1 (read-count))))
      (write counts "n" { "value": next })
      next))
)
(if (read-msg "upgrade") "upgraded" (create-table counts))
`,
  );
  return dir;
}

// A Vite dev server's process: the plugin's `configureServer` starts `pact dev`,
// then the host either exits as Vite does or stays until it is killed.
const viteHostScript = `
const [vite, root, pactBin, exit] = process.argv.slice(1);
const { pactbox } = await import(vite);
const plugin = pactbox({ root, pactBin, log: () => {} });
await plugin.configureServer({ config: { root }, hot: { send: () => {} } });
console.log("ready");
if (exit === "exit") process.exit(0);
setInterval(() => {}, 1000);
`;

function startViteHost(dir, exit) {
  const host = spawn(
    process.execPath,
    [
      "--import",
      join(rootRepo, "packages/wallet/test/resolve-workspace.mjs"),
      "--input-type=module",
      "-e",
      viteHostScript,
      pathToFileURL(join(here, "../dist/vite.js")).href,
      dir,
      pactBin,
      exit,
    ],
    { stdio: ["ignore", "pipe", "inherit"] },
  );
  const ready = new Promise((resolve, reject) => {
    host.stdout.on("data", (d) => {
      if (String(d).includes("ready")) resolve(JSON.parse(readFileSync(join(dir, ".pact/dev.lock"), "utf8")).pid);
    });
    host.on("exit", (code) => reject(new Error(`vite host exited with ${code} before pact dev was ready`)));
  });
  return { host, ready };
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function exitsWithin(pid, ms) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (!alive(pid)) return true;
    await sleep(50);
  }
  return false;
}

describe("@pactbox/unplugin", () => {
  it("runs pact dev via toolchain bin, reuses lock, handles edits/errors, and passes all 5 bundler adapter checks", async () => {
    const dir = makeSampleProject();
    let session = null;
    try {
      const info = toolchain.projectInfo(dir);
      assert.equal(info.name, "counter");
      assert.ok(info.devSecrets.length >= 12, "includes 10 genesis + alice/bob secrets");
      const leakedSecret = info.devSecrets[0];

      // 1. Start live `pact dev` via Vite configureServer (which calls ensureDevSession).
      const prevVitest = process.env.VITEST;
      delete process.env.VITEST;
      try {
        // Check inert behavior when VITEST is set.
        process.env.VITEST = "true";
        const inert = viteAdapter.pactbox({ root: dir });
        assert.equal(inert.name, "pactbox:inert-under-vitest");
        assert.equal(inert.configureServer, undefined);
        delete process.env.VITEST;

        const hotErrors = [];
        const invalidated = [];
        let closeCb = null;
        const vitePlugin = viteAdapter.pactbox({ root: dir, pactBin, log: () => {} });
        const ssrCfg = vitePlugin.config?.({ root: dir }, { command: "serve", mode: "development" });
        assert.equal(ssrCfg?.environments, undefined, "Vite reads no per-environment alias");
        assert.equal(ssrCfg?.build?.target, "es2022", "@pactbox/wasm needs top-level await");
        assert.deepEqual(ssrCfg?.optimizeDeps?.exclude, ["@pactbox/wasm", "@pactbox/dev-wallet"]);
        assert.deepEqual(vitePlugin.configEnvironment?.("ssr", {}), { resolve: { noExternal: ["@pactbox/wasm"] } });
        assert.deepEqual(vitePlugin.configEnvironment?.("worker", { consumer: "server" }), {
          resolve: { noExternal: ["@pactbox/wasm"] },
        });
        assert.equal(vitePlugin.configEnvironment?.("client", {}), undefined);
        const resolving = (consumer) => ({
          environment: { config: { consumer } },
          resolve: async (source, importer, options) => ({ id: `/resolved/${source}`, importer, options }),
        });
        assert.deepEqual(await vitePlugin.resolveId?.call(resolving("server"), "@pactbox/wasm", "/app/src/main.ts"), {
          id: "/resolved/@pactbox/node",
          importer: "/app/src/main.ts",
          options: { skipSelf: true },
        });
        assert.equal(vitePlugin.resolveId?.call(resolving("client"), "@pactbox/wasm", "/app/src/main.ts"), undefined);
        const userTargetCfg = vitePlugin.config?.(
          { root: dir, build: { target: "esnext" } },
          { command: "build", mode: "production" },
        );
        assert.equal(userTargetCfg?.build, undefined, "a target the user set stays");

        await vitePlugin.configureServer?.({
          config: { root: dir },
          moduleGraph: {
            getModuleById: (id) => ({ id }),
            invalidateModule: (mod) => invalidated.push(mod.id),
          },
          hot: { send: (payload) => hotErrors.push(payload) },
          httpServer: { once: (_ev, cb) => (closeCb = cb) },
        });

        // Codegen must exist right after configureServer resolves.
        assert.ok(readFileSync(join(dir, "src/pact/counter.ts"), "utf8").includes("readCount"));

        // Attach from a second caller: reuses session without spawning duplicate.
        session = await unplugin.ensureDevSession({ root: dir, pactBin, log: () => {} });
        assert.ok(session.endpoint.startsWith("http://127.0.0.1:"));

        // Vite dev virtual modules: network has public accounts only (NO secrets!), exports graphql/explorer & scheme/keysetKey,
        // and dev-wallet awaits holdDevAccounts before injecting the provider.
        assert.equal(vitePlugin.resolveId?.("virtual:pactbox/network"), "\0virtual:pactbox/network");
        const devNetSrc = vitePlugin.load?.call({ environment: { mode: "dev" } }, "\0virtual:pactbox/network");
        assert.ok(devNetSrc?.includes("http://127.0.0.1:"));
        assert.ok(devNetSrc?.includes("alice"));
        assert.ok(devNetSrc?.includes("export const graphql ="), "dev virtual network exports graphql");
        assert.ok(devNetSrc?.includes("export const explorer ="), "dev virtual network exports explorer");
        assert.ok(devNetSrc?.includes('"scheme":"ED25519"'), "dev public accounts preserve scheme");
        assert.ok(devNetSrc?.includes('"keysetKey":'), "dev public accounts preserve keysetKey");
        for (const s of info.devSecrets) {
          assert.ok(!devNetSrc?.includes(s), "virtual:pactbox/network must never include secret keys");
        }
        const devWalletSrc = vitePlugin.load?.call({ environment: { mode: "dev" } }, "\0virtual:pactbox/dev-wallet");
        assert.ok(devWalletSrc?.startsWith('"use client";'));
        assert.ok(devWalletSrc?.includes("/dev/events"));
        assert.ok(devWalletSrc?.includes('from "@pactbox/dev-wallet"'), "development builds mount the dev wallet");
        assert.ok(devWalletSrc?.includes("injectDevWalletProvider(wallet"));
        assert.ok(
          devWalletSrc.indexOf("await wallet.holdDevAccounts(devAccounts)") <
            devWalletSrc.indexOf("injectDevWalletProvider(wallet"),
          "holdDevAccounts must be awaited before injecting the provider so autoReconnect sees populated accounts",
        );
        assert.ok(
          info.devSecrets.some((s) => devWalletSrc?.includes(s)),
          "the dev wallet holds the local network's published development keys",
        );

        const htmlRes = vitePlugin.transformIndexHtml?.("<html><body></body></html>");
        assert.equal(htmlRes?.tags?.length, 1);
        assert.equal(htmlRes?.tags?.[0]?.attrs?.src, "/@id/__x00__virtual:pactbox/dev-wallet");

        // Edit contract -> verify deployed SSE event + regenerated TypeScript + moduleGraph invalidation.
        const deployedPromise = new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error("timed out waiting for deployed event")), 10_000);
          const unsub = session.onDeployed((ev) => {
            clearTimeout(t);
            unsub();
            resolve(ev);
          });
        });
        const updatedPact = readFileSync(join(dir, "pact/counter.pact"), "utf8").replace(
          "(defun read-count:integer ()",
          "(defun double-count:integer () (* 2 (read-count)))\n  (defun read-count:integer ()",
        );
        writeFileSync(join(dir, "pact/counter.pact"), updatedPact);
        const deployedEv = await deployedPromise;
        assert.ok(deployedEv.revision >= 2);
        assert.ok(readFileSync(join(dir, "src/pact/counter.ts"), "utf8").includes("doubleCount"));
        assert.ok(invalidated.includes("\0virtual:pactbox/network"));

        // Break contract syntax -> verify failed SSE reaches Vite hot error overlay,
        // and fixing the contract sends a full-reload to dismiss the overlay.
        writeFileSync(join(dir, "pact/counter.pact"), "(namespace \"counter\")\n(module counter (");
        const failDeadline = Date.now() + 10_000;
        while (hotErrors.length === 0 && Date.now() < failDeadline) {
          await new Promise((r) => setTimeout(r, 100));
        }
        assert.ok(hotErrors.length >= 1, "Vite error overlay must receive deploy failure");
        assert.equal(hotErrors[0].type, "error");

        const recoverPromise = new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error("timed out waiting for recovery deployed event")), 10_000);
          const unsub = session.onDeployed((ev) => {
            clearTimeout(t);
            unsub();
            resolve(ev);
          });
        });
        writeFileSync(join(dir, "pact/counter.pact"), updatedPact);
        await recoverPromise;
        assert.ok(
          hotErrors.some((p) => p.type === "full-reload"),
          "Vite must send full-reload on deployed after a failed event to dismiss the error overlay",
        );

        // 2. Vite production build (even with NODE_ENV=development!)
        const prevNodeEnv = process.env.NODE_ENV;
        process.env.NODE_ENV = "development";
        try {
          const viteProdMissing = viteAdapter.pactbox({ root: dir });
          viteProdMissing.config?.({ root: dir }, { command: "build", mode: "production" });
          assert.throws(
            () => viteProdMissing.load?.call({ environment: { mode: "build" } }, "\0virtual:pactbox/network"),
            /Production build requires a target network/,
          );

          const viteProdLocal = viteAdapter.pactbox({ root: dir, network: "local" });
          viteProdLocal.config?.({ root: dir }, { command: "build", mode: "production" });
          assert.throws(
            () => viteProdLocal.load?.call({ environment: { mode: "build" } }, "\0virtual:pactbox/network"),
            /Refusing to build a production bundle against local network/,
          );

          const viteProd = viteAdapter.pactbox({ root: dir, network: "testnet" });
          viteProd.config?.({ root: dir }, { command: "build", mode: "production" });
          const prodNetSrc = viteProd.load?.call({ environment: { mode: "build" } }, "\0virtual:pactbox/network");
          assert.ok(prodNetSrc?.includes("testnet06"));
          assert.ok(prodNetSrc?.includes("export const accounts = [];"));
          assert.ok(prodNetSrc?.includes("export const graphql = null;"));
          assert.ok(prodNetSrc?.includes("export const explorer = null;"));
          const prodWalletSrc = viteProd.load?.call({ environment: { mode: "build" } }, "\0virtual:pactbox/dev-wallet");
          assert.ok(prodWalletSrc?.includes("return null"));
          assert.ok(!prodWalletSrc?.includes("import "), "production builds import no development wallet code");
          for (const s of info.devSecrets) assert.ok(!prodWalletSrc?.includes(s));
          assert.equal(viteProd.transformIndexHtml?.("<html></html>")?.tags?.length, 0);

          // Clean bundle passes scan; forced secret key fails scan naming the file.
          assert.doesNotThrow(() =>
            viteProd.writeBundle?.({}, { "assets/app.js": { type: "chunk", fileName: "assets/app.js", code: "console.log('ok')" } }),
          );
          assert.throws(
            () =>
              viteProd.writeBundle?.(
                {},
                { "assets/leak.js": { type: "chunk", fileName: "assets/leak.js", code: `const k = "${leakedSecret}";` } },
              ),
            /assets\/leak\.js/,
          );
        } finally {
          if (prevNodeEnv === undefined) delete process.env.NODE_ENV;
          else process.env.NODE_ENV = prevNodeEnv;
        }

        // 3. Rsbuild adapter: dev preEntry injection + node SSR alias + prod processAssets scan.
        const rsDev = rsbuildAdapter.pluginPactbox({ root: dir, pactBin });
        let rsEnvAlias = null;
        let rsWebPreEntry = null;
        rsDev.setup({
          context: { rootPath: dir, action: "dev" },
          modifyEnvironmentConfig: (fn) => {
            const nodeOut = fn({ output: { target: "node" } }, { name: "ssr" });
            rsEnvAlias = nodeOut?.resolve?.alias;
            const webOut = fn({ output: { target: "web" } }, { name: "web" });
            rsWebPreEntry = webOut?.source?.preEntry;
          },
        });
        assert.ok(Array.isArray(rsWebPreEntry) && rsWebPreEntry.length === 1);
        assert.ok(rsWebPreEntry[0].endsWith("dev-wallet.mjs"));
        assert.equal(rsEnvAlias?.["@pactbox/wasm"], "@pactbox/node");

        const rsProd = rsbuildAdapter.pluginPactbox({ root: dir, network: "testnet" });
        let rsProdPlugins = [];
        rsProd.setup({
          context: { rootPath: dir, action: "build" },
          modifyRspackConfig: (fn) => {
            const out = fn({ plugins: [] }, { target: "web", rspack: fakeBundler });
            rsProdPlugins = out?.plugins ?? [];
          },
        });
        assert.equal(rsProdPlugins.length, 3);
        assert.ok(replacementFor(rsProdPlugins, "virtual:pactbox/network")?.endsWith("network.mjs"));
        assert.ok(replacementFor(rsProdPlugins, "virtual:pactbox/dev-wallet")?.endsWith("dev-wallet.mjs"));
        assert.equal(replacementFor(rsProdPlugins, "virtual:pactbox/network-extra"), undefined);
        const rsErrors = runMockCompilerScan(rsProdPlugins[2], "main.js", `const s = "${leakedSecret}";`);
        assert.equal(rsErrors.length, 1);
        assert.match(rsErrors[0].message, /main\.js/);

        // 4. Rspack & webpack adapters: dev entry prepend (string + descriptor map) + prod processAssets scan.
        for (const [label, factory] of [
          ["rspack", rspackAdapter.pactbox],
          ["webpack", webpackAdapter.pactbox],
        ]) {
          const devPlugin = factory({ root: dir, pactBin });
          const devCompiler = {
            context: dir,
            webpack: fakeBundler,
            options: { mode: "development", target: "web", entry: "./src/index.ts" },
            hooks: {},
          };
          devPlugin.apply(devCompiler);
          assert.ok(replacementFor(devCompiler.replaced, "virtual:pactbox/network")?.endsWith("network.mjs"));
          assert.ok(replacementFor(devCompiler.replaced, "virtual:pactbox/dev-wallet")?.endsWith("dev-wallet.mjs"));
          assert.ok(Array.isArray(devCompiler.options.entry), `${label} prepends dev-wallet to string entry`);
          assert.equal(devCompiler.options.entry.length, 2);

          const descCompiler = {
            context: dir,
            webpack: fakeBundler,
            options: {
              mode: "development",
              target: "web",
              entry: { main: { import: ["./src/main.ts"] } },
            },
            hooks: {},
          };
          devPlugin.apply(descCompiler);
          assert.equal(descCompiler.options.entry.main.import.length, 2);

          const prodPlugin = factory({ root: dir, network: "testnet" });
          const prodErrors = runMockCompilerScan(prodPlugin, `${label}-bundle.js`, `leak=${leakedSecret}`, {
            context: dir,
            mode: "production",
          });
          assert.equal(prodErrors.length, 1, `${label} production scan must catch leaked key`);
          assert.match(prodErrors[0].message, new RegExp(`${label}-bundle\\.js`));
        }

        // 5. Next.js adapter: dev attaches to running session (Turbopack + webpack aliases);
        //    PHASE_PRODUCTION_SERVER (`next start`) succeeds without requiring PACT_NETWORK;
        //    production build never starts a network and scans `.next/` via runAfterProductionCompile.
        const wrappedNextNoNet = nextAdapter.withPactbox({}, { root: dir });
        const nextServerStartCfg = await wrappedNextNoNet(nextAdapter.PHASE_PRODUCTION_SERVER);
        assert.ok(nextServerStartCfg && typeof nextServerStartCfg === "object");

        const wrappedNext = nextAdapter.withPactbox(
          async () => ({ reactStrictMode: true }),
          { root: dir, network: "testnet", pactBin },
        );
        const nextDevCfg = await wrappedNext(nextAdapter.PHASE_DEVELOPMENT_SERVER);
        assert.ok(nextDevCfg.turbopack?.resolveAlias?.["virtual:pactbox/network"]);
        assert.ok(nextDevCfg.turbopack?.resolveAlias?.["@pactbox/unplugin/next/dev-wallet"]);
        const nextServerWebpack = nextDevCfg.webpack?.({}, { isServer: true, dev: true, webpack: fakeBundler });
        assert.equal(nextServerWebpack?.resolve?.alias?.["@pactbox/wasm"], "@pactbox/node");
        assert.deepEqual(nextServerWebpack?.resolve?.extensionAlias?.[".js"], [".ts", ".tsx", ".js"]);
        assert.ok(replacementFor(nextServerWebpack?.plugins, "virtual:pactbox/network")?.endsWith("network.mjs"));

        const nextProdCfg = await wrappedNext(nextAdapter.PHASE_PRODUCTION_BUILD);
        assert.ok(readFileSync(join(dir, ".pact/next/network.mjs"), "utf8").includes("testnet06"));
        const nextDevWalletSrc = readFileSync(join(dir, ".pact/next/dev-wallet.mjs"), "utf8");
        assert.ok(nextDevWalletSrc.startsWith('"use client";'));
        assert.ok(nextDevWalletSrc.includes("return null"));
        const fakeNextDir = join(dir, ".next");
        mkdirSync(fakeNextDir, { recursive: true });
        writeFileSync(join(fakeNextDir, "server.js"), "export const ok = true;");
        await assert.doesNotReject(() =>
          nextProdCfg.compiler?.runAfterProductionCompile?.({ distDir: fakeNextDir, projectDir: dir }),
        );
        writeFileSync(join(fakeNextDir, "leaked.js"), `const secret = "${leakedSecret}";`);
        await assert.rejects(
          () => nextProdCfg.compiler?.runAfterProductionCompile?.({ distDir: fakeNextDir, projectDir: dir }),
          /leaked\.js/,
        );

        // 6. Close Vite dev server cleanly via httpServer close event.
        closeCb?.();
      } finally {
        if (prevVitest === undefined) delete process.env.VITEST;
        else process.env.VITEST = prevVitest;
      }
    } finally {
      await session?.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("the scan finds a secret as hex text in any case, as raw bytes, or either in base64, in any file", () => {
    const secret = "251a920c403ae8c8f65f59142316af3c82b631fba46ddea92ee8c95035bd2898";
    const raw = Buffer.from(secret, "hex");
    const wasm = (...parts) => Buffer.concat([Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]), ...parts]);
    const scan = (file, content) => () => unplugin.scanOutputsForDevSecrets([{ file, content }], [secret]);

    assert.throws(scan("runtime_bg.wasm", wasm(raw)), /prefix 251a920c\.\.\., as raw bytes\) in "runtime_bg\.wasm"/);
    assert.throws(scan("runtime_bg.wasm", wasm(Buffer.from(secret))), /as hex text\) in "runtime_bg\.wasm"/);
    assert.throws(scan("runtime.node", Buffer.concat([Buffer.alloc(9), raw])), /as raw bytes/);
    assert.throws(scan("chunk.js", `k="${secret.toUpperCase()}"`), /as hex text\) in "chunk\.js"/);
    assert.throws(scan("logo.png", new Uint8Array(wasm(raw))), /logo\.png/, "no extension is skipped");
    scan("runtime_bg.wasm", wasm(raw.subarray(0, 31), Buffer.from(secret.slice(0, 63))))();
    scan("empty.js", "")();

    for (const [source, of] of [
      [raw, "raw bytes"],
      [Buffer.from(secret), "hex text"],
    ]) {
      for (const lead of [0, 1, 2, 3, 4, 5]) {
        const asset = Buffer.concat([Buffer.alloc(lead, 0xfb), source, Buffer.alloc(lead + 1, 0xff)]);
        const url = asset.toString("base64url");
        assert.throws(
          scan("index.js", `const logo="data:image/png;base64,${asset.toString("base64")}"`),
          new RegExp(`as base64 of ${of}\\) in "index\\.js"`),
          `base64 of ${of} after ${lead} bytes`,
        );
        assert.throws(scan("index.js", `u="${url}"`), new RegExp(`as base64(url)? of ${of}\\)`), `base64url after ${lead}`);
      }
    }
    const near = Buffer.concat([Buffer.alloc(1), raw.subarray(0, 31), Buffer.from([raw[31] ^ 0xff])]);
    scan("index.js", `x="${near.toString("base64")}" y="${near.toString("base64url")}"`)();
    assert.throws(
      () => unplugin.scanOutputsForDevSecrets([], ["not-a-key"]),
      /not 64 hex digits/,
      "a malformed secret is an error, not a scan that matches nothing",
    );
    const slhDsa = "ab".repeat(64);
    assert.throws(
      () => unplugin.scanOutputsForDevSecrets([{ file: "pq.js", content: `k="${slhDsa}"` }], [slhDsa]),
      /leaked a development secret key \(prefix abababab\.\.\., as hex text\) in "pq\.js"/,
      "an SLH-DSA development secret is scanned for too",
    );

    const dir = mkdtempSync(join(tmpdir(), "pact-scan-"));
    try {
      mkdirSync(join(dir, "static/wasm"), { recursive: true });
      mkdirSync(join(dir, "cache"), { recursive: true });
      writeFileSync(join(dir, "static/wasm/app.wasm"), wasm(Buffer.alloc(64)));
      writeFileSync(join(dir, "cache/dev.pack"), raw);
      unplugin.scanDirectoryForDevSecrets(dir, [secret]);
      writeFileSync(join(dir, "static/wasm/leak.wasm"), wasm(raw));
      assert.throws(() => unplugin.scanDirectoryForDevSecrets(dir, [secret]), /static[\/\\]wasm[\/\\]leak\.wasm/);
      assert.throws(() => unplugin.scanDirectoryForDevSecrets(join(dir, "static/wasm/leak.wasm"), [secret]), /as raw bytes/);
      assert.throws(() => unplugin.scanDirectoryForDevSecrets(join(dir, "missing"), [secret]), /ENOENT/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }

    const plugin = webpackCore.createSecretScanPlugin("pactbox:test:scan", [secret]);
    assert.equal(runMockCompilerScan(plugin, "runtime_bg.wasm", wasm(raw)).length, 1, "webpack assets are scanned as bytes");
    assert.equal(runMockCompilerScan(plugin, "runtime_bg.wasm", wasm(Buffer.alloc(32))).length, 0);
  });

  for (const [exit, how] of [
    ["exit", "when the Vite process exits"],
    ["kill", "when the Vite process is killed"],
  ]) {
    it(`stops the pact dev it started ${how}`, async () => {
      const dir = makeSampleProject();
      const { host, ready } = startViteHost(dir, exit);
      let devPid = null;
      try {
        devPid = await ready;
        if (exit === "kill") host.kill("SIGKILL");
        assert.ok(await exitsWithin(devPid, 5_000), `pact dev (pid ${devPid}) outlived its Vite process`);
        assert.ok(!readdirSync(join(dir, ".pact")).includes("dev.lock"), "pact dev stopped cleanly");
      } finally {
        host.kill("SIGKILL");
        if (devPid !== null && alive(devPid)) process.kill(devPid, "SIGKILL");
        rmSync(dir, { recursive: true, force: true });
      }
    });
  }

  it("ensureDevSession handles missing binary cleanly without uncaught error events", async () => {
    const dir = makeSampleProject();
    try {
      await assert.rejects(
        () => unplugin.ensureDevSession({ root: dir, pactBin: "/nonexistent/pact-binary-xyz", log: () => {} }),
        /Failed to spawn/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("real Vite production build resolves virtual modules and rejects leaked dev secrets", async () => {
    const viteEntry = pathToFileURL(join(rootRepo, "playground/node_modules/vite/dist/node/index.js")).href;
    const { build } = await import(viteEntry);
    const dir = makeSampleProject();
    const info = toolchain.projectInfo(dir);
    try {
      writeFileSync(
        join(dir, "index.html"),
        '<!doctype html><html><body><script type="module" src="/main.js"></script></body></html>',
      );
      writeFileSync(
        join(dir, "main.js"),
        `import { network, accounts, onDeployed } from "virtual:pactbox/network";
import { PactDevWallet } from "virtual:pactbox/dev-wallet";
console.log(network.id, accounts.length, typeof onDeployed, PactDevWallet());
`,
      );
      const wasmEntry = join(rootRepo, "packages/runtime/dist/wasm/index.js");
      await build({
        root: dir,
        logLevel: "silent",
        resolve: {
          alias: {
            "@pactbox/wasm": wasmEntry,
          },
        },
        plugins: [viteAdapter.pactbox({ root: dir, network: "testnet" })],
        build: { outDir: join(dir, "dist-clean"), minify: false },
      });
      const emitted = readdirSync(join(dir, "dist-clean/assets"));
      assert.ok(
        emitted.some((f) => f.endsWith(".wasm")),
        `the runtime's wasm is emitted, and passed the scan: ${emitted.join(", ")}`,
      );

      // Past Vite's 4 KB inline limit, so the file is emitted rather than inlined as base64.
      writeFileSync(join(dir, "leak.wasm"), Buffer.concat([Buffer.alloc(8192), Buffer.from(info.devSecrets[0], "hex")]));
      writeFileSync(join(dir, "main.js"), `console.log(new URL("./leak.wasm", import.meta.url).href);\n`);
      await assert.rejects(
        () =>
          build({
            root: dir,
            logLevel: "silent",
            plugins: [viteAdapter.pactbox({ root: dir, network: "testnet" })],
            build: { outDir: join(dir, "dist-wasm-leak"), minify: false },
          }),
        /as raw bytes\) in "assets\/leak-[^"]*\.wasm"/,
      );

      // Now intentionally leak a dev secret into main.js and verify the Vite build fails!
      writeFileSync(
        join(dir, "main.js"),
        `import { network } from "virtual:pactbox/network";
console.log(network.id, ${JSON.stringify(info.devSecrets[0])});
`,
      );
      await assert.rejects(
        () =>
          build({
            root: dir,
            logLevel: "silent",
            resolve: {
              alias: {
                "@pactbox/wasm": wasmEntry,
              },
            },
            plugins: [viteAdapter.pactbox({ root: dir, network: "testnet" })],
            build: { outDir: join(dir, "dist-leak"), minify: false },
          }),
        /development secret key/i,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("renders interactive dev-wallet overlay with approval prompts when @pactbox/wallet-ui is available", () => {
    const devJson = {
      endpoint: "http://127.0.0.1:1848",
      explorer: "http://127.0.0.1:1848/explorer",
      "network-id": "development",
      chains: [0, 1],
      namespace: "n_test",
      accounts: [
        {
          name: "alice",
          account: "k:0000000000000000000000000000000000000000000000000000000000000001",
          public: "0000000000000000000000000000000000000000000000000000000000000001",
          secret: "1111111111111111111111111111111111111111111111111111111111111111",
          scheme: "ED25519",
          keysetKey: "0000000000000000000000000000000000000000000000000000000000000001",
        },
      ],
    };

    const fullSrc = unplugin.renderDevWalletModule("dev", devJson, {
      hasWalletUi: true,
      hasRuntime: true,
    });
    assert.ok(fullSrc.includes('import("@pactbox/wallet-ui/dev")'), "imports wallet-ui/dev lazily on the client");
    assert.ok(fullSrc.includes('import("@pactbox/wasm")'), "wires Chainweb balances/faucet when runtime is available");
    assert.ok(fullSrc.includes("mountDevWalletOverlay("), "mounts Shadow DOM approval & drawer overlay");
    assert.ok(fullSrc.includes("createDevWalletProvider("), "builds gated DevWalletProvider with overlay options");
    assert.ok(fullSrc.includes("interactive: true"), "interactive approvals enabled by default");
    assert.ok(fullSrc.includes("overlay: true"), "floating drawer enabled by default");
    assert.ok(fullSrc.includes("export const devChains = [0,1];"));
    assert.ok(fullSrc.includes('export const devExplorer = "http://127.0.0.1:1848/explorer";'));
    assert.ok(
      fullSrc.indexOf("await wallet.holdDevAccounts(devAccounts)") < fullSrc.indexOf("injectDevWalletProvider(provider"),
      "holds dev accounts before announcing the provider",
    );

    const silentOverlay = unplugin.renderDevWalletModule("dev", devJson, {
      hasWalletUi: true,
      hasRuntime: false,
      devWallet: { interactive: false, overlay: true },
    });
    assert.ok(silentOverlay.includes("interactive: false"));
    assert.ok(silentOverlay.includes("overlay: true"));
    assert.ok(!silentOverlay.includes('import("@pactbox/wasm")'));

    const headless = unplugin.renderDevWalletModule("dev", devJson, {
      hasWalletUi: true,
      hasRuntime: true,
      devWallet: { interactive: false, overlay: false },
    });
    assert.ok(!headless.includes("mountDevWalletOverlay"));
    assert.ok(headless.includes("injectDevWalletProvider(wallet"));

    const disabled = unplugin.renderDevWalletModule("dev", devJson, {
      hasWalletUi: true,
      hasRuntime: true,
      devWallet: false,
    });
    assert.ok(!disabled.includes("1111111111111111111111111111111111111111111111111111111111111111"));
    assert.ok(!disabled.includes("@pactbox/wallet-ui"));

    const prod = unplugin.renderDevWalletModule("prod", devJson, {
      hasWalletUi: true,
      hasRuntime: true,
    });
    assert.ok(!prod.includes("@pactbox/dev-wallet"));
    assert.ok(!prod.includes("@pactbox/wallet-ui"));
    assert.ok(!prod.includes("1111111111111111111111111111111111111111111111111111111111111111"));
  });
});

function runMockCompilerScan(plugin, fileName, content, extraOpts = {}) {
  const errors = [];
  const compiler = {
    context: extraOpts.context,
    webpack: fakeBundler,
    options: { mode: extraOpts.mode ?? "production", target: "web" },
    hooks: {
      thisCompilation: {
        tap(_name, fn) {
          fn({
            errors,
            hooks: {
              processAssets: {
                tap(_opts, assetFn) {
                  assetFn({ [fileName]: { source: () => content } });
                },
              },
            },
          });
        },
      },
    },
  };
  plugin.apply(compiler);
  return errors;
}
