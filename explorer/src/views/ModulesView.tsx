import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";

import { Card, EmptyState, ModuleLink, SkeletonRows } from "../components/ui.tsx";
import { navigate } from "../router.ts";
import { activeChains, mode, refreshSeq, runPactRead } from "../state/store.ts";

const SYSTEM_MODULES = new Set([
  "coin",
  "fungible-v2",
  "fungible-xchain-v1",
  "gas-payer-v1",
  "ns",
  "util.guards",
  "util.fungible-util",
  "util.zk",
]);

function isSystemModule(name: string): boolean {
  if (SYSTEM_MODULES.has(name)) return true;
  return (
    name.startsWith("kip.") ||
    name.startsWith("marmalade-v2.") ||
    name.startsWith("util.") ||
    name.startsWith("kadena.")
  );
}

interface ModuleGroup {
  readonly namespace: string;
  readonly isUser: boolean;
  readonly modules: readonly string[];
}

export function ModulesView(props: { readonly chain: string | null }) {
  const selectedChain = () => props.chain ?? activeChains()[0] ?? "0";
  const [modules, setModules] = createSignal<readonly string[]>([]);
  const [loading, setLoading] = createSignal(true);
  const [err, setErr] = createSignal<string | null>(null);
  const [filter, setFilter] = createSignal("");

  let reqSeq = 0;
  createEffect(
    () => ({ chain: selectedChain(), m: mode(), seq: refreshSeq() }),
    (cfg) => {
      if (cfg.m === "connecting") return;
      const mySeq = ++reqSeq;
      if (modules().length === 0) setLoading(true);
      setErr(null);

      void runPactRead(cfg.chain, "(list-modules)")
        .then((res) => {
          if (mySeq !== reqSeq) return;
          if (res.status === "success" && Array.isArray(res.result)) {
            setModules(res.result.map(String).sort());
          } else {
            setErr(res.error ?? "Unable to list modules on this chain.");
            setModules([]);
          }
        })
        .catch((e) => {
          if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (mySeq === reqSeq) setLoading(false);
        });
    },
  );

  const grouped = createMemo<readonly ModuleGroup[]>(() => {
    const q = filter().trim().toLowerCase();
    const list = q ? modules().filter((m) => m.toLowerCase().includes(q)) : modules();

    const userMap = new Map<string, string[]>();
    const sysMap = new Map<string, string[]>();

    for (const mod of list) {
      const dot = mod.indexOf(".");
      const ns = dot > 0 ? mod.slice(0, dot) : "root";
      const target = isSystemModule(mod) ? sysMap : userMap;
      const bucket = target.get(ns) ?? [];
      bucket.push(mod);
      target.set(ns, bucket);
    }

    const userGroups: ModuleGroup[] = Array.from(userMap.entries())
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([namespace, mods]) => ({ namespace, isUser: true, modules: mods }));

    const sysGroups: ModuleGroup[] = Array.from(sysMap.entries())
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([namespace, mods]) => ({ namespace, isUser: false, modules: mods }));

    return [...userGroups, ...sysGroups];
  });

  return (
    <Card
      title={
        <span class="row-inline">
          <span>Modules & Contracts</span>
          <span class="badge badge-cyan">{`Chain ${selectedChain()}`}</span>
          <span class="badge num">{modules().length}</span>
        </span>
      }
      flush
    >
      <div class="filter-bar">
        <div class="pill-bar">
          <For each={activeChains().length > 0 ? activeChains() : ["0"]}>
            {(cid) => (
              <button
                type="button"
                class={selectedChain() === cid ? "pill active" : "pill"}
                onClick={() => navigate({ kind: "modules", chain: cid })}
              >
                {`C${cid}`}
              </button>
            )}
          </For>
        </div>
        <input
          class="input mono"
          style="margin-left:auto;width:220px"
          type="search"
          placeholder="Filter modules…"
          value={filter()}
          onInput={(e: Event) => setFilter((e.currentTarget as HTMLInputElement).value)}
        />
      </div>

      <Show when={err() !== null}>
        <div style="padding:0.85rem 1rem">
          <div class="exp-banner danger">{err()}</div>
        </div>
      </Show>

      <div class="card-body">
        <Show when={!loading() || modules().length > 0} fallback={<SkeletonRows count={6} />}>
          <Show
            when={grouped().length > 0}
            fallback={<EmptyState message="No modules found on this chain." />}
          >
            <div class="stack" style="gap:1.15rem">
              <For each={grouped()}>
                {(group) => (
                  <div class="stack" style="gap:0.5rem">
                    <div class="row-inline">
                      <span class={group.isUser ? "badge badge-emerald" : "badge"}>
                        {group.isUser ? "User Contracts" : "System Prelude"}
                      </span>
                      <strong class="mono" style="font-size:0.84rem">{group.namespace}</strong>
                      <span class="subtle num">{`(${group.modules.length})`}</span>
                    </div>
                    <div class="chain-matrix">
                      <For each={group.modules}>
                        {(modName) => (
                          <div class="chain-cell">
                            <ModuleLink chain={selectedChain()} name={modName} />
                            <span class="subtle">{`Chain ${selectedChain()}`}</span>
                          </div>
                        )}
                      </For>
                    </div>
                  </div>
                )}
              </For>
            </div>
          </Show>
        </Show>
      </div>
    </Card>
  );
}
