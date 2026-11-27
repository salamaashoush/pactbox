// The two Node built-ins the Node loaders use, declared here so the
// package needs no `@types/node`.
declare module "node:module" {
  export function createRequire(url: string): (id: string) => unknown;
}

declare module "node:fs/promises" {
  export function readFile(path: URL): Promise<Uint8Array<ArrayBuffer>>;
}
