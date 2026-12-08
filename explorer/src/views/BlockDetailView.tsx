import { For, Show, createEffect, createSignal } from "@barqjs/core";

import { fetchBlockDetail } from "../api/graphql.ts";
import { fetchRestBlockDetail } from "../api/rest.ts";
import type { BlockDetail } from "../api/types.ts";
import {
  AccountLink,
  BlockLink,
  Card,
  ChainBadge,
  CodeTerminal,
  CopyButton,
  EmptyState,
  Link,
  RelativeTime,
  SkeletonRows,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { formatKda, formatTimestamp, prettyJson, shortHash } from "../lib/format.ts";
import { mode, restInfo } from "../state/store.ts";

type BlockTab = "txs" | "events" | "coinbase" | "json";

export function BlockDetailView(props: { readonly hash: string }) {
  const [block, setBlock] = createSignal<BlockDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [err, setErr] = createSignal<string | null>(null);
  const [tab, setTab] = createSignal<BlockTab>("txs");

  let reqSeq = 0;
  createEffect(
    () => ({ hash: props.hash, m: mode(), rest: restInfo() }),
    (cfg) => {
      if (!cfg.hash) return;
      const mySeq = ++reqSeq;
      setLoading(true);
      setErr(null);

      if (cfg.m === "rest") {
        if (!cfg.rest) return;
        void fetchRestBlockDetail(cfg.rest, cfg.hash)
          .then((res) => {
            if (mySeq === reqSeq) setBlock(res);
          })
          .catch((e) => {
            if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
          })
          .finally(() => {
            if (mySeq === reqSeq) setLoading(false);
          });
        return;
      }

      if (cfg.m !== "indexer") return;
      void fetchBlockDetail(cfg.hash)
        .then((res) => {
          if (mySeq === reqSeq) setBlock(res);
        })
        .catch((e) => {
          if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (mySeq === reqSeq) setLoading(false);
        });
    },
  );

  return (
    <div class="stack">
      <div class="breadcrumb">
        <Link to={{ kind: "blocks", chain: null, height: null }}>Blocks</Link>
        <span>/</span>
        <span class="mono">{shortHash(props.hash, 12, 10)}</span>
      </div>

      <Show when={err() !== null}>
        <div class="exp-banner danger">{err()}</div>
      </Show>

      <Show when={!loading()} fallback={<Card title="Loading block…"><SkeletonRows count={6} /></Card>}>
        <Show
          when={block() !== null}
          fallback={<Card title="Block not found"><EmptyState message={`No block found for hash ${props.hash}.`} /></Card>}
        >
          {() => {
            const b = block()!;
            return (
              <>
                <Card
                  title={
                    <span class="row-inline">
                      <ChainBadge chainId={b.chainId} />
                      <span class="num">{`Block #${b.height}`}</span>
                    </span>
                  }
                  action={<RelativeTime iso={b.creationTime} />}
                >
                  {/* Mini Braid Context: Parent & Adjacent Neighbors */}
                  <div class="stack" style="gap:0.9rem">
                    <div class="spv-flow">
                      <div class="spv-node">
                        <span class="meta-label">Parent Block</span>
                        <Show when={b.parent !== null} fallback={<span class="subtle">Genesis</span>}>
                          <BlockLink hash={b.parent!.hash} height={b.parent!.height} />
                        </Show>
                      </div>
                      <div class="spv-node">
                        <span class="meta-label">Braided Neighbors ({b.neighbors.length})</span>
                        <div class="pill-bar">
                          <For each={b.neighbors}>
                            {(nb) => (
                              <Link
                                to={{ kind: "block", hash: nb.hash }}
                                class="badge badge-cyan mono"
                                title={nb.hash}
                              >
                                {`C${nb.chainId}: ${shortHash(nb.hash, 5, 4)}`}
                              </Link>
                            )}
                          </For>
                        </div>
                      </div>
                    </div>

                    {/* Metadata Grid */}
                    <div class="meta-grid">
                      <div class="meta-item">
                        <span class="meta-label">Block Hash</span>
                        <span class="meta-val hash-inline mono">
                          <span>{shortHash(b.hash, 16, 12)}</span>
                          <CopyButton value={b.hash} label="Copy block hash" />
                        </span>
                      </div>
                      <div class="meta-item">
                        <span class="meta-label">Payload Hash</span>
                        <span class="meta-val hash-inline mono">
                          <span>{shortHash(b.payloadHash, 14, 10)}</span>
                          <CopyButton value={b.payloadHash} label="Copy payload hash" />
                        </span>
                      </div>
                      <div class="meta-item">
                        <span class="meta-label">Timestamp</span>
                        <span class="meta-val">{formatTimestamp(b.creationTime)}</span>
                      </div>
                      <div class="meta-item">
                        <span class="meta-label">Gas Used</span>
                        <span class="meta-val num">{`${formatKda(b.totalGasUsedInKda, 8)} KDA`}</span>
                      </div>
                      <Show when={b.powHash !== ""}>
                        <div class="meta-item">
                          <span class="meta-label">PoW Hash</span>
                          <span class="meta-val hash-inline mono">
                            <span>{shortHash(b.powHash, 14, 10)}</span>
                            <CopyButton value={b.powHash} label="Copy PoW hash" />
                          </span>
                        </div>
                      </Show>
                      <div class="meta-item">
                        <span class="meta-label">Nonce / Difficulty</span>
                        <span class="meta-val mono num">{`${b.nonce} · diff ${b.difficulty}`}</span>
                      </div>
                    </div>
                  </div>
                </Card>

                {/* Tabs Card */}
                <section class="card">
                  <div class="tabs" role="tablist">
                    <button
                      type="button"
                      role="tab"
                      aria-selected={tab() === "txs"}
                      class={tab() === "txs" ? "tab-btn active" : "tab-btn"}
                      onClick={() => setTab("txs")}
                    >
                      Transactions <span class="badge num">{b.txTotal}</span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={tab() === "events"}
                      class={tab() === "events" ? "tab-btn active" : "tab-btn"}
                      onClick={() => setTab("events")}
                    >
                      Events <span class="badge num">{b.eventTotal}</span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={tab() === "coinbase"}
                      class={tab() === "coinbase" ? "tab-btn active" : "tab-btn"}
                      onClick={() => setTab("coinbase")}
                    >
                      Coinbase
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={tab() === "json"}
                      class={tab() === "json" ? "tab-btn active" : "tab-btn"}
                      onClick={() => setTab("json")}
                    >
                      Raw JSON
                    </button>
                  </div>

                  <Show when={tab() === "txs"}>
                    <Show
                      when={b.transactions.length > 0}
                      fallback={<EmptyState message="Coinbase-only block — no user transactions." />}
                    >
                      <div class="table-wrap">
                        <table class="exp-table">
                          <thead>
                            <tr>
                              <th>Request Key</th>
                              <th>Status</th>
                              <th>Kind</th>
                              <th>Sender</th>
                              <th>Pact Preview</th>
                              <th class="right">Gas</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={b.transactions}>
                              {(tx) => (
                                <tr>
                                  <td>
                                    <TxLink requestKey={tx.hash} />
                                  </td>
                                  <td>
                                    <StatusBadge status={tx.status} />
                                  </td>
                                  <td>
                                    <span class={tx.kind === "cont" ? "badge badge-cyan" : "badge"}>
                                      {tx.kind}
                                    </span>
                                  </td>
                                  <td>
                                    <AccountLink account={tx.sender} />
                                  </td>
                                  <td>
                                    <div class="tx-code-preview">{tx.codePreview || "—"}</div>
                                  </td>
                                  <td class="right num">{tx.gas}</td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </div>
                    </Show>
                  </Show>

                  <Show when={tab() === "events"}>
                    <Show
                      when={b.events.length > 0}
                      fallback={<EmptyState message="No events emitted in this block." />}
                    >
                      <div class="table-wrap">
                        <table class="exp-table">
                          <thead>
                            <tr>
                              <th>Event</th>
                              <th>Request Key</th>
                              <th>Parameters</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={b.events}>
                              {(ev) => (
                                <tr>
                                  <td class="mono" style="font-weight:600;color:var(--kda-emerald)">
                                    {ev.qualifiedName}
                                  </td>
                                  <td>
                                    <TxLink requestKey={ev.requestKey} />
                                  </td>
                                  <td class="mono subtle" style="word-break:break-word">
                                    {ev.parameterText}
                                  </td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </div>
                    </Show>
                  </Show>

                  <Show when={tab() === "coinbase"}>
                    <div class="card-body">
                      <CodeTerminal title="Coinbase Output" code={prettyJson(b.coinbase)} lang="json" />
                    </div>
                  </Show>

                  <Show when={tab() === "json"}>
                    <div class="card-body">
                      <CodeTerminal
                        title={`block/${shortHash(b.hash, 10, 6)}.json`}
                        code={JSON.stringify(b, null, 2)}
                        lang="json"
                      />
                    </div>
                  </Show>
                </section>
              </>
            );
          }}
        </Show>
      </Show>
    </div>
  );
}
