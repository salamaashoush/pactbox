// `@pact-toolbox/dev-wallet` in Node/Bun where `fetch` cannot read `file:` URLs.
import { readFile } from "node:fs/promises";

import init, * as wasm from "./wasm/kda_pact_dev_wallet_wasm.js";

let ready: Promise<typeof import("./native.js")> | undefined;

export function loadNative(): Promise<typeof import("./native.js")> {
  if (ready === undefined) {
    ready = readFile(new URL("./wasm/kda_pact_dev_wallet_wasm_bg.wasm", import.meta.url))
      .then((bytes: Uint8Array) => init({ module_or_path: bytes }))
      .then(() => wasm as unknown as typeof import("./native.js"))
      .catch((error: unknown) => {
        ready = undefined;
        throw error;
      });
  }
  return ready;
}
