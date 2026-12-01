// `@pact-toolbox/dev-wallet` in browsers, workers, and Deno: lazy wasm fetch
// beside this module.
import init, * as wasm from "./wasm/kda_pact_dev_wallet_wasm.js";

let ready: Promise<typeof import("./native.js")> | undefined;

export function loadNative(): Promise<typeof import("./native.js")> {
  if (ready === undefined) {
    ready = init({
      module_or_path: new URL("./wasm/kda_pact_dev_wallet_wasm_bg.wasm", import.meta.url),
    })
      .then(() => wasm as unknown as typeof import("./native.js"))
      .catch((error: unknown) => {
        ready = undefined;
        throw error;
      });
  }
  return ready;
}
