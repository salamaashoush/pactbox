import type { PactToolboxPluginOptions } from "./types.js";
import { type CompilerPlugin, createCompilerPlugin } from "./webpack-core.js";

/** Rspack plugin (`@pact-toolbox/unplugin/rspack`). */
export function pactToolbox(options: PactToolboxPluginOptions = {}): CompilerPlugin {
  return createCompilerPlugin("rspack", options);
}

export default pactToolbox;
