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

declare module "virtual:pact-toolbox/starter-examples" {
  /** Built-in full-stack starter workspaces generated directly from `pact new`'s templates. */
  const starters: readonly {
    readonly id: string;
    readonly title: string;
    readonly description: string;
    readonly entry: string;
    readonly files: Readonly<Record<string, string>>;
  }[];
  export default starters;
}

declare module "virtual:pact-toolbox/type-libs" {
  /** TypeScript `.d.ts` and `package.json` files laid out under `node_modules/` for Monaco's TS worker. */
  const typeLibs: Readonly<Record<string, string>>;
  export default typeLibs;
}
