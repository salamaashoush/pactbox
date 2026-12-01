import assert from "node:assert/strict";
import { existsSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distDir = join(here, "../dist");

describe("@pact-toolbox/wallet-ui framework-agnostic bundle", () => {
  it("emits elements.js, elements.d.ts, styles.css, and package.json", () => {
    for (const file of ["elements.js", "elements.d.ts", "styles.css", "package.json"]) {
      const full = join(distDir, file);
      assert.equal(existsSync(full), true, `missing ${file} in packages/wallet-ui/dist`);
      assert.ok(statSync(full).size > 0, `${file} should be non-empty`);
    }
  });

  it("exports all Shadow DOM mounters, Custom Elements registrar, and approval/unlock helpers", async () => {
    const mod = await import("../dist/elements.js");
    assert.equal(typeof mod.mountDevWallet, "function");
    assert.equal(typeof mod.mountConnectDialog, "function");
    assert.equal(typeof mod.mountAccountPicker, "function");
    assert.equal(typeof mod.registerWalletElements, "function");
    assert.equal(typeof mod.approveSigning, "function");
    assert.equal(typeof mod.requestUnlock, "function");
    assert.equal(mod.FUND_AMOUNT, "20.0");
  });
});
