import assert from "node:assert/strict";
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distDir = join(here, "../dist");

describe("@pactbox/wallet-ui framework-agnostic bundle", () => {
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

  it("fetches the phone sheet and the pairing code only when they are needed", () => {
    const read = (file) => readFileSync(join(distDir, file), "utf8");
    const refs = (source, pattern) => [...source.matchAll(pattern)].map((match) => match[1]);
    const STATIC = /from\s*"\.\/([^"]+)"/g;
    const DYNAMIC = /import\(\s*"\.\/([^"]+)"\s*\)/g;
    const loaded = new Set(["index.js"]);
    for (const file of loaded) for (const next of refs(read(file), STATIC)) loaded.add(next);
    const onDemand = [...loaded].flatMap((file) => refs(read(file), DYNAMIC));
    for (const part of ["responsive-overlay-sheet", "qr-svg"]) {
      assert.equal([...loaded].some((file) => file.startsWith(part)), false, `${part} loads with the entry`);
      assert.ok(onDemand.some((file) => file.startsWith(part)), `${part} is not loaded on demand`);
    }
  });

  it("exports the Shadow DOM mounters and Custom Elements registrar from the production entry", async () => {
    const mod = await import("@pactbox/wallet-ui");
    assert.equal(typeof mod.mountConnectDialog, "function");
    assert.equal(typeof mod.mountConnectButton, "function");
    assert.equal(mod.mountAccountPicker, undefined);
    assert.equal(typeof mod.registerWalletElements, "function");
    assert.equal(typeof mod.createWalletTheme, "function");
  });

  it("keeps the development wallet out of the production entry", async () => {
    const mod = await import("@pactbox/wallet-ui");
    assert.equal(mod.mountDevWallet, undefined);
    assert.equal(mod.mountDevWalletOverlay, undefined);
    assert.equal(mod.approveSigning, undefined);
    const source = readFileSync(join(distDir, "index.js"), "utf8");
    assert.doesNotMatch(source, /@pactbox\/dev-wallet/);
    assert.doesNotMatch(readFileSync(join(distDir, "index.d.ts"), "utf8"), /dev-wallet|@barqjs/);
  });

  it("exports the dev wallet panel, approval and unlock helpers from ./dev", async () => {
    const mod = await import("@pactbox/wallet-ui/dev");
    assert.equal(typeof mod.mountDevWallet, "function");
    assert.equal(typeof mod.mountDevWalletOverlay, "function");
    assert.equal(typeof mod.registerDevWalletElement, "function");
    assert.equal(typeof mod.approveSigning, "function");
    assert.equal(typeof mod.approveExternalSigning, "function");
    assert.equal(typeof mod.requestConnection, "function");
    assert.equal(typeof mod.requestUnlock, "function");
    assert.equal(mod.FUND_AMOUNT, "20.0");
  });

  it("resolves theme presets and a preset with overrides", async () => {
    const mod = await import("@pactbox/wallet-ui");
    for (const name of ["default", "midnight", "kadena", "emerald", "violet", "minimal"]) {
      assert.ok(mod.WALLET_THEME_PRESETS[name], `missing preset ${name}`);
      assert.equal(mod.createWalletTheme(name).preset, name);
    }
    const resolved = mod.createWalletTheme({
      preset: "midnight",
      accentColor: "#ec4899",
      radius: "lg",
      fontFamily: "Inter, sans-serif",
    });
    assert.equal(resolved.mode, "dark");
    assert.equal(resolved.base, "mist");
    assert.equal(resolved.radius, "lg");
    assert.equal(resolved.accentColor, "#ec4899");
    assert.equal(resolved.fontFamily, "Inter, sans-serif");
    assert.equal(resolved.tokens.dark.background, "#090d16");
  });
});
