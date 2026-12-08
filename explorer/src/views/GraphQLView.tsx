import { For, Show, createEffect, createSignal } from "@barqjs/core";

import {
  fetchIntrospectionSchema,
  gqlRaw,
  type IntrospectionSummary,
  type RawGqlResponse,
} from "../api/graphql.ts";
import { IconPlay } from "../components/Icons.tsx";
import { Card, CodeTerminal, EmptyState, SkeletonRows } from "../components/ui.tsx";
import { formatBytes, prettyJson } from "../lib/format.ts";
import { mode } from "../state/store.ts";

interface PresetQuery {
  readonly id: string;
  readonly label: string;
  readonly query: string;
  readonly variables: string;
}

const PRESETS: readonly PresetQuery[] = [
  {
    id: "network",
    label: "Network Info",
    query: `query NetworkOverview {
  networkInfo {
    networkId
    apiVersion
    numberOfChains
    transactionCount
    coinsInCirculation
  }
  lastBlockHeight
}`,
    variables: "{}",
  },
  {
    id: "blocks",
    label: "Latest Blocks",
    query: `query LatestBlocks($first: Int!) {
  blocksFromDepth(minimumDepth: 0, first: $first) {
    totalCount
    edges {
      node {
        chainId
        height
        hash
        creationTime
        totalGasUsedInKda
      }
    }
  }
}`,
    variables: '{\n  "first": 10\n}',
  },
  {
    id: "txs",
    label: "Recent Transactions",
    query: `query RecentTxs($first: Int!) {
  transactions(first: $first) {
    totalCount
    edges {
      node {
        hash
        cmd {
          meta { chainId sender gasLimit gasPrice }
          payload {
            ... on ExecutionPayload { code }
          }
        }
        result {
          ... on TransactionResult { gas goodResult badResult }
        }
      }
    }
  }
}`,
    variables: '{\n  "first": 10\n}',
  },
  {
    id: "events",
    label: "coin.TRANSFER Events",
    query: `query CoinTransfers($first: Int!) {
  events(qualifiedEventName: "coin.TRANSFER", first: $first) {
    totalCount
    edges {
      node {
        chainId
        height
        requestKey
        parameterText
      }
    }
  }
}`,
    variables: '{\n  "first": 15\n}',
  },
  {
    id: "pact",
    label: "Pact Read Query",
    query: `query PactRead($chainId: String!, $code: String!) {
  pactQuery(pactQuery: [{ chainId: $chainId, code: $code }]) {
    chainId
    status
    result
    error
  }
}`,
    variables: '{\n  "chainId": "0",\n  "code": "(list-modules)"\n}',
  },
];

export function GraphQLView() {
  const [queryText, setQueryText] = createSignal(PRESETS[0]!.query);
  const [varsText, setVarsText] = createSignal(PRESETS[0]!.variables);
  const [varsOpen, setVarsOpen] = createSignal(false);
  const [running, setRunning] = createSignal(false);
  const [response, setResponse] = createSignal<RawGqlResponse | null>(null);
  const [err, setErr] = createSignal<string | null>(null);

  const [rightTab, setRightTab] = createSignal<"response" | "schema">("response");
  const [schema, setSchema] = createSignal<IntrospectionSummary | null>(null);
  const [schemaLoading, setSchemaLoading] = createSignal(false);
  const [schemaFilter, setSchemaFilter] = createSignal("");

  const execute = async () => {
    if (running()) return;
    setRunning(true);
    setErr(null);
    setRightTab("response");
    let parsedVars: Record<string, unknown> | undefined;
    const rawVars = varsText().trim();
    if (rawVars !== "" && rawVars !== "{}") {
      try {
        const parsed: unknown = JSON.parse(rawVars);
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          parsedVars = parsed as Record<string, unknown>;
        } else {
          setErr("Variables must be a JSON object.");
          setRunning(false);
          return;
        }
      } catch (e) {
        setErr(`Invalid variables JSON: ${e instanceof Error ? e.message : String(e)}`);
        setRunning(false);
        return;
      }
    }

    try {
      const res = await gqlRaw(queryText(), parsedVars);
      setResponse(res);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setRunning(false);
    }
  };

  // Load schema lazily when schema tab opened
  createEffect(
    () => ({ tab: rightTab(), m: mode() }),
    (cfg) => {
      if (cfg.tab !== "schema" || cfg.m !== "indexer" || schema() !== null || schemaLoading()) return;
      setSchemaLoading(true);
      void fetchIntrospectionSchema()
        .then((s) => setSchema(s))
        .catch((e) => setErr(e instanceof Error ? e.message : String(e)))
        .finally(() => setSchemaLoading(false));
    },
  );

  const loadPreset = (preset: PresetQuery) => {
    setQueryText(preset.query);
    setVarsText(preset.variables);
    setVarsOpen(preset.variables.trim() !== "{}");
  };

  const onEditorKeyDown = (e: KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      void execute();
    }
  };

  const filteredQueries = () => {
    const q = schemaFilter().trim().toLowerCase();
    const list = schema()?.queries ?? [];
    return q ? list.filter((f) => f.name.toLowerCase().includes(q)) : list;
  };

  const filteredSubs = () => {
    const q = schemaFilter().trim().toLowerCase();
    const list = schema()?.subscriptions ?? [];
    return q ? list.filter((f) => f.name.toLowerCase().includes(q)) : list;
  };

  return (
    <Show
      when={mode() !== "rest"}
      fallback={
        <Card title="Offline GraphQL Workspace">
          <EmptyState
            message="GraphQL endpoint (/graphql) is disabled on this node."
            hint="Start your node with --indexer <db> (default in `pact devnet start`) to query the GraphQL schema."
          />
        </Card>
      }
    >
      <div class="gql-layout">
        {/* Preset Sidebar */}
        <Card title="Presets">
          <div class="outline-list">
            <For each={PRESETS}>
              {(preset) => (
                <button
                  type="button"
                  class="outline-item"
                  onClick={() => loadPreset(preset)}
                >
                  <span class="outline-kind">Q</span>
                  <span class="truncate">{preset.label}</span>
                </button>
              )}
            </For>
          </div>
          <div class="subtle" style="margin-top:0.8rem;padding-top:0.65rem;border-top:1px solid var(--kda-border)">
            100% offline workspace. Press <span class="exp-kbd">⌘↵</span> to execute.
          </div>
        </Card>

        {/* Editor + Response / Schema Explorer */}
        <div class="gql-panes">
          <div class="stack">
            <div class="terminal">
              <div class="terminal-head">
                <span class="terminal-title">
                  <span class="terminal-dots" aria-hidden="true">
                    <span />
                    <span />
                    <span />
                  </span>
                  <span>GraphQL Operation</span>
                </span>
                <div class="row-inline">
                  <button
                    type="button"
                    class="btn btn-sm"
                    style="background:transparent;border-color:rgba(236,244,241,0.16);color:#93aba4"
                    onClick={() => setVarsOpen(!varsOpen())}
                  >
                    {varsOpen() ? "Hide Variables" : "Variables"}
                  </button>
                  <button
                    type="button"
                    class="btn btn-sm btn-primary"
                    disabled={running()}
                    onClick={() => void execute()}
                  >
                    <IconPlay size={12} />
                    {running() ? "Running…" : "Run"}
                  </button>
                </div>
              </div>

              <textarea
                class="gql-editor"
                spellcheck={false}
                aria-label="GraphQL query editor"
                value={queryText()}
                onInput={(e: Event) => setQueryText((e.currentTarget as HTMLTextAreaElement).value)}
                onKeyDown={onEditorKeyDown}
              />

              <Show when={varsOpen()}>
                <div style="border-top:1px solid var(--kda-term-border-soft)">
                  <div class="terminal-head" style="padding:0.35rem 0.9rem;font-size:0.72rem">
                    <span>Query Variables (JSON)</span>
                  </div>
                  <textarea
                    class="gql-editor"
                    style="min-height:92px"
                    spellcheck={false}
                    aria-label="GraphQL variables JSON"
                    value={varsText()}
                    onInput={(e: Event) => setVarsText((e.currentTarget as HTMLTextAreaElement).value)}
                    onKeyDown={onEditorKeyDown}
                  />
                </div>
              </Show>
            </div>

            <Show when={err() !== null}>
              <div class="exp-banner danger">{err()}</div>
            </Show>
          </div>

          <section class="card">
            <div class="tabs" role="tablist">
              <button
                type="button"
                role="tab"
                aria-selected={rightTab() === "response"}
                class={rightTab() === "response" ? "tab-btn active" : "tab-btn"}
                onClick={() => setRightTab("response")}
              >
                Response
                <Show when={response() !== null}>
                  <span class={response()!.status < 400 ? "badge badge-emerald num" : "badge badge-rose num"}>
                    {response()!.status}
                  </span>
                </Show>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={rightTab() === "schema"}
                class={rightTab() === "schema" ? "tab-btn active" : "tab-btn"}
                onClick={() => setRightTab("schema")}
              >
                Schema Explorer
              </button>
            </div>

            <Show when={rightTab() === "response"}>
              <div class="card-body">
                <Show
                  when={response() !== null}
                  fallback={
                    <EmptyState
                      message="Run a query to inspect the GraphQL response."
                      hint="Select a preset on the left or press ⌘+Enter."
                    />
                  }
                >
                  {() => {
                    const r = response()!;
                    return (
                      <div class="stack" style="gap:0.65rem">
                        <div class="row-inline">
                          <span class={r.status < 400 ? "badge badge-emerald num" : "badge badge-rose num"}>
                            {`HTTP ${r.status}`}
                          </span>
                          <span class="badge num">{`${r.durationMs} ms`}</span>
                          <span class="badge num">{formatBytes(r.bytes)}</span>
                        </div>
                        <CodeTerminal
                          title="response.json"
                          code={prettyJson(r.text)}
                          lang="json"
                        />
                      </div>
                    );
                  }}
                </Show>
              </div>
            </Show>

            <Show when={rightTab() === "schema"}>
              <div class="card-body stack">
                <input
                  class="input mono"
                  type="search"
                  placeholder="Filter fields…"
                  value={schemaFilter()}
                  onInput={(e: Event) => setSchemaFilter((e.currentTarget as HTMLInputElement).value)}
                />
                <Show when={!schemaLoading()} fallback={<SkeletonRows count={6} />}>
                  <Show when={schema() !== null} fallback={<EmptyState message="Schema unavailable." />}>
                    <div class="stack" style="max-height:420px;overflow-y:auto;gap:0.75rem">
                      <div>
                        <div class="meta-label" style="margin-bottom:0.35rem">
                          {`Queries (${filteredQueries().length})`}
                        </div>
                        <div class="stack" style="gap:0.35rem">
                          <For each={filteredQueries()}>
                            {(f) => (
                              <div class="guard-box" style="padding:0.45rem 0.65rem">
                                <div class="row-between">
                                  <code style="color:var(--kda-emerald);font-weight:600;font-size:0.78rem">
                                    {f.name}
                                  </code>
                                  <code class="subtle" style="font-size:0.72rem">{f.type}</code>
                                </div>
                                <Show when={f.args.length > 0}>
                                  <code class="subtle" style="font-size:0.71rem">
                                    {`(${f.args.map((a) => `${a.name}: ${a.type}`).join(", ")})`}
                                  </code>
                                </Show>
                              </div>
                            )}
                          </For>
                        </div>
                      </div>

                      <div>
                        <div class="meta-label" style="margin-bottom:0.35rem">
                          {`Subscriptions (${filteredSubs().length})`}
                        </div>
                        <div class="stack" style="gap:0.35rem">
                          <For each={filteredSubs()}>
                            {(f) => (
                              <div class="guard-box" style="padding:0.45rem 0.65rem">
                                <div class="row-between">
                                  <code style="color:var(--kda-cyan);font-weight:600;font-size:0.78rem">
                                    {f.name}
                                  </code>
                                  <code class="subtle" style="font-size:0.72rem">{f.type}</code>
                                </div>
                              </div>
                            )}
                          </For>
                        </div>
                      </div>
                    </div>
                  </Show>
                </Show>
              </div>
            </Show>
          </section>
        </div>
      </div>
    </Show>
  );
}
