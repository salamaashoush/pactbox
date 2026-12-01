import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import { migrateProject, migrateSource } from "../dist/migrate.js";

describe("@pact-toolbox/unplugin migrate codemod", () => {
  it("rewrites createPactTestEnv Vitest tests and flags unlisted deployContract calls", () => {
    const legacy = `import { beforeAll, afterAll, test, expect } from "vitest";
import { createPactTestEnv } from "@pact-toolbox/test";

let env = await createPactTestEnv();

beforeAll(async () => {
  await env.start();
  await env.client.deployContract("pact/todos.pact");
  await env.client.deployContract("extra/unlisted.pact");
});

afterAll(async () => {
  await env.stop();
});

test("creates a todo", async () => {
  const res = await env.client.read("todos.list");
  expect(res).toEqual([]);
});
`;
    const result = migrateSource("tests/todos.test.ts", legacy, ["todos.pact"]);
    assert.equal(result.changed, true);
    assert.ok(result.output.includes('import { test, expect } from "@pact-toolbox/vitest";'));
    assert.ok(!result.output.includes("createPactTestEnv"));
    assert.ok(!result.output.includes("env.start()"));
    assert.ok(!result.output.includes("env.stop()"));
    assert.ok(!result.output.includes('deployContract("pact/todos.pact")'));
    assert.ok(result.output.includes("TODO(pact-migrate)"));
    assert.ok(result.output.includes('deployContract("extra/unlisted.pact")'));
    assert.ok(result.output.includes('test("creates a todo", async ({ client, accounts }) =>'));
    assert.ok(result.output.includes('await client.read("todos.list")'));
  });

  it("rewrites Next.js curried withPactToolbox and flags removed subpaths", () => {
    const dir = mkdtempSync(join(tmpdir(), "pact-codemod-"));
    try {
      writeFileSync(
        join(dir, "next.config.mjs"),
        `import { withPactToolbox } from "@pact-toolbox/unplugin/next";
const nextConfig = { reactStrictMode: true };
export default withPactToolbox()(nextConfig);
`,
      );
      writeFileSync(
        join(dir, "legacy-rollup.js"),
        `import pact from "@pact-toolbox/unplugin/rollup";\nexport default pact();\n`,
      );

      const results = migrateProject({ root: dir });
      assert.equal(results.length, 2);

      const nextOut = readFileSync(join(dir, "next.config.mjs"), "utf8");
      assert.ok(nextOut.includes("export default withPactToolbox(nextConfig);"));

      const rollupOut = readFileSync(join(dir, "legacy-rollup.js"), "utf8");
      assert.ok(rollupOut.includes("TODO(pact-migrate): @pact-toolbox/unplugin/rollup was removed"));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
