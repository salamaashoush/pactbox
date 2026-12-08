import { For, Show, createEffect, createSignal, onCleanup } from "@barqjs/core";

import { fetchTxDetail } from "../api/graphql.ts";
import type { TxDetail } from "../api/types.ts";
import { IconArrowRight } from "../components/Icons.tsx";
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
import {
  formatKda,
  formatNumber,
  formatTimestamp,
  looksLikeAccountParam,
  parseEventParams,
  prettyJson,
  shortHash,
  txFeeKda,
} from "../lib/format.ts";
import { mode, pushToast, subscribeTxLive } from "../state/store.ts";

type TxTab = "transfers" | "events" | "signers" | "json";

export function TxDetailView(props: { readonly requestKey: string }) {
  const [tx, setTx] = createSignal<TxDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [err, setErr] = createSignal<string | null>(null);
  const [watching, setWatching] = createSignal(false);
  const [tab, setTab] = createSignal<TxTab>("transfers");

  let reqSeq = 0;
  createEffect(
    () => ({ rk: props.requestKey, m: mode() }),
    (cfg) => {
      if (!cfg.rk || cfg.m !== "indexer") {
        setLoading(false);
        return;
      }
      const mySeq = ++reqSeq;
      setLoading(true);
      setErr(null);

      void fetchTxDetail(cfg.rk)
        .then((res) => {
          if (mySeq !== reqSeq) return;
          setTx(res);
        })
        .catch((e) => {
          if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (mySeq === reqSeq) setLoading(false);
        });
    },
  );

  // Live WS subscription for pending -> mined transitions!
  createEffect(
    () => ({ rk: props.requestKey, m: mode(), status: tx()?.status ?? null, isLoading: loading() }),
    (cfg) => {
      if (cfg.m !== "indexer" || cfg.isLoading || !cfg.rk) return;
      if (cfg.status === "success" || cfg.status === "failure") {
        setWatching(false);
        return;
      }
      setWatching(true);
      const stop = subscribeTxLive(cfg.rk, (updated) => {
        const prevStatus = tx()?.status;
        setTx(updated);
        if (updated.status !== "pending") {
          setWatching(false);
          if (prevStatus === "pending" || prevStatus === undefined) {
            pushToast(
              `Transaction ${shortHash(updated.hash, 8, 6)} mined (${updated.status})`,
              updated.status === "success" ? "success" : "error",
            );
          }
        }
      });
      onCleanup(() => {
        stop();
        setWatching(false);
      });
    },
  );

  const gasPct = (t: TxDetail): number => {
    if (t.gasLimit <= 0) return 0;
    return Math.min(100, Math.round((t.gas / t.gasLimit) * 100));
  };

  return (
    <div class="stack">
      <div class="breadcrumb">
        <Link to={{ kind: "txs", chain: null, account: null, q: null }}>Transactions</Link>
        <span>/</span>
        <span class="mono">{shortHash(props.requestKey, 12, 10)}</span>
      </div>

      <Show when={mode() === "rest"}>
        <Card title="Transaction lookup requires indexer">
          <EmptyState
            message="Direct transaction lookup by request key needs the GraphQL indexer."
            hint="Browse Blocks to inspect payloads directly over REST, or start the node with --indexer."
          />
        </Card>
      </Show>

      <Show when={err() !== null}>
        <div class="exp-banner danger">{err()}</div>
      </Show>

      <Show when={mode() === "indexer"}>
        <Show when={!loading()} fallback={<Card title="Loading transaction…"><SkeletonRows count={7} /></Card>}>
          <Show
            when={tx() !== null}
            fallback={
              <Card title="Waiting for transaction">
                <EmptyState
                  message={`Transaction ${props.requestKey} is not indexed yet.`}
                  hint={
                    watching()
                      ? "Listening live over WebSocket — this view will update automatically the moment it lands in a block."
                      : "Double-check the request key or network."
                  }
                />
              </Card>
            }
          >
            {() => {
              const t = tx()!;
              const fee = txFeeKda(t.gas, t.gasPrice);
              const pct = gasPct(t);
              const xchainTransfer = t.transfers.find((tr) => tr.crossChain !== null) ?? null;
              const hasSpv = t.kind === "cont" || Boolean(t.continuation) || xchainTransfer !== null;

              return (
                <>
                  {/* Status Banner */}
                  <div
                    class={
                      t.status === "success"
                        ? "exp-banner success"
                        : t.status === "failure"
                          ? "exp-banner danger"
                          : "exp-banner warn"
                    }
                  >
                    <div class="exp-banner-body">
                      <StatusBadge status={t.status} />
                      <span class={t.kind === "cont" ? "badge badge-cyan" : "badge"}>
                        {t.kind === "cont" ? "Continuation (SPV)" : "Execution"}
                      </span>
                      <ChainBadge chainId={t.chainId} />
                      <span class="hash-inline mono" style="font-size:0.8rem">
                        <span>{t.hash}</span>
                        <CopyButton value={t.hash} label="Copy request key" />
                      </span>
                    </div>
                    <Show when={watching()}>
                      <span class="badge badge-amber">Live watching…</span>
                    </Show>
                  </div>

                  {/* Cross-Chain SPV Continuation Pipeline */}
                  <Show when={hasSpv}>
                    <div class="spv-flow">
                      <div class="spv-node">
                        <span class="meta-label">Origin</span>
                        <div class="row-inline">
                          <ChainBadge chainId={t.chainId} />
                          <Show when={t.pactId !== null}>
                            <span class="mono" style="font-size:0.78rem">
                              {`Pact ID: ${shortHash(t.pactId!, 10, 8)}`}
                            </span>
                          </Show>
                        </div>
                      </div>

                      <div class="spv-arrow">
                        <span>{t.step !== null ? `Step ${t.step}` : "SPV Proof"}</span>
                        <IconArrowRight size={14} />
                      </div>

                      <div class="spv-node">
                        <span class="meta-label">
                          {xchainTransfer ? "Counterpart Chain" : "Continuation"}
                        </span>
                        <Show
                          when={xchainTransfer?.crossChain}
                          fallback={
                            <span class="subtle">
                              {t.rollback ? "Rollback step" : t.proof ? "SPV proof attached" : "Multi-step pact"}
                            </span>
                          }
                        >
                          <div class="row-inline">
                            <ChainBadge chainId={xchainTransfer!.crossChain!.chainId} />
                            <TxLink requestKey={xchainTransfer!.crossChain!.requestKey} />
                          </div>
                        </Show>
                      </div>
                    </div>
                  </Show>

                  {/* Metadata + Visual Gas Breakdown Meter */}
                  <div class="two-col">
                    <Card title="Transaction Overview">
                      <div class="meta-grid">
                        <div class="meta-item">
                          <span class="meta-label">Block</span>
                          <span class="meta-val">
                            <Show when={t.block !== null} fallback={<span class="badge badge-amber">Mempool</span>}>
                              <BlockLink hash={t.block!.hash} height={t.block!.height} />
                            </Show>
                          </span>
                        </div>
                        <div class="meta-item">
                          <span class="meta-label">Sender</span>
                          <span class="meta-val">
                            <AccountLink account={t.sender} />
                          </span>
                        </div>
                        <div class="meta-item">
                          <span class="meta-label">Timestamp</span>
                          <span class="meta-val">
                            <RelativeTime iso={t.block?.creationTime ?? t.creationTime} />
                            <div class="subtle">{formatTimestamp(t.block?.creationTime ?? t.creationTime)}</div>
                          </span>
                        </div>
                        <div class="meta-item">
                          <span class="meta-label">Network · Nonce</span>
                          <span class="meta-val mono">{`${t.networkId} · ${shortHash(t.nonce, 14, 6)}`}</span>
                        </div>
                        <Show when={t.transactionId !== null}>
                          <div class="meta-item">
                            <span class="meta-label">Tx ID / TTL</span>
                            <span class="meta-val num">{`#${t.transactionId} · TTL ${formatNumber(t.ttl)}s`}</span>
                          </div>
                        </Show>
                      </div>
                    </Card>

                    <Card
                      title="Gas Breakdown"
                      action={<span class="badge badge-emerald num">{`${fee} KDA`}</span>}
                    >
                      <div class="stack" style="gap:0.65rem">
                        <div class="row-between">
                          <span class="muted">Gas Consumed / Limit</span>
                          <span class="mono num" style="font-weight:600">
                            {`${formatNumber(t.gas)} / ${formatNumber(t.gasLimit)} (${pct}%)`}
                          </span>
                        </div>
                        <div class="gas-meter-track" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                          <div class={pct > 85 ? "gas-meter-fill high" : "gas-meter-fill"} style={`width:${pct}%`} />
                        </div>
                        <div class="meta-grid">
                          <div class="meta-item">
                            <span class="meta-label">Gas Price</span>
                            <span class="meta-val mono num">{`${t.gasPrice} KDA`}</span>
                          </div>
                          <div class="meta-item">
                            <span class="meta-label">Exact Fee Paid</span>
                            <span class="meta-val mono num" style="color:var(--kda-emerald);font-weight:600">
                              {`${fee} KDA`}
                            </span>
                          </div>
                        </div>
                      </div>
                    </Card>
                  </div>

                  {/* Pact Code + Result / Env-Data in Forged Terminal */}
                  <div class="two-col">
                    <Show when={t.code !== null && t.code !== ""}>
                      <CodeTerminal title="Pact Code" code={t.code!} lang="pact" lineNumbers />
                    </Show>
                    <div class="stack">
                      <CodeTerminal
                        title={t.badResult ? "Error Result" : "Execution Result"}
                        code={prettyJson(t.badResult ?? t.goodResult ?? "{}")}
                        lang="json"
                      />
                      <Show when={t.data && t.data !== "{}" && t.data !== "null"}>
                        <CodeTerminal title="env-data" code={prettyJson(t.data)} lang="json" />
                      </Show>
                    </div>
                  </div>

                  {/* Signers & Capabilities + Transfers / Events / Raw JSON Tabs */}
                  <section class="card">
                    <div class="tabs" role="tablist">
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab() === "transfers"}
                        class={tab() === "transfers" ? "tab-btn active" : "tab-btn"}
                        onClick={() => setTab("transfers")}
                      >
                        Transfers <span class="badge num">{t.transfers.length}</span>
                      </button>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab() === "events"}
                        class={tab() === "events" ? "tab-btn active" : "tab-btn"}
                        onClick={() => setTab("events")}
                      >
                        Events <span class="badge num">{t.events.length}</span>
                      </button>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab() === "signers"}
                        class={tab() === "signers" ? "tab-btn active" : "tab-btn"}
                        onClick={() => setTab("signers")}
                      >
                        Signers & Capabilities <span class="badge num">{t.signers.length}</span>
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

                    <Show when={tab() === "transfers"}>
                      <Show
                        when={t.transfers.length > 0}
                        fallback={<EmptyState message="No fungible transfers recorded for this transaction." />}
                      >
                        <div class="table-wrap">
                          <table class="exp-table">
                            <thead>
                              <tr>
                                <th>Module</th>
                                <th>From</th>
                                <th>To</th>
                                <th class="right">Amount</th>
                                <th>Cross-Chain</th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={t.transfers}>
                                {(tr) => (
                                  <tr>
                                    <td class="mono">{tr.moduleName}</td>
                                    <td>
                                      <AccountLink account={tr.senderAccount} />
                                    </td>
                                    <td>
                                      <AccountLink account={tr.receiverAccount} />
                                    </td>
                                    <td class="right mono num" style="font-weight:600">
                                      {formatKda(tr.amount, 8)}
                                    </td>
                                    <td>
                                      <Show when={tr.crossChain !== null} fallback={<span class="subtle">—</span>}>
                                        <span class="row-inline">
                                          <ChainBadge chainId={tr.crossChain!.chainId} />
                                          <TxLink requestKey={tr.crossChain!.requestKey} />
                                        </span>
                                      </Show>
                                    </td>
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
                        when={t.events.length > 0}
                        fallback={<EmptyState message="No events emitted." />}
                      >
                        <div class="table-wrap">
                          <table class="exp-table">
                            <thead>
                              <tr>
                                <th>#</th>
                                <th>Event</th>
                                <th>Decoded Parameters</th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={t.events}>
                                {(ev) => (
                                  <tr>
                                    <td class="num subtle">{ev.orderIndex}</td>
                                    <td class="mono" style="font-weight:600;color:var(--kda-emerald)">
                                      {ev.qualifiedName}
                                    </td>
                                    <td>
                                      <div class="pill-bar">
                                        <For each={parseEventParams(ev.parameterText)}>
                                          {(param) => (
                                            <Show
                                              when={looksLikeAccountParam(param)}
                                              fallback={<span class="badge mono">{JSON.stringify(param)}</span>}
                                            >
                                              <AccountLink account={String(param)} />
                                            </Show>
                                          )}
                                        </For>
                                      </div>
                                    </td>
                                  </tr>
                                )}
                              </For>
                            </tbody>
                          </table>
                        </div>
                      </Show>
                    </Show>

                    <Show when={tab() === "signers"}>
                      <div class="card-body stack">
                        <Show
                          when={t.signers.length > 0}
                          fallback={<EmptyState message="No signers attached." />}
                        >
                          <For each={t.signers}>
                            {(s, idx) => (
                              <div class="guard-box">
                                <div class="row-between">
                                  <span class="hash-inline">
                                    <span class="badge badge-cyan">{s.scheme || "ED25519"}</span>
                                    <code style="font-size:0.77rem;word-break:break-all">{s.pubkey}</code>
                                    <CopyButton value={s.pubkey} label="Copy public key" />
                                  </span>
                                  <span class="subtle num">{`Signer #${idx() + 1}`}</span>
                                </div>
                                <Show when={s.clist.length > 0} fallback={<span class="subtle">Unscoped signer (no clist)</span>}>
                                  <div class="pill-bar">
                                    <For each={s.clist}>
                                      {(cap) => (
                                        <span class="badge badge-emerald mono">
                                          {`${cap.name}(${cap.args})`}
                                        </span>
                                      )}
                                    </For>
                                  </div>
                                </Show>
                              </div>
                            )}
                          </For>
                        </Show>
                      </div>
                    </Show>

                    <Show when={tab() === "json"}>
                      <div class="card-body">
                        <CodeTerminal
                          title={`tx/${shortHash(t.hash, 10, 6)}.json`}
                          code={JSON.stringify(t, null, 2)}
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
      </Show>
    </div>
  );
}
