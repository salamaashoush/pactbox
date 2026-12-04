import {
  ArcProvider,
  Badge,
  Button,
  IconButton,
  Inline,
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  Kbd,
  Stack,
  Text,
  ThemeToggle,
} from "@barqjs/arc";
import { edge, place, surface } from "@barqjs/arc/style";
import { type Router, RouterContext } from "@barqjs/aria/interactions";
import { Match, Show, Switch, cell, createEffect, createSignal, onCleanup, provide } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { Activity } from "@barqjs/lucide/icons/activity";
import { Box } from "@barqjs/lucide/icons/box";
import { Layers } from "@barqjs/lucide/icons/layers";
import { Pause } from "@barqjs/lucide/icons/pause";
import { Play } from "@barqjs/lucide/icons/play";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Search } from "@barqjs/lucide/icons/search";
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
import { ErrorBanner } from "./components/ui.tsx";
import { currentRoute, navigate, parseLocation, routeHref, type Route } from "./router.ts";
import { THEME } from "./theme.ts";
import { AccountView } from "./views/AccountView.tsx";
import { BlockDetailView } from "./views/BlockDetailView.tsx";
import { BlocksView } from "./views/BlocksView.tsx";
import { EventsView } from "./views/EventsView.tsx";
import { OverviewView } from "./views/OverviewView.tsx";
import { TransactionsView } from "./views/TransactionsView.tsx";
import { TxDetailView } from "./views/TxDetailView.tsx";

const ui = layer("explorer");
const s = {
  shell: ui({ minBlockSize: "100dvh", display: "flex", flexDirection: "column", backgroundColor: "var(--background)" }),
  bar: ui(edge.bottom, surface.sunken, place.paddedBar, { position: "sticky", insetBlockStart: 0, zIndex: 10 }),
  search: ui({ flex: "1 1 18rem", maxInlineSize: "32rem" }),
  main: ui(place.paddedBar, { inlineSize: "100%", maxInlineSize: "80rem", marginInline: "auto", flex: 1 }),
};

const NAV: readonly { label: string; route: Route; icon: () => unknown; kinds: readonly Route["kind"][] }[] = [
  { label: "Overview", route: { kind: "overview" }, icon: () => <Layers />, kinds: ["overview"] },
  { label: "Blocks", route: { kind: "blocks", chain: null, height: null }, icon: () => <Box />, kinds: ["blocks", "block"] },
  { label: "Transactions", route: { kind: "txs", chain: null, account: null, q: null }, icon: () => <Activity />, kinds: ["txs", "tx"] },
  { label: "Events", route: { kind: "events", name: null, chain: null }, icon: () => <Zap />, kinds: ["events"] },
];

/** Links arc draws through aria move within the page, as anchors do through `interceptLinks`. */
const LINK_ROUTER: Router = {
  isNative: false,
  open: (_target, _modifiers, href) => navigate(parseLocation(new URL(href, window.location.href))),
  href: (href) => href,
};

export function App() {
  return (
    <ArcProvider theme={THEME} density="compact">
      {provide(RouterContext, cell(LINK_ROUTER), () => <Explorer />)}
    </ArcProvider>
  );
}

function Explorer() {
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
    <div class={s.shell}>
      <header class={s.bar}>
        <Inline gap={3} align="center" wrap>
          <Inline gap={2} align="center">
            <Text as="span" size="sm" weight="strong">
              Chainweb Explorer
            </Text>
            <Badge variant="outline">
              {chains().length > 0 ? `${networkLabel()} · ${String(chains().length)} chains` : networkLabel()}
            </Badge>
          </Inline>
          <form class={s.search} onSubmit={(e: Event) => void handleSearch(e)} role="search">
            <InputGroup>
              <InputGroupAddon>
                <Search />
              </InputGroupAddon>
              <InputGroupInput
                ref={(el: HTMLInputElement) => {
                  searchInputRef = el;
                }}
                type="search"
                aria-label="Search"
                placeholder="Request key, block hash, height, account or Pact code"
                value={searchQuery()}
                onInput={(e: Event) => setSearchQuery((e.currentTarget as HTMLInputElement).value)}
              />
              <InputGroupAddon align="inline-end">
                <Kbd>⌘K</Kbd>
              </InputGroupAddon>
            </InputGroup>
          </form>
          <nav aria-label="Primary">
            <Inline gap={1}>
              {NAV.map((item) => (
                <Button
                  size="sm"
                  variant={item.kinds.includes(currentRoute().kind) ? "secondary" : "ghost"}
                  href={routeHref(item.route)}
                  aria-current={item.kinds.includes(currentRoute().kind) ? "page" : undefined}
                >
                  {item.icon() as never}
                  {item.label}
                </Button>
              ))}
            </Inline>
          </nav>
          <Inline gap={1} align="center">
            <IconButton
              label={live() ? "Pause live refresh" : "Resume live refresh"}
              size="sm"
              isPressed={live()}
              onPress={() => setLive(!live())}
            >
              <Show when={live()} fallback={<Play />}>
                <Pause />
              </Show>
            </IconButton>
            <IconButton label="Refresh" size="sm" onPress={() => setTick((n) => n + 1)}>
              <RefreshCw />
            </IconButton>
            <Button size="sm" variant="ghost" href={graphqlHref()} target="_blank" rel="noopener noreferrer">
              <Terminal />
              GraphQL
            </Button>
            <ThemeToggle size="icon-sm" />
          </Inline>
        </Inline>
      </header>

      <main class={s.main}>
        <Stack gap={4}>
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
        </Stack>
      </main>
    </div>
  );
}
