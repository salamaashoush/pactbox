import { Match, Show, Switch, createSignal, onCleanup } from "@barqjs/core";

import { CommandPalette } from "./components/CommandPalette.tsx";
import { DevnetBar } from "./components/DevnetBar.tsx";
import {
  IconActivity,
  IconBox,
  IconCode,
  IconLayers,
  IconMoon,
  IconPause,
  IconPlay,
  IconRefresh,
  IconSearch,
  IconSun,
  IconTerminal,
  IconUsers,
  IconZap,
  PactBoxLogo,
} from "./components/Icons.tsx";
import { Banner, ToastStack } from "./components/ui.tsx";
import { theme, toggleTheme } from "./lib/theme.ts";
import { currentRoute, routeHref, type Route } from "./router.ts";
import {
  activeChains,
  activeNetworkId,
  error,
  live,
  mode,
  refreshAll,
  restNoticeDismissed,
  setLive,
  setRestNoticeDismissed,
  toasts,
  useExplorerStore,
  wsStatus,
} from "./state/store.ts";
import { AccountDetailView } from "./views/AccountDetailView.tsx";
import { AccountsView } from "./views/AccountsView.tsx";
import { BlockDetailView } from "./views/BlockDetailView.tsx";
import { BlocksView } from "./views/BlocksView.tsx";
import { EventsView } from "./views/EventsView.tsx";
import { GraphQLView } from "./views/GraphQLView.tsx";
import { ModuleDetailView } from "./views/ModuleDetailView.tsx";
import { ModulesView } from "./views/ModulesView.tsx";
import { OverviewView } from "./views/OverviewView.tsx";
import { TransactionsView } from "./views/TransactionsView.tsx";
import { TxDetailView } from "./views/TxDetailView.tsx";

const NAV_ITEMS: readonly {
  readonly label: string;
  readonly route: Route;
  readonly kinds: readonly Route["kind"][];
  readonly icon: () => unknown;
}[] = [
  { label: "Overview", route: { kind: "overview" }, kinds: ["overview"], icon: () => <IconLayers size={14} /> },
  { label: "Blocks", route: { kind: "blocks", chain: null, height: null }, kinds: ["blocks", "block"], icon: () => <IconBox size={14} /> },
  { label: "Transactions", route: { kind: "txs", chain: null, account: null, q: null }, kinds: ["txs", "tx"], icon: () => <IconActivity size={14} /> },
  { label: "Events", route: { kind: "events", name: null, module: null, chain: null, params: null }, kinds: ["events"], icon: () => <IconZap size={14} /> },
  { label: "Accounts", route: { kind: "accounts", pubkey: null }, kinds: ["accounts", "account"], icon: () => <IconUsers size={14} /> },
  { label: "Modules", route: { kind: "modules", chain: null }, kinds: ["modules", "module"], icon: () => <IconCode size={14} /> },
  { label: "GraphQL", route: { kind: "graphql" }, kinds: ["graphql"], icon: () => <IconTerminal size={14} /> },
];

export function App() {
  useExplorerStore();
  const [cmdkOpen, setCmdkOpen] = createSignal(false);

  const onKeyDown = (e: KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      setCmdkOpen((o) => !o);
      return;
    }
    if (
      e.key === "/" &&
      !cmdkOpen() &&
      document.activeElement?.tagName !== "INPUT" &&
      document.activeElement?.tagName !== "TEXTAREA" &&
      document.activeElement?.tagName !== "SELECT"
    ) {
      e.preventDefault();
      setCmdkOpen(true);
    }
  };
  window.addEventListener("keydown", onKeyDown);
  onCleanup(() => window.removeEventListener("keydown", onKeyDown));

  const networkBadgeText = () => {
    const count = activeChains().length;
    const net = activeNetworkId();
    return count > 0 ? `${net} · ${count} chains` : net;
  };

  const pulseClass = () => {
    if (error() !== null) return "exp-pulse-dot offline";
    if (!live()) return "exp-pulse-dot paused";
    return "exp-pulse-dot";
  };

  const liveTooltip = () => {
    if (!live()) return "Live stream paused — click to resume";
    if (mode() === "indexer" && wsStatus() === "connected") return "Live via WebSocket";
    if (mode() === "rest") return "Live via Chainweb SSE";
    return "Live stream active";
  };

  return (
    <div class="exp-shell">
      <header class="exp-topbar">
        <div class="exp-topbar-inner">
          <a class="exp-brand" href={routeHref({ kind: "overview" })}>
            <PactBoxLogo size={25} />
            <span>
              PactBox <span class="exp-brand-sub">Explorer</span>
            </span>
          </a>

          <span class="exp-net-pill" title={liveTooltip()}>
            <span class={pulseClass()} aria-hidden="true" />
            <span>{networkBadgeText()}</span>
          </span>

          <nav class="exp-nav" aria-label="Primary">
            {NAV_ITEMS.map((item) => (
              <a
                href={routeHref(item.route)}
                class={item.kinds.includes(currentRoute().kind) ? "exp-nav-link active" : "exp-nav-link"}
                aria-current={item.kinds.includes(currentRoute().kind) ? "page" : undefined}
              >
                {item.icon() as never}
                <span>{item.label}</span>
              </a>
            ))}
          </nav>

          <div class="exp-topbar-right">
            <button
              type="button"
              class="exp-omnibox-btn"
              onClick={() => setCmdkOpen(true)}
              aria-label="Open command palette"
            >
              <IconSearch size={14} />
              <span>Search chain…</span>
              <span class="exp-kbd">⌘K</span>
            </button>

            <button
              type="button"
              class={live() ? "exp-icon-btn active" : "exp-icon-btn"}
              aria-pressed={live()}
              title={liveTooltip()}
              onClick={() => setLive(!live())}
            >
              <Show when={live()} fallback={<IconPlay size={13} />}>
                <IconPause size={13} />
              </Show>
              <span>{live() ? "Live" : "Paused"}</span>
            </button>

            <button
              type="button"
              class="exp-icon-btn"
              aria-label="Refresh now"
              title="Refresh now"
              onClick={() => void refreshAll(false)}
            >
              <IconRefresh size={14} />
            </button>

            <button
              type="button"
              class="exp-icon-btn"
              aria-label={theme() === "dark" ? "Switch to light mode" : "Switch to dark mode"}
              title={theme() === "dark" ? "Porcelain Emerald (Light)" : "Obsidian Emerald (Dark)"}
              onClick={() => toggleTheme()}
            >
              <Show when={theme() === "dark"} fallback={<IconMoon size={14} />}>
                <IconSun size={14} />
              </Show>
            </button>
          </div>
        </div>
      </header>

      <main class="exp-main">
        <DevnetBar />

        <Show when={mode() === "rest" && !restNoticeDismissed()}>
          <Banner
            tone="warn"
            title="REST-only mode"
            detail="GraphQL indexer is not enabled on this node. Overview, Braid, Blocks, Accounts, and Modules work directly over Chainweb REST + SSE; start with --indexer <db> for full transaction, event, and GraphQL queries."
            onDismiss={() => setRestNoticeDismissed(true)}
          />
        </Show>

        <Show when={error() !== null}>
          <Banner tone="danger" title="Connection error" detail={error() ?? ""} />
        </Show>

        <Switch>
          <Match when={currentRoute().kind === "overview"}>
            <OverviewView />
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
          <Match when={currentRoute().kind === "events"}>
            <EventsView
              name={(() => {
                const r = currentRoute();
                return r.kind === "events" ? r.name : null;
              })()}
              module={(() => {
                const r = currentRoute();
                return r.kind === "events" ? r.module : null;
              })()}
              chain={(() => {
                const r = currentRoute();
                return r.kind === "events" ? r.chain : null;
              })()}
              params={(() => {
                const r = currentRoute();
                return r.kind === "events" ? r.params : null;
              })()}
            />
          </Match>
          <Match when={currentRoute().kind === "accounts"}>
            <AccountsView
              pubkey={(() => {
                const r = currentRoute();
                return r.kind === "accounts" ? r.pubkey : null;
              })()}
            />
          </Match>
          <Match when={currentRoute().kind === "account"}>
            <AccountDetailView
              accountName={(() => {
                const r = currentRoute();
                return r.kind === "account" ? r.accountName : "";
              })()}
            />
          </Match>
          <Match when={currentRoute().kind === "modules"}>
            <ModulesView
              chain={(() => {
                const r = currentRoute();
                return r.kind === "modules" ? r.chain : null;
              })()}
            />
          </Match>
          <Match when={currentRoute().kind === "module"}>
            <ModuleDetailView
              chain={(() => {
                const r = currentRoute();
                return r.kind === "module" ? r.chain : "0";
              })()}
              name={(() => {
                const r = currentRoute();
                return r.kind === "module" ? r.name : "";
              })()}
            />
          </Match>
          <Match when={currentRoute().kind === "graphql"}>
            <GraphQLView />
          </Match>
        </Switch>
      </main>

      <CommandPalette open={cmdkOpen()} onClose={() => setCmdkOpen(false)} />
      <ToastStack items={toasts()} />
    </div>
  );
}
