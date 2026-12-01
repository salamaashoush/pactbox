import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rootRepo = join(here, "../../..");
const cliBin = join(here, "../dist/bin/create-pact-toolbox-app.mjs");
const toolchainEntry = pathToFileURL(join(rootRepo, "packages/toolchain/dist/node/index.js")).href;

// Create a small loader hook script so the spawned CLI resolves `@pact-toolbox/toolchain`
// directly to the workspace `dist/node` without needing npm install.
function runCliBin(args, cwd) {
  const hookDir = mkdtempSync(join(tmpdir(), "pact-cli-hook-"));
  const hookFile = join(hookDir, "resolve.mjs");
  writeFileSync(
    hookFile,
    `import { registerHooks } from "node:module";
registerHooks({
  resolve(specifier, ctx, next) {
    if (specifier === "@pact-toolbox/toolchain") {
      return { url: ${JSON.stringify(toolchainEntry)}, shortCircuit: true };
    }
    return next(specifier, ctx);
  },
});
`,
  );
  try {
    return spawnSync(process.execPath, ["--import", hookFile, cliBin, ...args], {
      cwd,
      encoding: "utf8",
    });
  } finally {
    rmSync(hookDir, { recursive: true, force: true });
  }
}

describe("create-pact-toolbox-app CLI", () => {
  it("prints version and help cleanly, and exits 2 with usage when name is missing", () => {
    const dir = mkdtempSync(join(tmpdir(), "pact-cpta-flags-"));
    try {
      const ver = runCliBin(["--version"], dir);
      assert.equal(ver.status, 0);
      assert.match(ver.stdout, /create-pact-toolbox-app \d+\.\d+\.\d+/);

      const help = runCliBin(["--help"], dir);
      assert.equal(help.status, 0);
      assert.match(help.stdout, /Usage: create-pact-toolbox-app <name>/);

      const missing = runCliBin([], dir);
      assert.equal(missing.status, 2);
      assert.match(missing.stderr, /missing project name/i);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("scaffolds both contracts-only and full dApp + vitest projects", () => {
    const dir = mkdtempSync(join(tmpdir(), "pact-cpta-scaffold-"));
    try {
      const contracts = runCliBin(["my-contracts", "--contracts"], dir);
      assert.equal(contracts.status, 0, contracts.stderr);
      assert.ok(existsSync(join(dir, "my-contracts/pact.toml")));
      assert.ok(existsSync(join(dir, "my-contracts/pact/my-contracts.pact")));

      const app = runCliBin(
        ["my-app", "--framework", "react", "--bundler", "vite", "--test", "vitest", "--no-install", "--no-git"],
        dir,
      );
      assert.equal(app.status, 0, app.stderr);
      assert.ok(existsSync(join(dir, "my-app/pact.toml")));
      assert.ok(existsSync(join(dir, "my-app/vite.config.ts")));
      assert.ok(existsSync(join(dir, "my-app/vitest.config.ts")));
      const testSrc = readFileSync(join(dir, "my-app/tests/my-app.test.ts"), "utf8");
      assert.ok(testSrc.includes("client.send"), "template test uses real client.send API");
      assert.ok(testSrc.includes("client.local"), "template test uses real client.local API");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
