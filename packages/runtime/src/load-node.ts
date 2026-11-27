// `@pact-toolbox/node`: the napi addon beside this module.
import { createRequire } from "node:module";

export const native = createRequire(import.meta.url)("./runtime.node") as typeof import("./native.js");
