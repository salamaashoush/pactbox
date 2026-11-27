// `@pact-toolbox/toolchain`: the napi addon beside this module.
import { createRequire } from "node:module";

export const native = createRequire(import.meta.url)("./toolchain.node") as typeof import("./native.js");
