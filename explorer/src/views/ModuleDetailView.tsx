import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";

import { parseModuleDetail } from "../api/graphql.ts";
import type { ModuleDetail } from "../api/types.ts";
import {
  Card,
  ChainBadge,
  CodeTerminal,
  CopyButton,
  EmptyState,
  Link,
  SkeletonRows,
} from "../components/ui.tsx";
import { shortHash } from "../lib/format.ts";
import { extractModuleOutline } from "../lib/pact-highlight.ts";
import { mode, runPactRead } from "../state/store.ts";

export function ModuleDetailView(props: {
  readonly chain: string;
  readonly name: string;
}) {
  const [detail, setDetail] = createSignal<ModuleDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [err, setErr] = createSignal<string | null>(null);
  const [activeLine, setActiveLine] = createSignal<number | null>(null);

  let reqSeq = 0;
  createEffect(
    () => ({ chain: props.chain, name: props.name, m: mode() }),
    (cfg) => {
      if (cfg.m === "connecting" || !cfg.name) return;
      const mySeq = ++reqSeq;
      setLoading(true);
      setErr(null);
      setActiveLine(null);

      void runPactRead(cfg.chain, `(describe-module ${JSON.stringify(cfg.name)})`)
        .then((res) => {
          if (mySeq !== reqSeq) return;
          if (res.status === "success") {
            setDetail(parseModuleDetail(cfg.chain, cfg.name, res.result));
          } else {
            setErr(res.error ?? `Module "${cfg.name}" not found on chain ${cfg.chain}.`);
            setDetail(null);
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

  const outline = createMemo(() => extractModuleOutline(detail()?.code ?? ""));

  const jumpToLine = (line: number) => {
    setActiveLine(line);
    const el = document.getElementById(`L${line}`);
    el?.scrollIntoView({ behavior: "smooth", block: "center" });
  };

  return (
    <div class="stack">
      <div class="breadcrumb">
        <Link to={{ kind: "modules", chain: props.chain }}>Modules</Link>
        <span>/</span>
        <span>{`Chain ${props.chain}`}</span>
        <span>/</span>
        <span class="mono">{props.name}</span>
      </div>

      <Show when={err() !== null}>
        <div class="exp-banner danger">{err()}</div>
      </Show>

      <Show when={!loading()} fallback={<Card title="Loading module…"><SkeletonRows count={8} /></Card>}>
        <Show
          when={detail() !== null}
          fallback={<Card title="Module not found"><EmptyState message={`Could not load ${props.name} on chain ${props.chain}.`} /></Card>}
        >
          {() => {
            const mod = detail()!;
            return (
              <>
                <Card
                  title={
                    <span class="row-inline">
                      <ChainBadge chainId={mod.chainId} />
                      <span class="mono">{mod.name}</span>
                    </span>
                  }
                  action={
                    <div class="row-inline">
                      <Link
                        to={{ kind: "events", name: null, module: mod.name, chain: mod.chainId, params: null }}
                        class="btn btn-sm"
                      >
                        Module Events
                      </Link>
                      <Link
                        to={{ kind: "txs", chain: mod.chainId, account: null, q: mod.name }}
                        class="btn btn-sm"
                      >
                        Search Calls
                      </Link>
                    </div>
                  }
                >
                  <div class="meta-grid">
                    <div class="meta-item">
                      <span class="meta-label">Module Hash</span>
                      <span class="meta-val hash-inline mono">
                        <span>{shortHash(mod.hash, 16, 12)}</span>
                        <CopyButton value={mod.hash} label="Copy module hash" />
                      </span>
                    </div>
                    <Show when={mod.keyset !== null}>
                      <div class="meta-item">
                        <span class="meta-label">Governance / Keyset</span>
                        <span class="meta-val mono">{mod.keyset}</span>
                      </div>
                    </Show>
                    <div class="meta-item">
                      <span class="meta-label">Interfaces</span>
                      <div class="pill-bar">
                        <Show when={mod.interfaces.length > 0} fallback={<span class="subtle">None</span>}>
                          <For each={mod.interfaces}>
                            {(iface) => (
                              <Link
                                to={{ kind: "module", chain: mod.chainId, name: iface }}
                                class="badge badge-cyan mono"
                              >
                                {iface}
                              </Link>
                            )}
                          </For>
                        </Show>
                      </div>
                    </div>
                    <div class="meta-item">
                      <span class="meta-label">Symbols Extracted</span>
                      <span class="meta-val num">{outline().length}</span>
                    </div>
                  </div>
                </Card>

                <div class="module-layout">
                  <Card title={`Outline (${outline().length})`}>
                    <Show
                      when={outline().length > 0}
                      fallback={<EmptyState message="No top-level definitions parsed." />}
                    >
                      <div class="outline-list">
                        <For each={outline()}>
                          {(sym) => (
                            <button
                              type="button"
                              class="outline-item"
                              onClick={() => jumpToLine(sym.line)}
                              title={`${sym.kind} ${sym.name} (line ${sym.line})`}
                            >
                              <span class={`outline-kind ${sym.kind}`}>{sym.kind}</span>
                              <span class="mono truncate" style="flex:1">{sym.name}</span>
                              <span class="subtle num">{`:${sym.line}`}</span>
                            </button>
                          )}
                        </For>
                      </div>
                    </Show>
                  </Card>

                  <CodeTerminal
                    title={`${mod.name}.pact (Chain ${mod.chainId})`}
                    code={mod.code}
                    lang="pact"
                    lineNumbers
                    highlightLine={activeLine()}
                  />
                </div>
              </>
            );
          }}
        </Show>
      </Show>
    </div>
  );
}
