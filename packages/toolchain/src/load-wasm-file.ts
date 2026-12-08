// `@pactbox/toolchain-wasm` where `fetch` cannot read a `file:` URL
// (Node, Bun): the wasm read from disk.
import { readFile } from "node:fs/promises";

import init, * as wasm from "./wasm/pactbox_toolchain_wasm.js";

await init({ module_or_path: await readFile(new URL("./wasm/pactbox_toolchain_wasm_bg.wasm", import.meta.url)) });

export const native = wasm as unknown as typeof import("./native.js");
