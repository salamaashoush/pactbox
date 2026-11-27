// `@pact-toolbox/toolchain-wasm` where `fetch` cannot read a `file:` URL
// (Node, Bun): the wasm read from disk.
import { readFile } from "node:fs/promises";

import init, * as wasm from "./wasm/kda_pact_toolchain_wasm.js";

await init({ module_or_path: await readFile(new URL("./wasm/kda_pact_toolchain_wasm_bg.wasm", import.meta.url)) });

export const native = wasm as unknown as typeof import("./native.js");
