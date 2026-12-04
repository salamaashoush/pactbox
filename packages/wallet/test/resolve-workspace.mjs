import { registerHooks } from "node:module";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const packagesDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

const repoDir = resolve(packagesDir, "..");

const map = new Map([
  ["react", resolve(repoDir, "playground/node_modules/react/index.js")],
  ["@pact-toolbox/wasm", resolve(packagesDir, "runtime/dist/wasm/index.js")],
  ["@pact-toolbox/node", resolve(packagesDir, "runtime/dist/node/index.js")],
  ["@pact-toolbox/toolchain", resolve(packagesDir, "toolchain/dist/node/index.js")],
  ["@pact-toolbox/test", resolve(packagesDir, "test/dist/index.js")],
  ["@pact-toolbox/vitest", resolve(packagesDir, "vitest/dist/index.js")],
  ["@pact-toolbox/rstest", resolve(packagesDir, "rstest/dist/index.js")],
  ["@pact-toolbox/unplugin", resolve(packagesDir, "unplugin/dist/index.js")],
  ["@pact-toolbox/wallet", resolve(packagesDir, "wallet/dist/index.js")],
  ["@pact-toolbox/wallet-ecko", resolve(packagesDir, "wallet-ecko/dist/index.js")],
  ["@pact-toolbox/wallet-chainweaver", resolve(packagesDir, "wallet-chainweaver/dist/index.js")],
  ["@pact-toolbox/wallet-walletconnect", resolve(packagesDir, "wallet-walletconnect/dist/index.js")],
  ["@pact-toolbox/wallet-magic", resolve(packagesDir, "wallet-magic/dist/index.js")],
  ["@pact-toolbox/wallet-dev", resolve(packagesDir, "wallet-dev/dist/index.js")],
  ["@pact-toolbox/dev-wallet", resolve(packagesDir, "dev-wallet/dist/index.js")],
  ["@pact-toolbox/wallet-ui", resolve(packagesDir, "wallet-ui/dist/index.js")],
  ["@pact-toolbox/wallet-ui/dev", resolve(packagesDir, "wallet-ui/dist/dev.js")],
  ["@pact-toolbox/react", resolve(packagesDir, "react/dist/index.js")],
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
