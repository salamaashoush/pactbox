/**
 * The one place the playground reaches the toolchain's wasm. Workers import
 * the bindings from here, so moving to another build of the same API is a
 * change to this file alone.
 */
export {
  default as init,
  DevWallet,
  LanguageServer,
  Playground,
  builtinDoc,
  builtinPages,
  format,
  isIncomplete,
  keyRecord,
  keygen,
  listTests,
  networks,
  outline,
  scaffold,
  sealKey,
  sumDecimals,
  takePanic,
  version,
} from "../wasm/kda_pact_wasm.js";
