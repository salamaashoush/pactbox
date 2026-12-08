import type { PactboxPluginOptions } from "./types.js";
import { type CompilerPlugin, createCompilerPlugin } from "./webpack-core.js";

/** Rspack plugin (`@pactbox/unplugin/rspack`). */
export function pactbox(options: PactboxPluginOptions = {}): CompilerPlugin {
  return createCompilerPlugin("rspack", options);
}
