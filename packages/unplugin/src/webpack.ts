import type { PactboxPluginOptions } from "./types.js";
import { type CompilerPlugin, createCompilerPlugin } from "./webpack-core.js";

/** Plain webpack plugin (`@pactbox/unplugin/webpack`). */
export function pactbox(options: PactboxPluginOptions = {}): CompilerPlugin {
  return createCompilerPlugin("webpack", options);
}
