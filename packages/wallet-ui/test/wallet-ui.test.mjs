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
    assert.equal(typeof mod.approveExternalSigning, "function");
    assert.equal(typeof mod.requestConnection, "function");
    assert.equal(typeof mod.requestUnlock, "function");
    assert.equal(typeof mod.createWalletTheme, "function");
    assert.equal(typeof mod.buildWalletThemeCss, "function");
    assert.equal(mod.FUND_AMOUNT, "20.0");
  });

  it("resolves theme presets and generates scoped custom token CSS", async () => {
    const mod = await import("../dist/elements.js");
    for (const name of ["default", "midnight", "kadena", "emerald", "violet", "minimal"]) {
      assert.ok(mod.WALLET_THEME_PRESETS[name], `missing preset ${name}`);
      const presetCss = mod.buildWalletThemeCss(name, ".pact-wallet-root");
      assert.ok(presetCss.length > 100, `expected CSS output for preset ${name}`);
    }
    const resolved = mod.createWalletTheme({
      preset: "midnight",
      accentColor: "#ec4899",
      radius: "lg",
      fontFamily: "Inter, sans-serif",
    });
    assert.equal(resolved.mode, "dark");
    assert.equal(resolved.surface, "glass");
    assert.equal(resolved.radius, "0.75rem");
    assert.equal(resolved.accentColor, "#ec4899");

    const css = mod.buildWalletThemeCss(resolved, ".pact-wallet-root");
    assert.match(css, /\.pact-wallet-root/);
    assert.match(css, /--primary:\s*#ec4899/);
    assert.match(css, /backdrop-filter:\s*blur/);
    assert.match(css, /Inter, sans-serif/);
  });
});
