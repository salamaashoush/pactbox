import { type CatalogNode, CatalogView, type OpenOptions } from "@barqjs/arc-workbench";
import { Box } from "@barqjs/lucide/icons/box";
import { Folder } from "@barqjs/lucide/icons/folder";

import { GROUP_LABELS, groupOf, namespaceOf, shortName } from "../pact/modules.ts";
import type { Surface } from "../pact/protocol.ts";

/** A surface that answered. */
export type Described = Exclude<Surface, { error: string }>;

export interface ModulesViewProps {
  chains: readonly number[];
  chain: number;
  /** Changes whenever the network's modules may have: a deploy, a reset. */
  version: number;
  modules: (chain: number) => Promise<readonly string[]>;
  surface: (chain: number, name: string) => Promise<Described | undefined>;
  onOpen: (chain: number, name: string, def: string | undefined, how: OpenOptions) => void;
}

/** A module's id in the catalogue: its chain and name, `0/coin`. */
function moduleId(chain: number, name: string): string {
  return `${String(chain)}/${name}`;
}

/** A catalogue node's module and member. */
interface ModuleRef {
  chain: number;
  name: string;
  def: string | undefined;
}

function parse(id: string): ModuleRef {
  const [where = "", def] = id.split("#");
  const cut = where.indexOf("/");
  return { chain: Number(where.slice(0, cut)), name: where.slice(cut + 1), def };
}

/**
 * The Modules view on `CatalogView`: every module on the network by
 * namespace, on the chosen chain or across all of them, each opening to its
 * members, found by its name or a member's.
 */
export function ModulesView(props: ModulesViewProps) {
  function scopes() {
    return [
    { id: "chain", label: `Chain ${String(props.chain)}` },
    { id: "all", label: "All chains" },
    ];
  }

  async function load(scope: string): Promise<CatalogNode[]> {
    const chains = scope === "all" ? [...props.chains] : [props.chain];
    const found = new Map<string, number[]>();
    for (const chain of chains) {
      for (const name of await props.modules(chain)) found.set(name, [...(found.get(name) ?? []), chain]);
    }
    const groups = new Map<string, CatalogNode[]>();
    for (const [name, on] of [...found].sort(([a], [b]) => a.localeCompare(b))) {
      const chain = on.includes(props.chain) ? props.chain : (on[0] ?? props.chain);
      const node: CatalogNode = {
        id: moduleId(chain, name),
        label: shortName(name),
        icon: <Box />,
        hasChildren: true,
        ...(scope === "all"
          ? {
              description:
                on.length === props.chains.length
                  ? "every chain"
                  : `${String(on.length)} of ${String(props.chains.length)} chains`,
            }
          : {}),
      };
      const ns = namespaceOf(name);
      groups.set(ns, [...(groups.get(ns) ?? []), node]);
    }
    return [...groups].map(([ns, children]) => ({
      id: `ns:${ns}`,
      label: ns === "" ? "root namespace" : ns,
      icon: <Folder />,
      end: String(children.length),
      group: true,
      children,
    }));
  }

  async function members(id: string): Promise<CatalogNode[]> {
    const { chain, name } = parse(id);
    const surface = await props.surface(chain, name);
    return (surface?.defs ?? []).map((def) => ({
      id: `${id}#${def.name}`,
      label: def.name,
      description: GROUP_LABELS[groupOf(def)],
    }));
  }

  return (
    <CatalogView
      title="Modules"
      scopes={scopes()}
      revision={`${String(props.version)}/${String(props.chain)}`}
      load={load}
      loadChildren={members}
      onOpen={(id, how) => {
        const { chain, name, def } = parse(id);
        props.onOpen(chain, name, def, how);
      }}
    />
  );
}
