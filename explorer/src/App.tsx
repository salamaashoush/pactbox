import { Match, Show, Switch, createEffect, createSignal, onCleanup } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";
import { Box } from "@barqjs/lucide/icons/box";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { Layers } from "@barqjs/lucide/icons/layers";
import { Moon } from "@barqjs/lucide/icons/moon";
import { Pause } from "@barqjs/lucide/icons/pause";
import { Play } from "@barqjs/lucide/icons/play";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Search } from "@barqjs/lucide/icons/search";
import { Sun } from "@barqjs/lucide/icons/sun";
import { Terminal } from "@barqjs/lucide/icons/terminal";
import { Zap } from "@barqjs/lucide/icons/zap";

import {
  IndexerUnavailableError,
  fetchNodeFallback,
  fetchOverview,
  getApiBase,
  probeHashType,
  type NodeFallbackInfo,
  type OverviewData,
} from "./api.ts";
import { ErrorBanner, Link } from "./components/ui.tsx";
import { currentRoute, navigate } from "./router.ts";
import { AccountView } from "./views/AccountView.tsx";
import { BlockDetailView } from "./views/BlockDetailView.tsx";
import { BlocksView } from "./views/BlocksView.tsx";
import { EventsView } from "./views/EventsView.tsx";
import { OverviewView } from "./views/OverviewView.tsx";
import { TransactionsView } from "./views/TransactionsView.tsx";
import { TxDetailView } from "./views/TxDetailView.tsx";

const THEME_STORAGE_KEY = "pact-explorer:theme";

function loadInitialTheme(): "dark" | "light" {
  try {
    const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark") return saved;
  } catch {
    // Ignore storage errors.
  }
  return "dark";
}

export function App() {
  const [theme, setTheme] = createSignal<"dark" | "light">(loadInitialTheme());
  const [overview, setOverview] = createSignal<OverviewData | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [indexerMissing, setIndexerMissing] = createSignal(false);
  const [fallbackNode, setFallbackNode] = createSignal<NodeFallbackInfo | null>(null);
  const [live, setLive] = createSignal(true);
  const [tick, setTick] = createSignal(0);
  const [searchQuery, setSearchQuery] = createSignal("");
  const [searching, setSearching] = createSignal(false);
  let searchInputRef: HTMLInputElement | undefined;

  createEffect(
    () => theme(),
    (mode) => {
      document.documentElement.setAttribute("data-theme", mode);
      try {
        window.localStorage.setItem(THEME_STORAGE_KEY, mode);
      } catch {
        // Ignore storage errors.
      }
    },
  );

  // Global keyboard shortcut (`/` or `⌘K` / `Ctrl+K`) to focus omnibox search.
  const onKeyDown = (e: KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      searchInputRef?.focus();
      searchInputRef?.select();
      return;
    }
    if (
      e.key === "/" &&
      document.activeElement?.tagName !== "INPUT" &&
      document.activeElement?.tagName !== "TEXTAREA" &&
      document.activeElement?.tagName !== "SELECT"
    ) {
      e.preventDefault();
      searchInputRef?.focus();
    }
  };
  window.addEventListener("keydown", onKeyDown);
  onCleanup(() => window.removeEventListener("keydown", onKeyDown));

  let overviewSeq = 0;
  const refreshOverview = () => {
    const seq = ++overviewSeq;
    void fetchOverview()
      .then((data) => {
        if (seq !== overviewSeq) return;
        setOverview(data);
        setIndexerMissing(false);
        setError(null);
      })
      .catch((err) => {
        if (seq !== overviewSeq) return;
        if (err instanceof IndexerUnavailableError) {
          setIndexerMissing(true);
          setError(null);
          void fetchNodeFallback().then((info) => {
            if (seq === overviewSeq) setFallbackNode(info);
          });
        } else {
          setError(err instanceof Error ? err.message : String(err));
        }
      })
      .finally(() => {
        if (seq === overviewSeq) setLoading(false);
      });
  };

  createEffect(
    () => tick(),
    () => {
      refreshOverview();
    },
  );

  // Auto-refresh every 3 seconds when Live mode is enabled.
  createEffect(
    () => live(),
    (isLive) => {
      if (!isLive) return;
      const id = setInterval(() => {
        if (document.visibilityState === "visible") {
          setTick((n) => n + 1);
        }
      }, 3000);
      return () => clearInterval(id);
    },
  );

  const handleSearch = async (e: Event) => {
    e.preventDefault();
    const raw = searchQuery().trim();
    if (!raw || searching()) return;
    setSearching(true);
    try {
      if (/^\d+$/.test(raw)) {
        navigate({ kind: "blocks", chain: null, height: Number(raw) });
        return;
      }
      if (/^([kwrctu]:|sender0\d$|coin-faucet$)/i.test(raw)) {
        navigate({ kind: "account", accountName: raw });
        return;
      }
      if (/^[A-Za-z0-9_-]{42,44}$/.test(raw)) {
        const kind = await probeHashType(raw);
        if (kind === "block") {
          navigate({ kind: "block", hash: raw });
        } else {
          navigate({ kind: "tx", requestKey: raw });
        }
        return;
      }
      if (/^[a-z0-9_.-]+\.[A-Z_][A-Z0-9_-]*$/.test(raw)) {
        navigate({ kind: "events", name: raw, chain: null });
        return;
      }
      navigate({ kind: "txs", chain: null, account: null, q: raw });
    } finally {
      setSearching(false);
    }
  };

  const chains = () => {
    const net = overview()?.networkInfo;
    if (net) return [...net.nodeChains].sort((a, b) => Number(a) - Number(b));
    return fallbackNode()?.chains ?? [];
  };

  const networkLabel = () => overview()?.networkInfo.networkId ?? fallbackNode()?.networkId ?? "development";

  const graphqlHref = () => `${getApiBase()}/graphql`;

  return (
    <div class="exp-shell">
      <header class="exp-header">
        <div class="exp-header-inner">
          <Link to={{ kind: "overview" }} class="exp-brand">
            <span class="exp-brand-mark">K</span>
            <span>Chainweb Explorer</span>
          </Link>

          <span class="exp-net-pill" title="Connected Kadena network">
            <span class="exp-pulse" />
            <span>{networkLabel()}</span>
            <Show when={chains().length > 0}>
              <span>· {chains().length}ch</span>
            </Show>
          </span>

          <form class="exp-search-form" onSubmit={(e: Event) => void handleSearch(e)}>
            <span class="exp-search-icon">
              <Search size={15} />
            </span>
            <input
              ref={(el: HTMLInputElement) => {
                searchInputRef = el;
              }}
              type="search"
              class="exp-search-input"
              placeholder="Search request key, block hash, height, account (k:…), or Pact code…"
              value={searchQuery()}
              onInput={(e: Event) => setSearchQuery((e.currentTarget as HTMLInputElement).value)}
            />
            <span class="exp-search-kbd">⌘K</span>
          </form>

          <nav class="exp-nav" aria-label="Primary">
            <Link
              to={{ kind: "overview" }}
              class={currentRoute().kind === "overview" ? "exp-nav-link active" : "exp-nav-link"}
            >
              <Layers size={14} />
              Overview
            </Link>
            <Link
              to={{ kind: "blocks", chain: null, height: null }}
              class={
                currentRoute().kind === "blocks" || currentRoute().kind === "block"
                  ? "exp-nav-link active"
                  : "exp-nav-link"
              }
            >
              <Box size={14} />
              Blocks
            </Link>
            <Link
              to={{ kind: "txs", chain: null, account: null, q: null }}
              class={
                currentRoute().kind === "txs" || currentRoute().kind === "tx"
                  ? "exp-nav-link active"
                  : "exp-nav-link"
              }
            >
              <Activity size={14} />
              Txs
            </Link>
            <Link
              to={{ kind: "events", name: null, chain: null }}
              class={currentRoute().kind === "events" ? "exp-nav-link active" : "exp-nav-link"}
            >
              <Zap size={14} />
              Events
            </Link>
          </nav>

          <div class="exp-header-actions">
            <button
              type="button"
              class={`exp-icon-btn${live() ? " live" : ""}`}
              title={live() ? "Pause live auto-refresh" : "Resume live auto-refresh (3s)"}
              onClick={() => setLive(!live())}
            >
              <Show when={live()} fallback={<Play size={13} />}>
                <Pause size={13} />
              </Show>
              <span>{live() ? "Live" : "Paused"}</span>
            </button>

            <button
              type="button"
              class="exp-icon-btn"
              title="Refresh now"
              aria-label="Refresh"
              onClick={() => setTick((n) => n + 1)}
            >
              <RefreshCw size={14} />
            </button>

            <a
              href={graphqlHref()}
              target="_blank"
              rel="noopener noreferrer"
              class="exp-icon-btn"
              title="Open GraphiQL Explorer"
            >
              <Terminal size={14} />
              <span>GraphQL</span>
              <ExternalLink size={11} />
            </a>

            <button
              type="button"
              class="exp-icon-btn"
              title="Toggle light/dark theme"
              aria-label="Toggle theme"
              onClick={() => setTheme(theme() === "dark" ? "light" : "dark")}
            >
              <Show when={theme() === "dark"} fallback={<Moon size={14} />}>
                <Sun size={14} />
              </Show>
            </button>
          </div>
        </div>
      </header>

      <main class="exp-main">
        <Show when={indexerMissing()}>
          <ErrorBanner
            warn
            title="Indexer is disabled on this node"
            detail={
              fallbackNode()
                ? `Connected to ${fallbackNode()!.networkId} (${fallbackNode()!.chains.length} chains, cut height ${fallbackNode()!.height ?? "—"}), but the GraphQL indexer is not mounted. Start the devnet with \`pact devnet start\` or \`pact server --indexer <db>\` to enable block, transaction, account, and event indexing.`
                : "Start the node with `--indexer <db>` (enabled by default in `pact devnet start`) to query blocks, transactions, accounts, and events."
            }
          />
        </Show>

        <Show when={!indexerMissing() && error() !== null}>
          <ErrorBanner title="Connection error" detail={error() ?? ""} />
        </Show>

        <Show when={!indexerMissing()}>
          <Switch>
            <Match when={currentRoute().kind === "overview"}>
              <OverviewView data={overview()} loading={loading()} />
            </Match>
            <Match when={currentRoute().kind === "blocks"}>
              <BlocksView
                chain={(() => {
                  const r = currentRoute();
                  return r.kind === "blocks" ? r.chain : null;
                })()}
                height={(() => {
                  const r = currentRoute();
                  return r.kind === "blocks" ? r.height : null;
                })()}
                chains={chains()}
                tick={tick()}
              />
            </Match>
            <Match when={currentRoute().kind === "block"}>
              <BlockDetailView
                hash={(() => {
                  const r = currentRoute();
                  return r.kind === "block" ? r.hash : "";
                })()}
              />
            </Match>
            <Match when={currentRoute().kind === "txs"}>
              <TransactionsView
                chain={(() => {
                  const r = currentRoute();
                  return r.kind === "txs" ? r.chain : null;
                })()}
                account={(() => {
                  const r = currentRoute();
                  return r.kind === "txs" ? r.account : null;
                })()}
                q={(() => {
                  const r = currentRoute();
                  return r.kind === "txs" ? r.q : null;
                })()}
                chains={chains()}
                tick={tick()}
              />
            </Match>
            <Match when={currentRoute().kind === "tx"}>
              <TxDetailView
                requestKey={(() => {
                  const r = currentRoute();
                  return r.kind === "tx" ? r.requestKey : "";
                })()}
              />
            </Match>
            <Match when={currentRoute().kind === "account"}>
              <AccountView
                accountName={(() => {
                  const r = currentRoute();
                  return r.kind === "account" ? r.accountName : "";
                })()}
              />
            </Match>
            <Match when={currentRoute().kind === "events"}>
              <EventsView
                name={(() => {
                  const r = currentRoute();
                  return r.kind === "events" ? r.name : null;
                })()}
                chain={(() => {
                  const r = currentRoute();
                  return r.kind === "events" ? r.chain : null;
                })()}
                chains={chains()}
                tick={tick()}
              />
            </Match>
          </Switch>
        </Show>
      </main>

      <footer class="exp-footer">
        <div class="exp-footer-inner">
          <span>Kadena Chainweb Devnet Explorer · Built with Barq & Arc</span>
          <span class="exp-mono">
            eckoWALLET Block Explorer URL: {window.location.origin}/explorer
          </span>
        </div>
      </footer>
    </div>
  );
}
