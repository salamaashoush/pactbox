import {
  Button,
  Popover,
  PopoverAnchor,
  PopoverContent,
} from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Plus } from "@barqjs/lucide/icons/plus";

import type { PublicNetwork } from "../pact/protocol.ts";
import { shell } from "../shell.ts";

export type NetworkTarget =
  | { kind: "local" }
  | { kind: "public"; id: string; count: number }
  | { kind: "custom"; url: string; id: string; chains: readonly number[] };

export interface NetworkSwitcherProps {
  target: NetworkTarget;
  chains: readonly number[];
  chain: number;
  localChainCount: number;
  localSource: string;
  publicNetworks: readonly PublicNetwork[];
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
  if (target.kind === "local") return "Local";
  if (target.kind === "public") return target.id;
  return target.id || target.url.replace(/^https?:\/\//, "");
}

function networkSummary(target: NetworkTarget, chains: readonly number[]): string {
  const count = chains.length;
  const suffix = count === 1 ? "1 chain" : `${String(count)} chains`;
  if (target.kind === "local") return `In-browser · ${suffix}`;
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

  const isStarting = () => props.chains.length === 0;

  function chooseTarget(next: NetworkTarget): void {
    props.onSelectTarget(next);
  }

  function chooseChain(c: number): void {
    props.onSelectChain(c);
    setOpen(false);
  }

  return (
    <Popover isOpen={open()} onOpenChange={setOpen}>
      <PopoverAnchor>
        <button
          type="button"
          class={shell.pillButton}
          aria-label="Switch network or chain"
          aria-expanded={open()}
          onClick={() => setOpen(!open())}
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
      </PopoverAnchor>
      <PopoverContent
        placement="bottom end"
        sideOffset={6}
        class={shell.switcherPopover}
        aria-label="Network and chain switcher"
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
                  <span class={shell.optionTitle}>Local network</span>
                  <span class={shell.optionDesc}>
                    {`${String(props.localChainCount)} chains · ${props.localSource}`}
                  </span>
                </span>
              </span>
              <span class={shell.optionRight}>
                <span class={shell.optionTag}>Dev</span>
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

          <Show when={props.target.kind === "custom"}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Custom node</span>
              <div class={`${shell.optionRow} ${shell.optionRowActive}`}>
                <span class={shell.optionMain}>
                  <Globe class={shell.glyph} aria-hidden="true" />
                  <span class={shell.optionText}>
                    <span class={shell.optionTitle}>
                      {props.target.kind === "custom" ? props.target.id : ""}
                    </span>
                    <span class={shell.optionDesc}>
                      {props.target.kind === "custom" ? props.target.url : ""}
                    </span>
                  </span>
                </span>
                <Check class={shell.optionCheck} aria-hidden="true" />
              </div>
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
      </PopoverContent>
    </Popover>
  );
}
