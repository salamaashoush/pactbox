"use client";

/**
 * Default no-op `<PactDevWallet />` component imported in Next.js root layouts
 * from `@pact-toolbox/unplugin/next/dev-wallet`.
 *
 * `withPactToolbox` aliases this module to `.pact/next/dev-wallet.mjs` during
 * `PHASE_DEVELOPMENT_SERVER` and to an empty component during production builds.
 */
export function PactDevWallet(): null {
  return null;
}

export default PactDevWallet;
