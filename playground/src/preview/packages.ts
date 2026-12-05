import hosted from "virtual:pact-toolbox/host-packages";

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

/** The `@pact-toolbox/*` packages as built in this repository, as `npm.packages` takes them. */
export function pactToolboxPackages(): Promise<Packages> {
  loading ??= Promise.all(
    Object.entries(hosted).map(async ([name, one]) => [name, await filesOf(one.dir, one.files)] as const),
  )
    .then((entries) => Object.fromEntries(entries))
    .catch((error: unknown) => {
      loading = undefined;
      throw error;
    });
  return loading;
}
