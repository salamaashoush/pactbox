import { registerHooks } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const packagesDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

const repoDir = resolve(packagesDir, "..");

const map = new Map([
  ["react", resolve(repoDir, "playground/node_modules/react/index.js")],
  ["@pactbox/wasm", resolve(packagesDir, "runtime/dist/wasm/index.js")],
  ["@pactbox/node", resolve(packagesDir, "runtime/dist/node/index.js")],
  ["@pactbox/toolchain", resolve(packagesDir, "toolchain/dist/node/index.js")],
  ["@pactbox/test", resolve(packagesDir, "test/dist/index.js")],
  ["@pactbox/vitest", resolve(packagesDir, "vitest/dist/index.js")],
  ["@pactbox/rstest", resolve(packagesDir, "rstest/dist/index.js")],
  ["@pactbox/unplugin", resolve(packagesDir, "unplugin/dist/index.js")],
  ["@pactbox/wallet", resolve(packagesDir, "wallet/dist/index.js")],
  ["@pactbox/wallet-ecko", resolve(packagesDir, "wallet-ecko/dist/index.js")],
  ["@pactbox/wallet-chainweaver", resolve(packagesDir, "wallet-chainweaver/dist/index.js")],
  ["@pactbox/wallet-walletconnect", resolve(packagesDir, "wallet-walletconnect/dist/index.js")],
  ["@pactbox/wallet-magic", resolve(packagesDir, "wallet-magic/dist/index.js")],
  ["@pactbox/wallet-dev", resolve(packagesDir, "wallet-dev/dist/index.js")],
  ["@pactbox/dev-wallet", resolve(packagesDir, "dev-wallet/dist/index.js")],
  ["@pactbox/wallet-ui", resolve(packagesDir, "wallet-ui/dist/index.js")],
  ["@pactbox/wallet-ui/dev", resolve(packagesDir, "wallet-ui/dist/dev.js")],
  ["@pactbox/react", resolve(packagesDir, "react/dist/index.js")],
]);

registerHooks({
  resolve(specifier, context, nextResolve) {
    const target = map.get(specifier);
    if (target !== undefined) {
      return { url: pathToFileURL(target).href, shortCircuit: true };
    }
    return nextResolve(specifier, context);
  },
});
