import { Button } from "@barqjs/arc";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Plus } from "@barqjs/lucide/icons/plus";

import type { IndexerInfo } from "../pact/remote.ts";
import type { PublicNetwork } from "../pact/protocol.ts";
import { shell } from "../shell.ts";

export type NetworkTarget =
  | { kind: "local" }
  | { kind: "public"; id: string; count: number }
  | { kind: "custom"; url: string; id: string; chains: readonly number[]; indexer?: IndexerInfo };

export type CustomNodeEntry = Extract<NetworkTarget, { kind: "custom" }>;

export interface NetworkSwitcherProps {
  target: NetworkTarget;
  chains: readonly number[];
  chain: number;
  localChainCount: number;
  localSource: string;
  publicNetworks: readonly PublicNetwork[];
  customNodes?: readonly CustomNodeEntry[];
  onSelectTarget: (target: NetworkTarget) => void;
  onSelectChain: (chain: number) => void;
  onCustomNode: () => void;
}

function dotClassFor(target: NetworkTarget, publicNetworks: readonly PublicNetwork[]): string {
  if (target.kind === "local") return `${shell.dot} ${shell.dotLocal}`;
  if (target.kind === "public") {
    const info = publicNetworks.find((n) => n.id === target.id);
    if (info?.signable || target.id.includes("test")) {
      return `${shell.dot} ${shell.dotTestnet}`;
    }
    return `${shell.dot} ${shell.dotMainnet}`;
  }
  return `${shell.dot} ${shell.dotMainnet}`;
}

function shortTargetName(target: NetworkTarget): string {
  if (target.kind === "local") return "development";
  if (target.kind === "public") return target.id;
  return target.id || target.url.replace(/^https?:\/\//, "");
}

function networkSummary(target: NetworkTarget, chains: readonly number[]): string {
  const count = chains.length;
  const suffix = count === 1 ? "1 chain" : `${String(count)} chains`;
  if (target.kind === "local") return `development · ${suffix}`;
  if (target.kind === "public") return `${target.id} · ${suffix}`;
  return `${target.url.replace(/^https?:\/\//, "")} · ${suffix}`;
}

/**
 * Top-bar network and chain switcher: displays active network status dot,
 * network name, and active chain pill; opens a structured popover with local,
 * public, and custom networks plus an inline chain grid.
 */
export function NetworkSwitcher(props: NetworkSwitcherProps) {
  const [open, setOpen] = createSignal(false);
  const [pos, setPos] = createSignal<{ top: number; right: number }>({ top: 44, right: 12 });
  let triggerEl: HTMLButtonElement | undefined;
  let panelEl: HTMLDivElement | undefined;

  function updatePos(): void {
    if (!triggerEl || typeof window === "undefined") return;
    const rect = triggerEl.getBoundingClientRect();
    setPos({
      top: Math.round(rect.bottom + 6),
      right: Math.max(12, Math.round(window.innerWidth - rect.right)),
    });
  }

  createEffect(
    () => open(),
    (isOpen) => {
      if (!isOpen || typeof window === "undefined") return;
      updatePos();
      const onPointerDown = (event: PointerEvent): void => {
        const target = event.target as Node | null;
        if (target && (triggerEl?.contains(target) || panelEl?.contains(target))) return;
        setOpen(false);
      };
      const onKeyDown = (event: KeyboardEvent): void => {
        if (event.key === "Escape") {
          event.preventDefault();
          setOpen(false);
          triggerEl?.focus();
        }
      };
      const onBlur = (): void => {
        setOpen(false);
      };
      const onResize = (): void => updatePos();
      document.addEventListener("pointerdown", onPointerDown, true);
      window.addEventListener("keydown", onKeyDown);
      window.addEventListener("blur", onBlur);
      window.addEventListener("resize", onResize);
      return () => {
        document.removeEventListener("pointerdown", onPointerDown, true);
        window.removeEventListener("keydown", onKeyDown);
        window.removeEventListener("blur", onBlur);
        window.removeEventListener("resize", onResize);
      };
    },
  );

  const isStarting = () => props.chains.length === 0;

  function chooseTarget(next: NetworkTarget): void {
    props.onSelectTarget(next);
  }

  function chooseChain(c: number): void {
    props.onSelectChain(c);
    setOpen(false);
  }

  return (
    <>
      <button
        ref={(el: HTMLButtonElement) => {
          triggerEl = el;
        }}
        type="button"
        class={shell.pillButton}
        aria-label="Switch network or chain"
        aria-expanded={open()}
        aria-haspopup="dialog"
        onClick={() => setOpen((v) => !v)}
      >
        <span
          class={
            isStarting()
              ? `${shell.dot} ${shell.dotBooting}`
              : dotClassFor(props.target, props.publicNetworks)
          }
          aria-hidden="true"
        />
        <span>{isStarting() ? "Starting…" : shortTargetName(props.target)}</span>
        <Show when={!isStarting()}>
          <span class={shell.pillMeta}>{`Ch ${String(props.chain)}`}</span>
        </Show>
        <ChevronDown class={shell.pillChevron} aria-hidden="true" />
      </button>

      <Show when={open()}>
        <div
          ref={(el: HTMLDivElement) => {
            panelEl = el;
          }}
          role="dialog"
          aria-label="Network and chain switcher"
          class={shell.switcherPopover}
          style={{
            top: `${String(pos().top)}px`,
            right: `${String(pos().right)}px`,
          }}
        >
        <div class={shell.popoverHeader}>
          <span class={shell.popoverHeading}>Network & Chain</span>
          <span class={shell.popoverSubbadge}>
            {networkSummary(props.target, props.chains)}
          </span>
        </div>

        <div class={shell.popoverBody}>
          <div class={shell.popoverSection}>
            <span class={shell.popoverLabel}>In-browser</span>
            <button
              type="button"
              class={
                props.target.kind === "local"
                  ? `${shell.optionRow} ${shell.optionRowActive}`
                  : shell.optionRow
              }
              onClick={() => chooseTarget({ kind: "local" })}
            >
              <span class={shell.optionMain}>
                <span class={`${shell.dot} ${shell.dotLocal}`} aria-hidden="true" />
                <span class={shell.optionText}>
                  <span class={shell.optionTitle}>development</span>
                  <span class={shell.optionDesc}>
                    {`${String(props.localChainCount)} chains · ${props.localSource}`}
                  </span>
                </span>
              </span>
              <span class={shell.optionRight}>
                <span class={shell.optionTag}>Local</span>
                <Show when={props.target.kind === "local"}>
                  <Check class={shell.optionCheck} aria-hidden="true" />
                </Show>
              </span>
            </button>
          </div>

          <Show when={props.publicNetworks.length > 0}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Public networks</span>
              <For each={props.publicNetworks} keyed={(net) => net.id}>
                {(net) => {
                  const active = () =>
                    props.target.kind === "public" && props.target.id === net().id;
                  const isTestnet = () => net().signable || net().id.includes("test");
                  return (
                    <button
                      type="button"
                      class={
                        active()
                          ? `${shell.optionRow} ${shell.optionRowActive}`
                          : shell.optionRow
                      }
                      onClick={() =>
                        chooseTarget({
                          kind: "public",
                          id: net().id,
                          count: net().count,
                        })
                      }
                    >
                      <span class={shell.optionMain}>
                        <span
                          class={
                            isTestnet()
                              ? `${shell.dot} ${shell.dotTestnet}`
                              : `${shell.dot} ${shell.dotMainnet}`
                          }
                          aria-hidden="true"
                        />
                        <span class={shell.optionText}>
                          <span class={shell.optionTitle}>{net().id}</span>
                          <span class={shell.optionDesc}>
                            {`${String(net().count)} chains`}
                          </span>
                        </span>
                      </span>
                      <span class={shell.optionRight}>
                        <span class={shell.optionTag}>
                          {net().signable ? "Testnet" : "Read-only"}
                        </span>
                        <Show when={active()}>
                          <Check class={shell.optionCheck} aria-hidden="true" />
                        </Show>
                      </span>
                    </button>
                  );
                }}
              </For>
            </div>
          </Show>

          <Show when={(props.customNodes?.length ?? 0) > 0 || props.target.kind === "custom"}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Custom nodes</span>
              <For
                each={(() => {
                  const saved = props.customNodes ?? [];
                  const current = props.target;
                  if (current.kind === "custom" && !saved.some((n) => n.url === current.url)) {
                    return [current, ...saved];
                  }
                  return saved;
                })()}
              >
                {(node) => {
                  const active = () =>
                    props.target.kind === "custom" && props.target.url === node.url;
                  const liveNode = () => (active() && props.target.kind === "custom" ? props.target : node);
                  return (
                    <button
                      type="button"
                      class={
                        active()
                          ? `${shell.optionRow} ${shell.optionRowActive}`
                          : shell.optionRow
                      }
                      onClick={() => chooseTarget(liveNode())}
                    >
                      <span class={shell.optionMain}>
                        <Globe class={shell.glyph} aria-hidden="true" />
                        <span class={shell.optionText}>
                          <span class={shell.optionTitle}>
                            {liveNode().id || "custom"}
                          </span>
                          <span class={shell.optionDesc}>
                            {liveNode().indexer?.blockHeight !== undefined
                              ? `${liveNode().url} · block #${String(liveNode().indexer?.blockHeight)}`
                              : `${liveNode().url} · ${String(liveNode().chains.length)} chains`}
                          </span>
                        </span>
                      </span>
                      <span class={shell.optionRight}>
                        <Show when={liveNode().indexer !== undefined}>
                          <span class={shell.optionTag}>Indexer</span>
                        </Show>
                        <Show when={active()}>
                          <Check class={shell.optionCheck} aria-hidden="true" />
                        </Show>
                      </span>
                    </button>
                  );
                }}
              </For>
            </div>
          </Show>

          <Show when={props.chains.length > 0}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>{`Active chain (${String(props.chains.length)})`}</span>
              <div class={shell.chainGrid} role="group" aria-label="Select chain">
                <For each={props.chains}>
                  {(c) => (
                    <button
                      type="button"
                      class={
                        c === props.chain
                          ? `${shell.chainCell} ${shell.chainCellActive}`
                          : shell.chainCell
                      }
                      aria-pressed={c === props.chain}
                      onClick={() => chooseChain(c)}
                    >
                      {String(c)}
                    </button>
                  )}
                </For>
              </div>
            </div>
          </Show>
        </div>

        <div class={shell.popoverFooter}>
          <Button
            size="xs"
            variant="ghost"
            onPress={() => {
              setOpen(false);
              props.onCustomNode();
            }}
          >
            <Plus aria-hidden="true" />
            Connect custom node…
          </Button>
        </div>
      </div>
      </Show>
    </>
  );
}
