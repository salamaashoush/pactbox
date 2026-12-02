import {
  EmptyState,
  IconButton,
  SegmentedControl,
  Text,
  type TreeNode,
  TreeView,
} from "@barqjs/arc";
import { PaneHeader } from "@barqjs/arc-workbench";
import { place } from "@barqjs/arc/style";
import { Show, createEffect, createMemo, createSignal, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";
import { Component } from "@barqjs/lucide/icons/component";
import { Folder } from "@barqjs/lucide/icons/folder";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Search } from "@barqjs/lucide/icons/search";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@barqjs/ui/input-group";

import { GROUP_LABELS, groupOf, namespaceOf, shortName } from "../pact/modules.ts";
import type { Surface, SurfaceDef } from "../pact/protocol.ts";
import { shell } from "../shell.ts";

/** A surface that answered. */
export type Described = Exclude<Surface, { error: string }>;

export interface ModulesViewProps {
  chains: readonly number[];
  chain: number;
  /** Changes whenever the network's modules may have: a deploy, a reset. */
  version: number;
  modules: (chain: number) => Promise<readonly string[]>;
  surface: (chain: number, name: string) => Promise<Described | undefined>;
  onOpen: (chain: number, name: string, def?: string) => void;
}

type Scope = "chain" | "all";

/**
 * The Modules view: every module on the network, by namespace, on the
 * chosen chain or across all of them, found by its name or its members'.
 */
export function ModulesView(props: ModulesViewProps) {
  const [scope, setScope] = createSignal<Scope>("chain");
  const [query, setQuery] = createSignal("");
  /** Each module's chains, as the chains listed them. */
  const [found, setFound] = createSignal<ReadonlyMap<string, number[]>>(new Map());
  const [loading, setLoading] = createSignal(false);
  const [failure, setFailure] = createSignal<string | undefined>();
  /** Surfaces read for searching members, by chain and name. */
  const [surfaces, setSurfaces] = createSignal<ReadonlyMap<string, Described>>(new Map());
  const [closed, setClosed] = createSignal<ReadonlySet<string>>(new Set());

  function chainsInScope(): number[] {
    return scope() === "all" ? [...props.chains] : [props.chain];
  }

  async function load(chains: readonly number[]): Promise<void> {
    setLoading(true);
    setFailure(undefined);
    try {
      const next = new Map<string, number[]>();
      for (const chain of chains) {
        for (const name of await props.modules(chain))
          next.set(name, [...(next.get(name) ?? []), chain]);
      }
      setFound(next);
      setSurfaces(new Map());
    } catch (error) {
      setFailure(String(error));
    } finally {
      setLoading(false);
    }
  }

  createEffect(
    () => [props.version, chainsInScope()] as const,
    ([, chains]) => {
      void load(chains);
    },
  );

  /**
   * A search looks into members too once the query settles. Debounced and
   * epoch-guarded with a cap so searching on 20-chain public networks never
   * fires an unbounded RPC storm.
   */
  let searchEpoch = 0;
  createEffect(
    () => [query(), found(), props.chain] as const,
    ([text, modules, chain]) => {
      const needle = text.trim();
      if (needle.length < 2) return;
      // Avoid fetching hundreds of remote module surfaces automatically on mainnet/testnet.
      if (modules.size > 40) return;
      const epoch = ++searchEpoch;
      const timer = setTimeout(() => {
        void (async () => {
          const next = new Map(untrack(surfaces));
          let changed = false;
          for (const [name, chains] of modules) {
            if (epoch !== searchEpoch) return;
            const at = chains.includes(chain) ? chain : chains[0];
            if (at === undefined || next.has(`${String(at)}/${name}`)) continue;
            const surface = await props.surface(at, name);
            if (epoch !== searchEpoch) return;
            if (surface !== undefined) {
              next.set(`${String(at)}/${name}`, surface);
              changed = true;
            }
          }
          if (changed && epoch === searchEpoch) setSurfaces(next);
        })();
      }, 300);
      return () => {
        clearTimeout(timer);
        searchEpoch += 1;
      };
    },
  );

  function chainOf(name: string): number {
    const chains = found().get(name) ?? [];
    return chains.includes(props.chain) ? props.chain : (chains[0] ?? props.chain);
  }

  function matches(name: string): SurfaceDef[] | "module" | undefined {
    const needle = query().trim().toLocaleLowerCase();
    if (needle === "") return "module";
    if (name.toLocaleLowerCase().includes(needle)) return "module";
    const surface = surfaces().get(`${String(chainOf(name))}/${name}`);
    const defs = surface?.defs.filter((d) => d.name.toLocaleLowerCase().includes(needle)) ?? [];
    return defs.length > 0 ? defs : undefined;
  }

  function availability(name: string): string | undefined {
    if (scope() !== "all") return undefined;
    const chains = found().get(name) ?? [];
    return chains.length === props.chains.length
      ? "every chain"
      : `${String(chains.length)} of ${String(props.chains.length)} chains`;
  }

  const nodes = createMemo<TreeNode[]>(() => {
    const groups = new Map<string, TreeNode[]>();
    for (const name of [...found().keys()].sort()) {
      const hit = matches(name);
      if (hit === undefined) continue;
      const interfaceKnown = surfaces().get(`${String(chainOf(name))}/${name}`)?.interface;
      const node: TreeNode = {
        id: `module:${name}`,
        label: shortName(name),
        icon: interfaceKnown === true ? <Component /> : <Box />,
        description: availability(name),
        children:
          hit === "module"
            ? undefined
            : hit.map((def) => ({
                id: `def:${name}#${def.name}`,
                label: def.name,
                description: GROUP_LABELS[groupOf(def)],
              })),
      };
      const ns = namespaceOf(name);
      groups.set(ns, [...(groups.get(ns) ?? []), node]);
    }
    return [...groups].map(([ns, children]) => ({
      id: `ns:${ns}`,
      label: ns === "" ? "root namespace" : ns,
      icon: <Folder />,
      end: String(children.length),
      children,
    }));
  });

  function open(id: string): void {
    if (id.startsWith("module:")) {
      const name = id.slice("module:".length);
      props.onOpen(chainOf(name), name);
    } else if (id.startsWith("def:")) {
      const [name = "", def] = id.slice("def:".length).split("#");
      props.onOpen(chainOf(name), name, def);
    }
  }

  return (
    <>
      <PaneHeader
        title="Modules"
        actions={
          <IconButton
            label="Refresh modules"
            size="xs"
            variant="ghost"
            onPress={() => void load(chainsInScope())}
          >
            <RefreshCw />
          </IconButton>
        }
      />
      <div class={shell.filterStrip}>
        <InputGroup size="sm">
          <InputGroupAddon>
            <Search />
          </InputGroupAddon>
          <InputGroupInput
            aria-label="Find a module or a member"
            placeholder="Find a module or member"
            value={query()}
            onInput={(event: Event) => setQuery((event.currentTarget as HTMLInputElement).value)}
          />
        </InputGroup>
        <SegmentedControl
          aria-label="Chains"
          size="sm"
          value={scope()}
          onChange={(next) => setScope(next as Scope)}
          items={[
            { value: "chain", label: `Chain ${String(props.chain)}` },
            { value: "all", label: "All chains" },
          ]}
        />
      </div>
      <div class={shell.scroll}>
        <Show
          when={failure() === undefined}
          fallback={
            <div class={place.padded}>
              <EmptyState
                placement="section"
                heading="The modules did not load"
                description={failure()}
              />
            </div>
          }
        >
          <Show
            when={nodes().length > 0}
            fallback={
              <div class={place.padded}>
                <Show
                  when={!loading()}
                  fallback={
                    <Text as="span" size="xs" color="muted">
                      Reading the chain's modules
                    </Text>
                  }
                >
                  <EmptyState
                    placement="section"
                    heading={query() === "" ? "No modules" : "No matches"}
                    description={
                      query() === ""
                        ? "The network lists no modules on this chain."
                        : "No module or member has that name."
                    }
                  />
                </Show>
              </div>
            }
          >
            <TreeView
              aria-label="Modules"
              items={nodes()}
              selectionMode="single"
              expandedKeys={nodes()
                .flatMap((n) => [
                  n.id,
                  ...(n.children ?? []).filter((c) => c.children).map((c) => c.id),
                ])
                .filter((id) => !closed().has(id))}
              onExpandedChange={(keys) => {
                const all = nodes().flatMap((n) => [n.id, ...(n.children ?? []).map((c) => c.id)]);
                setClosed(new Set(all.filter((id) => !keys.has(id))));
              }}
              onSelectionChange={(keys) => {
                if (keys === "all") return;
                const key = [...keys][0];
                if (key !== undefined) open(String(key));
              }}
            />
          </Show>
        </Show>
      </div>
    </>
  );
}
