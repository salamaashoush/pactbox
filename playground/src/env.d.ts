/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** The dApp preview's origin, which the dev server starts and a build is given. */
  readonly VITE_PREVIEW_ORIGIN?: string;
}

declare module "virtual:pact-toolbox/host-packages" {
  /** Each hosted package by name: its folder under `host-packages/` and its files. */
  const packages: Readonly<Record<string, { readonly dir: string; readonly files: readonly string[] }>>;
  export default packages;
}
