import { For, Show, createEffect, createMemo, createSignal, onCleanup } from "@barqjs/core";

import { mineDevBlocks } from "../api/devnet.ts";
import { probeHashType } from "../api/graphql.ts";
import { isAccountLike, isHashLike, isPublicKeyLike } from "../lib/format.ts";
import { theme, toggleTheme } from "../lib/theme.ts";
import { navigate, type Route } from "../router.ts";
import { devInfo, live, mode, pushToast, refreshAll, setLive } from "../state/store.ts";
import {
  IconActivity,
  IconBox,
  IconCode,
  IconLayers,
  IconSearch,
  IconTerminal,
  IconUsers,
  IconZap,
} from "./Icons.tsx";

interface PaletteItem {
  readonly id: string;
  readonly label: string;
  readonly hint: string;
  readonly kind: "search" | "nav" | "action";
  readonly run: () => void;
}

export function CommandPalette(props: {
  readonly open: boolean;
  readonly onClose: () => void;
}) {
  const [query, setQuery] = createSignal("");
  const [activeIdx, setActiveIdx] = createSignal(0);
  const [probedKind, setProbedKind] = createSignal<"tx" | "block" | null>(null);
  let inputRef: HTMLInputElement | undefined;

  const go = (route: Route) => {
    props.onClose();
    navigate(route);
  };

  // Focus input when opened and reset state
  createEffect(
    () => props.open,
    (isOpen) => {
      if (!isOpen) return;
      setQuery("");
      setActiveIdx(0);
      setProbedKind(null);
      queueMicrotask(() => {
        inputRef?.focus();
      });
    },
  );

  // Live probe for 43-char hashes
  createEffect(
    () => query().trim(),
    (raw) => {
      setActiveIdx(0);
      if (!isHashLike(raw) || mode() !== "indexer") {
        setProbedKind(null);
        return;
      }
      let cancelled = false;
      const timer = setTimeout(() => {
        void probeHashType(raw).then((res) => {
          if (!cancelled) setProbedKind(res);
        });
      }, 120);
      onCleanup(() => {
        cancelled = true;
        clearTimeout(timer);
      });
    },
  );

  const items = createMemo<readonly PaletteItem[]>(() => {
    const raw = query().trim();
    const out: PaletteItem[] = [];

    if (raw.length > 0) {
      if (/^\d+$/.test(raw)) {
        const h = Number(raw);
        out.push({
          id: "jump-height",
          label: `Jump to Block Height #${h}`,
          hint: "Blocks",
          kind: "search",
          run: () => go({ kind: "blocks", chain: null, height: h }),
        });
      }
      if (isHashLike(raw)) {
        const detected = probedKind();
        if (detected === "block") {
          out.push({
            id: "hash-block",
            label: `Inspect Block ${raw}`,
            hint: "Verified Block",
            kind: "search",
            run: () => go({ kind: "block", hash: raw }),
          });
          out.push({
            id: "hash-tx-alt",
            label: `Inspect as Transaction ${raw}`,
            hint: "Tx Detail",
            kind: "search",
            run: () => go({ kind: "tx", requestKey: raw }),
          });
        } else {
          out.push({
            id: "hash-tx",
            label: `Inspect Transaction ${raw}`,
            hint: detected === "tx" ? "Verified Tx" : "Request Key",
            kind: "search",
            run: () => go({ kind: "tx", requestKey: raw }),
          });
          out.push({
            id: "hash-block-alt",
            label: `Inspect as Block ${raw}`,
            hint: "Block Hash",
            kind: "search",
            run: () => go({ kind: "block", hash: raw }),
          });
        }
      }
      if (isPublicKeyLike(raw)) {
        out.push({
          id: "lookup-pubkey",
          label: `Find accounts for public key ${raw.slice(0, 14)}…`,
          hint: "Public Key",
          kind: "search",
          run: () => go({ kind: "accounts", pubkey: raw }),
        });
        out.push({
          id: "lookup-k-acct",
          label: `Inspect account k:${raw.slice(0, 12)}…`,
          hint: "Account",
          kind: "search",
          run: () => go({ kind: "account", accountName: `k:${raw}` }),
        });
      }
      if (isAccountLike(raw)) {
        out.push({
          id: "inspect-account",
          label: `Inspect Account "${raw}"`,
          hint: "Account",
          kind: "search",
          run: () => go({ kind: "account", accountName: raw }),
        });
      }
      if (/^[a-z0-9_.-]+\.[A-Z_][A-Z0-9_-]*$/.test(raw)) {
        out.push({
          id: "filter-event",
          label: `Filter Event ${raw}`,
          hint: "Events",
          kind: "search",
          run: () => go({ kind: "events", name: raw, module: null, chain: null, params: null }),
        });
      }
      if (/^[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)?$/.test(raw)) {
        out.push({
          id: "open-module",
          label: `Inspect Module "${raw}" on Chain 0`,
          hint: "Module",
          kind: "search",
          run: () => go({ kind: "module", chain: "0", name: raw }),
        });
      }
      if (!/^\d+$/.test(raw) && !isHashLike(raw)) {
        out.push({
          id: "search-code",
          label: `Search Pact code for "${raw}"`,
          hint: "Transactions",
          kind: "search",
          run: () => go({ kind: "txs", chain: null, account: null, q: raw }),
        });
      }
    }

    const navItems: PaletteItem[] = [
      { id: "nav-overview", label: "Overview & Live Braid", hint: "Page", kind: "nav", run: () => go({ kind: "overview" }) },
      { id: "nav-blocks", label: "Blocks Explorer", hint: "Page", kind: "nav", run: () => go({ kind: "blocks", chain: null, height: null }) },
      { id: "nav-txs", label: "Transactions", hint: "Page", kind: "nav", run: () => go({ kind: "txs", chain: null, account: null, q: null }) },
      { id: "nav-events", label: "Events Stream", hint: "Page", kind: "nav", run: () => go({ kind: "events", name: null, module: null, chain: null, params: null }) },
      { id: "nav-accounts", label: "Accounts & Keysets", hint: "Page", kind: "nav", run: () => go({ kind: "accounts", pubkey: null }) },
      { id: "nav-modules", label: "Modules & Contracts", hint: "Page", kind: "nav", run: () => go({ kind: "modules", chain: null }) },
      { id: "nav-graphql", label: "Offline GraphQL Workspace", hint: "Page", kind: "nav", run: () => go({ kind: "graphql" }) },
      {
        id: "act-theme",
        label: theme() === "dark" ? "Switch to Porcelain Light Theme" : "Switch to Obsidian Dark Theme",
        hint: "Action",
        kind: "action",
        run: () => {
          toggleTheme();
          props.onClose();
        },
      },
      {
        id: "act-live",
        label: live() ? "Pause Live Stream" : "Resume Live Stream",
        hint: "Action",
        kind: "action",
        run: () => {
          setLive(!live());
          props.onClose();
        },
      },
    ];

    if (devInfo()) {
      navItems.unshift({
        id: "act-mine",
        label: "Mine 1 Block on Devnet",
        hint: "Devnet",
        kind: "action",
        run: () => {
          props.onClose();
          void mineDevBlocks(1)
            .then(() => {
              pushToast("Mined 1 block round", "success");
              void refreshAll(false);
            })
            .catch((err) => pushToast(err instanceof Error ? err.message : String(err), "error"));
        },
      });
    }

    const qLower = raw.toLowerCase();
    const matchedNav =
      qLower === ""
        ? navItems
        : navItems.filter((item) => item.label.toLowerCase().includes(qLower) || item.hint.toLowerCase().includes(qLower));

    return [...out, ...matchedNav];
  });

  const onKeyDown = (e: KeyboardEvent) => {
    const list = items();
    if (e.key === "Escape") {
      e.preventDefault();
      props.onClose();
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIdx((i) => (list.length === 0 ? 0 : (i + 1) % list.length));
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIdx((i) => (list.length === 0 ? 0 : (i - 1 + list.length) % list.length));
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      const target = list[activeIdx()];
      target?.run();
    }
  };

  const iconFor = (item: PaletteItem) => {
    if (item.id.includes("block")) return <IconBox size={15} />;
    if (item.id.includes("tx") || item.id.includes("code")) return <IconActivity size={15} />;
    if (item.id.includes("event")) return <IconZap size={15} />;
    if (item.id.includes("account") || item.id.includes("pubkey")) return <IconUsers size={15} />;
    if (item.id.includes("module")) return <IconCode size={15} />;
    if (item.id.includes("graphql")) return <IconTerminal size={15} />;
    if (item.id.includes("overview")) return <IconLayers size={15} />;
    return <IconSearch size={15} />;
  };

  return (
    <Show when={props.open}>
      <div
        class="cmdk-backdrop"
        role="dialog"
        aria-modal="true"
        aria-label="Universal Command Palette"
        onClick={(e: Event) => {
          if (e.target === e.currentTarget) props.onClose();
        }}
      >
        <div class="cmdk-dialog" onKeyDown={onKeyDown}>
          <div class="cmdk-input-row">
            <IconSearch size={16} />
            <input
              ref={(el: HTMLInputElement) => {
                inputRef = el;
              }}
              class="cmdk-input"
              type="text"
              placeholder="Jump to height, hash, k:account, coin.TRANSFER, module, or Pact code…"
              value={query()}
              onInput={(e: Event) => setQuery((e.currentTarget as HTMLInputElement).value)}
            />
            <span class="exp-kbd">ESC</span>
          </div>

          <div class="cmdk-list" role="listbox">
            <For each={items()}>
              {(item, idx) => (
                <button
                  type="button"
                  role="option"
                  aria-selected={activeIdx() === idx()}
                  class={activeIdx() === idx() ? "cmdk-item active" : "cmdk-item"}
                  onMouseEnter={() => setActiveIdx(idx())}
                  onClick={() => item.run()}
                >
                  <span class="cmdk-item-main">
                    <span style="color:var(--kda-emerald);display:inline-flex">{iconFor(item)}</span>
                    <span class="cmdk-item-label">{item.label}</span>
                  </span>
                  <span class="cmdk-item-hint">{item.hint}</span>
                </button>
              )}
            </For>
          </div>

          <div class="cmdk-foot">
            <span>↑↓ Navigate · ↵ Select · Esc Close</span>
            <span>PactBox Explorer</span>
          </div>
        </div>
      </div>
    </Show>
  );
}
