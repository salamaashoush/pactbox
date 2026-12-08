import hosted from "virtual:pactbox/host-packages";

type Packages = Readonly<Record<string, ReadonlyMap<string, Uint8Array>>>;

async function filesOf(dir: string, files: readonly string[]): Promise<Map<string, Uint8Array>> {
  const base = new URL(`${import.meta.env.BASE_URL}host-packages/${dir}/`, globalThis.location.href);
  const read = await Promise.all(
    files.map(async (file) => {
      const response = await fetch(new URL(file, base));
      if (!response.ok) throw new Error(`host-packages/${dir}/${file}: ${String(response.status)}`);
      return [file, new Uint8Array(await response.arrayBuffer())] as const;
    }),
  );
  return new Map(read);
}

let loading: Promise<Packages> | undefined;

const encoder = new TextEncoder();

/**
 * `@pactbox/node` in a browser: the Node runtime does not run there, and
 * its wasm twin has the same API, so a project's tests and PactBox's own
 * fallbacks get that.
 */
const NODE_IN_BROWSER: ReadonlyMap<string, Uint8Array> = new Map([
  [
    "package.json",
    encoder.encode(
      JSON.stringify({
        name: "@pactbox/node",
        version: "0.1.0",
        type: "module",
        module: "index.js",
        dependencies: { "@pactbox/wasm": "*" },
      }),
    ),
  ],
  ["index.js", encoder.encode('export * from "@pactbox/wasm";\n')],
]);

/**
 * Browser-safe `@pactbox/unplugin` shim for Next.js App Router templates:
 * `@pactbox/unplugin/next/dev-wallet` exports `<PactDevWallet />` (in the
 * playground, `virtual:pactbox/wallet` already announces the dev wallet).
 */
const UNPLUGIN_IN_BROWSER: ReadonlyMap<string, Uint8Array> = new Map([
  [
    "package.json",
    encoder.encode(
      JSON.stringify({
        name: "@pactbox/unplugin",
        version: "0.1.0",
        type: "module",
        exports: {
          "./next/dev-wallet": "./next-dev-wallet.js",
        },
      }),
    ),
  ],
  ["next-dev-wallet.js", encoder.encode('export function PactDevWallet() { return null; }\n')],
]);

/** The `@pactbox/*` packages as built in this repository, as `npm.packages` takes them. */
export function pactboxPackages(): Promise<Packages> {
  loading ??= Promise.all(
    Object.entries(hosted).map(async ([name, one]) => [name, await filesOf(one.dir, one.files)] as const),
  )
    .then((entries) => ({
      ...Object.fromEntries(entries),
      "@pactbox/node": NODE_IN_BROWSER,
      "@pactbox/unplugin": UNPLUGIN_IN_BROWSER,
    }))
    .catch((error: unknown) => {
      loading = undefined;
      throw error;
    });
  return loading;
}
