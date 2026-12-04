import assert from "node:assert/strict";
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distDir = join(here, "../dist");

describe("@pact-toolbox/wallet-ui framework-agnostic bundle", () => {
  it("emits index.js, dev.js, their declarations, and package.json", () => {
    for (const file of ["index.js", "index.d.ts", "dev.js", "dev.d.ts", "package.json"]) {
      const full = join(distDir, file);
      assert.equal(existsSync(full), true, `missing ${file} in packages/wallet-ui/dist`);
      assert.ok(statSync(full).size > 0, `${file} should be non-empty`);
    }
  });

  it("carries its stylesheet once per module", () => {
    for (const file of ["index.js", "dev.js"]) {
      const source = readFileSync(join(distDir, file), "utf8");
      const declared = /^const __PACT_WALLET_UI_CSS__ = ("(?:[^"\\]|\\.)*");/.exec(source);
      assert.ok(declared, `${file} declares its stylesheet first`);
      const sheet = declared[1];
      assert.ok(sheet.length > 10_000, `${file}'s stylesheet is the compiled one`);
      assert.equal(source.indexOf(sheet, declared[0].length), -1, `${file} holds its stylesheet twice`);
    }
  });

  it("exports the Shadow DOM mounters and Custom Elements registrar from the production entry", async () => {
    const mod = await import("@pact-toolbox/wallet-ui");
    assert.equal(typeof mod.mountConnectDialog, "function");
    assert.equal(typeof mod.mountAccountPicker, "function");
    assert.equal(typeof mod.registerWalletElements, "function");
    assert.equal(typeof mod.createWalletTheme, "function");
    assert.equal(typeof mod.buildWalletThemeCss, "function");
  });

  it("keeps the development wallet out of the production entry", async () => {
    const mod = await import("@pact-toolbox/wallet-ui");
    assert.equal(mod.mountDevWallet, undefined);
    assert.equal(mod.approveSigning, undefined);
    const source = readFileSync(join(distDir, "index.js"), "utf8");
    assert.doesNotMatch(source, /@pact-toolbox\/dev-wallet/);
    assert.doesNotMatch(readFileSync(join(distDir, "index.d.ts"), "utf8"), /dev-wallet|@barqjs/);
  });

  it("exports the dev wallet panel, approval and unlock helpers from ./dev", async () => {
    const mod = await import("@pact-toolbox/wallet-ui/dev");
    assert.equal(typeof mod.mountDevWallet, "function");
    assert.equal(typeof mod.registerDevWalletElement, "function");
    assert.equal(typeof mod.approveSigning, "function");
    assert.equal(typeof mod.approveExternalSigning, "function");
    assert.equal(typeof mod.requestConnection, "function");
    assert.equal(typeof mod.requestUnlock, "function");
    assert.equal(mod.FUND_AMOUNT, "20.0");
  });

  it("resolves theme presets and generates scoped custom token CSS", async () => {
    const mod = await import("@pact-toolbox/wallet-ui");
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
