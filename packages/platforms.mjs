// Shared native N-API platform table and multi-platform package assembler for
// `@pactbox/node` and `@pactbox/toolchain`. Validates every platform binary's
// magic header so a wrong-OS or wrong-architecture addon can never be shipped.

import { cpSync, existsSync, mkdirSync, openSync, readSync, closeSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const PLATFORMS = [
  {
    target: "aarch64-apple-darwin",
    suffix: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    format: "macho",
  },
  {
    target: "x86_64-apple-darwin",
    suffix: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    format: "macho",
  },
  {
    target: "x86_64-unknown-linux-gnu",
    suffix: "linux-x64-gnu",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["glibc"],
    format: "elf",
  },
  {
    target: "aarch64-unknown-linux-gnu",
    suffix: "linux-arm64-gnu",
    os: ["linux"],
    cpu: ["arm64"],
    libc: ["glibc"],
    format: "elf",
  },
  {
    target: "x86_64-pc-windows-msvc",
    suffix: "win32-x64-msvc",
    os: ["win32"],
    cpu: ["x64"],
    format: "pe",
  },
];

export function verifyBinaryHeader(filePath, expectedFormat) {
  if (!existsSync(filePath)) {
    throw new Error(`Missing native addon binary: ${filePath}`);
  }
  const buf = Buffer.alloc(4);
  const fd = openSync(filePath, "r");
  try {
    const read = readSync(fd, buf, 0, 4, 0);
    if (read < 4) {
      throw new Error(`Native addon too small (${read} bytes): ${filePath}`);
    }
  } finally {
    closeSync(fd);
  }

  const isElf = buf[0] === 0x7f && buf[1] === 0x45 && buf[2] === 0x4c && buf[3] === 0x46;
  const isPe = buf[0] === 0x4d && buf[1] === 0x5a;
  const magic = buf.readUInt32BE(0);
  const isMacho =
    magic === 0xcffaedfe || // MH_MAGIC_64 (little-endian)
    magic === 0xfeedfacf || // MH_MAGIC_64 (big-endian)
    magic === 0xcafebabe; // FAT_MAGIC

  const ok =
    (expectedFormat === "elf" && isElf) ||
    (expectedFormat === "pe" && isPe) ||
    (expectedFormat === "macho" && isMacho);

  if (!ok) {
    const actual = isElf ? "ELF (Linux)" : isMacho ? "Mach-O (macOS)" : isPe ? "PE (Windows)" : `unknown (${buf.toString("hex")})`;
    throw new Error(
      `Wrong binary format for ${filePath}: expected ${expectedFormat}, found ${actual}`,
    );
  }
}

/**
 * Emits one npm platform package per target under `<distDir>/platforms/<suffix>/`
 * and returns the `optionalDependencies` map for the main package.
 */
export function assemblePlatformPackages({
  distDir,
  pkgPrefix,
  artifactPrefix,
  binaryName,
  description,
  version,
  addonsDir,
  licensePath,
  repository,
  homepage,
  bugs,
}) {
  const optionalDependencies = {};
  for (const p of PLATFORMS) {
    const src = join(addonsDir, `${artifactPrefix}-${p.target}.node`);
    verifyBinaryHeader(src, p.format);

    const pkgName = `${pkgPrefix}-${p.suffix}`;
    optionalDependencies[pkgName] = version;

    const out = join(distDir, "platforms", p.suffix);
    mkdirSync(out, { recursive: true });
    cpSync(src, join(out, binaryName));
    cpSync(licensePath, join(out, "LICENSE"));

    const manifest = {
      name: pkgName,
      version,
      description: `${description} (${p.suffix})`,
      license: "BSD-3-Clause",
      os: p.os,
      cpu: p.cpu,
      ...(p.libc ? { libc: p.libc } : {}),
      main: `./${binaryName}`,
      files: [binaryName, "LICENSE"],
      repository,
      homepage,
      bugs,
    };
    writeFileSync(join(out, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  }
  return optionalDependencies;
}
