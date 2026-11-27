// `@pact-toolbox/toolchain-wasm` in browsers, workers and Deno: the wasm
// fetched from beside this module.
import init, * as wasm from "./wasm/kda_pact_toolchain_wasm.js";

await init({ module_or_path: new URL("./wasm/kda_pact_toolchain_wasm_bg.wasm", import.meta.url) });

export const native = wasm as unknown as typeof import("./native.js");
