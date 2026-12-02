import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { ArrowLeft } from "@barqjs/lucide/icons/arrow-left";
import { Box } from "@barqjs/lucide/icons/box";

import {
  fetchBlockDetail,
  formatKda,
  formatNumber,
  formatTimestamp,
  prettyJson,
  relativeTime,
  shortHash,
  type BlockDetail,
} from "../api.ts";
import {
  AccountLink,
  BlockLink,
  ChainBadge,
  CodeBlock,
  CopyButton,
  ErrorBanner,
  Link,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";

export function BlockDetailView(props: { readonly hash: string }) {
  const [detail, setDetail] = createSignal<BlockDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [tab, setTab] = createSignal<"txs" | "events" | "coinbase">("txs");

  let reqSeq = 0;

  createEffect(
    () => props.hash,
    (h) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchBlockDetail(h)
        .then((res) => {
          if (seq !== reqSeq) return;
          setDetail(res);
        })
        .catch((err) => {
          if (seq !== reqSeq) return;
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (seq === reqSeq) setLoading(false);
        });
    },
  );

  return (
    <div class="exp-stack">
      <div class="exp-page-head">
        <div>
          <Link to={{ kind: "blocks", chain: null, height: null }} class="exp-link exp-inline" title="Back to blocks">
            <ArrowLeft size={14} />
            <span>All Blocks</span>
          </Link>
          <h1 class="exp-title" style="margin-top: 6px">
            <Box size={20} />
            <span>
              Block {detail() ? `#${formatNumber(detail()!.height)}` : shortHash(props.hash, 10, 8)}
            </span>
            <Show when={detail()}>{(b) => <ChainBadge chainId={b().chainId} />}</Show>
          </h1>
        </div>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load block" detail={error() ?? ""} />
      </Show>

      <Show
        when={detail()}
        fallback={
          <div class="exp-card exp-empty">
            {loading() ? "Loading block details…" : `Block "${props.hash}" was not found in the index.`}
          </div>
        }
      >
        {(b) => (
          <div class="exp-stack">
            <div class="exp-card">
              <div class="exp-card-head">
                <h2 class="exp-card-title">Block Header</h2>
                <span style="font-size: 12.5px; color: var(--exp-text-muted)">
                  {formatTimestamp(b().creationTime)} ({relativeTime(b().creationTime)})
                </span>
              </div>
              <div class="exp-card-body">
                <div class="exp-kv">
                  <div class="exp-kv-key">Block Hash</div>
                  <div class="exp-kv-val exp-mono exp-inline">
                    <span>{b().hash}</span>
                    <CopyButton value={b().hash} label="Copy block hash" />
                  </div>

                  <div class="exp-kv-key">Height & Chain</div>
                  <div class="exp-kv-val exp-inline">
                    <span class="exp-mono">#{formatNumber(b().height)}</span>
                    <ChainBadge chainId={b().chainId} />
                  </div>

                  <div class="exp-kv-key">Parent Block</div>
                  <div class="exp-kv-val">
                    <Show when={b().parent} fallback={<span style="color: var(--exp-text-dim)">Genesis block</span>}>
                      {(p) => <BlockLink hash={p().hash} full />}
                    </Show>
                  </div>

                  <div class="exp-kv-key">Payload Hash</div>
                  <div class="exp-kv-val exp-mono exp-inline">
                    <span>{b().payloadHash}</span>
                    <CopyButton value={b().payloadHash} label="Copy payload hash" />
                  </div>

                  <div class="exp-kv-key">PoW Hash</div>
                  <div class="exp-kv-val exp-mono">{b().powHash}</div>

                  <div class="exp-kv-key">Difficulty / Nonce</div>
                  <div class="exp-kv-val exp-mono">
                    {b().difficulty} · nonce {b().nonce}
                  </div>

                  <div class="exp-kv-key">Total Gas Used</div>
                  <div class="exp-kv-val exp-mono">{formatKda(b().totalGasUsedInKda, 8)} KDA</div>

                  <Show when={b().neighbors.length > 0}>
                    <div class="exp-kv-key">Adjacent Neighbors</div>
                    <div class="exp-kv-val" style="display: flex; gap: 8px; flex-wrap: wrap">
                      <For each={b().neighbors}>
                        {(n) => (
                          <Link
                            to={{ kind: "block", hash: n.hash }}
                            class="exp-badge neutral exp-mono"
                            title={n.hash}
                          >
                            Ch {n.chainId}: {shortHash(n.hash, 6, 4)}
                          </Link>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>
              </div>
            </div>

            <div class="exp-card">
              <div class="exp-tabs">
                <button
                  type="button"
                  class={`exp-tab${tab() === "txs" ? " active" : ""}`}
                  onClick={() => setTab("txs")}
                >
                  Transactions <span class="exp-tab-count">{b().txTotal}</span>
                </button>
                <button
                  type="button"
                  class={`exp-tab${tab() === "events" ? " active" : ""}`}
                  onClick={() => setTab("events")}
                >
                  Events <span class="exp-tab-count">{b().eventTotal}</span>
                </button>
                <button
                  type="button"
                  class={`exp-tab${tab() === "coinbase" ? " active" : ""}`}
                  onClick={() => setTab("coinbase")}
                >
                  Coinbase
                </button>
              </div>

              <Show when={tab() === "txs"}>
                <Show
                  when={b().transactions.length > 0}
                  fallback={<div class="exp-empty">No user transactions in this block.</div>}
                >
                  <div class="exp-table-wrap">
                    <table class="exp-table">
                      <thead>
                        <tr>
                          <th>Request Key</th>
                          <th>Status</th>
                          <th>Sender</th>
                          <th>Code</th>
                          <th>Gas</th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={b().transactions}>
                          {(tx) => (
                            <tr>
                              <td>
                                <TxLink requestKey={tx.hash} />
                              </td>
                              <td>
                                <StatusBadge status={tx.status} />
                              </td>
                              <td>
                                <AccountLink account={tx.sender} />
                              </td>
                              <td>
                                <span class="exp-code-preview exp-mono">{tx.codePreview || "—"}</span>
                              </td>
                              <td class="exp-mono">{formatNumber(tx.gas)}</td>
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
                  when={b().events.length > 0}
                  fallback={<div class="exp-empty">No events in this block.</div>}
                >
                  <div class="exp-table-wrap">
                    <table class="exp-table">
                      <thead>
                        <tr>
                          <th>Event</th>
                          <th>Parameters</th>
                          <th>Request Key</th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={b().events}>
                          {(ev) => (
                            <tr>
                              <td class="exp-mono" style="font-weight: 600">
                                {ev.qualifiedName}
                              </td>
                              <td class="exp-mono" style="color: var(--exp-text-muted); max-width: 480px; word-break: break-all">
                                {ev.parameterText}
                              </td>
                              <td>
                                <TxLink requestKey={ev.requestKey} />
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
                <div class="exp-card-body">
                  <CodeBlock text={prettyJson(b().coinbase) || "(no coinbase output)"} />
                </div>
              </Show>
            </div>
          </div>
        )}
      </Show>
    </div>
  );
}
