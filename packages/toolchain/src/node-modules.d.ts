// Node built-ins used by the Node loaders, declared here so the
// package needs no `@types/node`.
declare module "node:fs/promises" {
  export function readFile(path: URL): Promise<Uint8Array<ArrayBuffer>>;
}

declare module "node:module" {
  export function createRequire(url: string): (id: string) => unknown;
}

declare module "node:process" {
  const process: { readonly platform: string; readonly arch: string };
  export default process;
}
