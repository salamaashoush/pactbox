import type { PactToolboxPluginOptions } from "./types.js";
import { type CompilerPlugin, createCompilerPlugin } from "./webpack-core.js";

/** Plain webpack plugin (`@pact-toolbox/unplugin/webpack`). */
export function pactToolbox(options: PactToolboxPluginOptions = {}): CompilerPlugin {
  return createCompilerPlugin("webpack", options);
}

export default pactToolbox;
