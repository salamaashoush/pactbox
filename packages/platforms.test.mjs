import assert from "node:assert/strict";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

import { PLATFORMS, assemblePlatformPackages, verifyBinaryHeader } from "./platforms.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const licensePath = join(here, "../LICENSE");

const MAGIC = {
  macho: Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0]),
  elf: Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0, 0, 0, 0]),
  pe: Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0, 0, 0, 0]),
};

function currentSuffix() {
  const key = `${process.platform}-${process.arch}`;
  const found = PLATFORMS.find((p) => `${p.os[0]}-${p.cpu[0]}` === key);
  return found?.suffix;
}

describe("multi-platform native addon packaging", () => {
  test("verifyBinaryHeader accepts valid headers and rejects wrong-OS binaries", () => {
    const dir = mkdtempSync(join(tmpdir(), "pactbox-hdr-"));
    try {
      const elf = join(dir, "linux.node");
      const macho = join(dir, "darwin.node");
      const pe = join(dir, "win.node");
      const tiny = join(dir, "tiny.node");
      writeFileSync(elf, MAGIC.elf);
      writeFileSync(macho, MAGIC.macho);
      writeFileSync(pe, MAGIC.pe);
      writeFileSync(tiny, Buffer.from([0x7f, 0x45]));

      verifyBinaryHeader(elf, "elf");
      verifyBinaryHeader(macho, "macho");
      verifyBinaryHeader(pe, "pe");

      assert.throws(() => verifyBinaryHeader(elf, "macho"), /expected macho, found ELF/);
      assert.throws(() => verifyBinaryHeader(macho, "elf"), /expected elf, found Mach-O/);
      assert.throws(() => verifyBinaryHeader(pe, "macho"), /expected macho, found PE/);
      assert.throws(() => verifyBinaryHeader(tiny, "elf"), /too small/);
      assert.throws(() => verifyBinaryHeader(join(dir, "missing.node"), "elf"), /Missing native addon/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("assemblePlatformPackages emits 5 platform manifests and validates binary headers", () => {
    const dir = mkdtempSync(join(tmpdir(), "pactbox-platforms-"));
    try {
      const addonsDir = join(dir, "napi");
      const distDir = join(dir, "dist");
      mkdirSync(addonsDir, { recursive: true });
      for (const p of PLATFORMS) {
        writeFileSync(join(addonsDir, `pactbox-toolchain-${p.target}.node`), MAGIC[p.format]);
      }

      const optDeps = assemblePlatformPackages({
        distDir,
        pkgPrefix: "@pactbox/toolchain",
        artifactPrefix: "pactbox-toolchain",
        binaryName: "toolchain.node",
        description: "Native toolchain addon for @pactbox/toolchain",
        version: "0.1.1",
        addonsDir,
        licensePath,
        repository: { type: "git", url: "git+https://github.com/salamaashoush/pactbox.git" },
        homepage: "https://salamaashoush.github.io/pactbox/",
        bugs: { url: "https://github.com/salamaashoush/pactbox/issues" },
      });

      assert.equal(Object.keys(optDeps).length, 5);
      for (const p of PLATFORMS) {
        const pkgName = `@pactbox/toolchain-${p.suffix}`;
        assert.equal(optDeps[pkgName], "0.1.1");
        const out = join(distDir, "platforms", p.suffix);
        const manifest = JSON.parse(readFileSync(join(out, "package.json"), "utf8"));
        assert.equal(manifest.name, pkgName);
        assert.deepEqual(manifest.os, p.os);
        assert.deepEqual(manifest.cpu, p.cpu);
        assert.equal(manifest.main, "./toolchain.node");
        assert.ok(existsSync(join(out, "toolchain.node")));
        assert.ok(existsSync(join(out, "LICENSE")));
        if (p.libc) {
          assert.deepEqual(manifest.libc, p.libc);
        } else {
          assert.equal(manifest.libc, undefined);
        }
      }

      // Putting a Linux ELF binary in the macOS arm64 slot must fail loudly.
      writeFileSync(join(addonsDir, "pactbox-toolchain-aarch64-apple-darwin.node"), MAGIC.elf);
      assert.throws(
        () =>
          assemblePlatformPackages({
            distDir: join(dir, "dist-bad"),
            pkgPrefix: "@pactbox/toolchain",
            artifactPrefix: "pactbox-toolchain",
            binaryName: "toolchain.node",
            description: "Native toolchain addon",
            version: "0.1.1",
            addonsDir,
            licensePath,
            repository: {},
            homepage: "",
            bugs: {},
          }),
        /expected macho, found ELF/,
      );
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("load-node resolves @pactbox/{node,toolchain}-<platform> when no local .node sits beside it", async (t) => {
    const suffix = currentSuffix();
    if (!suffix) {
      t.skip(`unsupported host ${process.platform}-${process.arch}`);
      return;
    }

    const rtSrc = join(here, "runtime/dist/node");
    const tcSrc = join(here, "toolchain/dist/node");
    if (!existsSync(join(rtSrc, "runtime.node")) || !existsSync(join(tcSrc, "toolchain.node"))) {
      t.skip("local runtime/toolchain dist/node addons not built");
      return;
    }

    const dir = mkdtempSync(join(tmpdir(), "pactbox-optdep-"));
    try {
      const scope = join(dir, "node_modules/@pactbox");
      mkdirSync(scope, { recursive: true });

      // Copy main packages WITHOUT their local .node binaries so load-node must use optionalDependencies.
      cpSync(rtSrc, join(scope, "node"), { recursive: true });
      rmSync(join(scope, "node/runtime.node"));
      mkdirSync(join(scope, `node-${suffix}`), { recursive: true });
      cpSync(join(rtSrc, "runtime.node"), join(scope, `node-${suffix}/runtime.node`));

      cpSync(tcSrc, join(scope, "toolchain"), { recursive: true });
      rmSync(join(scope, "toolchain/toolchain.node"));
      mkdirSync(join(scope, `toolchain-${suffix}`), { recursive: true });
      cpSync(join(tcSrc, "toolchain.node"), join(scope, `toolchain-${suffix}/toolchain.node`));

      const rt = await import(pathToFileURL(join(scope, "node/index.js")).href);
      assert.equal(typeof rt.hash, "function");
      assert.equal(rt.hash("hello").length, 43);

      const tc = await import(pathToFileURL(join(scope, "toolchain/index.js")).href);
      assert.equal(tc.runCli(["pact", "--version"]), 0);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
