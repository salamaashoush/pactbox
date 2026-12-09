import { For, Show, createMemo, createSignal } from "@barqjs/core";

import type { BlockSummary } from "../api/types.ts";
import { formatKda, relativeTime, shortHash } from "../lib/format.ts";
import { navigate } from "../router.ts";
import { nowMs } from "../state/store.ts";

interface NodePos {
  readonly block: BlockSummary;
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
  readonly cx: number;
  readonly cy: number;
}

export function BraidGraph(props: {
  readonly blocks: readonly BlockSummary[];
  readonly chains: readonly string[];
}) {
  const [chainGroup, setChainGroup] = createSignal<"all" | "low" | "high">("all");
  const [hoveredHash, setHoveredHash] = createSignal<string | null>(null);

  const visibleChains = createMemo(() => {
    const sorted = [...props.chains].map(Number).filter(Number.isFinite).sort((a, b) => a - b);
    if (sorted.length === 0) {
      const seen = new Set(props.blocks.map((b) => b.chainId));
      return Array.from(seen).sort((a, b) => a - b);
    }
    if (sorted.length <= 10 || chainGroup() === "all") return sorted;
    const mid = Math.ceil(sorted.length / 2);
    return chainGroup() === "low" ? sorted.slice(0, mid) : sorted.slice(mid);
  });

  const layout = createMemo(() => {
    const chainList = visibleChains();
    const chainSet = new Set(chainList);
    const filtered = props.blocks.filter((b) => chainSet.has(b.chainId));
    const uniqueHeights = Array.from(new Set(filtered.map((b) => b.height)))
      .sort((a, b) => b - a)
      .slice(0, 11)
      .reverse();

    const leftPad = 52;
    const topPad = 28;
    const colGap = 108;
    const rowGap = chainList.length > 12 ? 26 : 31;
    const pillW = 78;
    const pillH = chainList.length > 12 ? 19 : 22;

    const width = Math.max(640, leftPad + Math.max(uniqueHeights.length, 1) * colGap + 8);
    const height = Math.max(120, topPad + Math.max(chainList.length, 1) * rowGap + 18);

    const heightIdx = new Map(uniqueHeights.map((h, i) => [h, i]));
    const chainIdx = new Map(chainList.map((c, i) => [c, i]));

    const positions: NodePos[] = [];
    const byHash = new Map<string, NodePos>();

    for (const blk of filtered) {
      const hi = heightIdx.get(blk.height);
      const ci = chainIdx.get(blk.chainId);
      if (hi === undefined || ci === undefined) continue;
      const x = leftPad + hi * colGap;
      const y = topPad + ci * rowGap;
      const pos: NodePos = {
        block: blk,
        x,
        y,
        w: pillW,
        h: pillH,
        cx: x + pillW / 2,
        cy: y + pillH / 2,
      };
      positions.push(pos);
      byHash.set(blk.hash, pos);
    }

    return {
      chainList,
      uniqueHeights,
      positions,
      byHash,
      width,
      height,
      leftPad,
      topPad,
      colGap,
      rowGap,
      pillW,
      pillH,
    };
  });

  const hoveredNode = () => {
    const h = hoveredHash();
    return h ? (layout().byHash.get(h) ?? null) : null;
  };

  const activeParentEdge = () => {
    const n = hoveredNode();
    if (!n || !n.block.parentHash) return null;
    const parent = layout().byHash.get(n.block.parentHash);
    if (!parent) return null;
    return { from: n, to: parent };
  };

  const activeNeighborEdges = () => {
    const n = hoveredNode();
    if (!n || !n.block.neighbors) return [] as { from: NodePos; to: NodePos; chainId: string }[];
    const map = layout().byHash;
    const edges: { from: NodePos; to: NodePos; chainId: string }[] = [];
    for (const nb of n.block.neighbors) {
      const target = map.get(nb.hash);
      if (target) edges.push({ from: n, to: target, chainId: nb.chainId });
    }
    return edges;
  };

  const linkedHashes = () => {
    const set = new Set<string>();
    const p = activeParentEdge();
    if (p) set.add(p.to.block.hash);
    for (const e of activeNeighborEdges()) set.add(e.to.block.hash);
    return set;
  };

  const showGroupToggle = () => props.chains.length > 10;

  return (
    <section class="braid-section" aria-label="Chainweb Braid Topology">
      <div class="braid-head">
        <div class="row-inline" style="gap:0.5rem">
          <h2 class="card-title">Live Braid</h2>
          <span class="subtle num">
            {`${layout().uniqueHeights.length} heights × ${layout().chainList.length} chains`}
          </span>
        </div>
        <div class="row-inline" style="gap:0.75rem">
          <Show when={showGroupToggle()}>
            <div class="chip-bar">
              {(["all", "low", "high"] as const).map((g) => (
                <button
                  type="button"
                  class={chainGroup() === g ? "chip active" : "chip"}
                  onClick={() => setChainGroup(g)}
                >
                  {g === "all" ? "All" : g === "low" ? "C0–9" : "C10+"}
                </button>
              ))}
            </div>
          </Show>
          <div class="braid-legend">
            <span class="braid-legend-item">
              <span
                class="braid-swatch"
                style="background:var(--kda-braid-node);border:1px solid var(--kda-braid-node-stroke)"
              />
              Coinbase
            </span>
            <span class="braid-legend-item">
              <span
                class="braid-swatch"
                style="background:var(--kda-braid-tx);border:1px solid var(--kda-braid-tx-stroke)"
              />
              User Txs
            </span>
            <span class="braid-legend-item">
              <span
                class="braid-swatch"
                style="background:transparent;border:1.5px solid var(--kda-cyan)"
              />
              Neighbors
            </span>
          </div>
        </div>
      </div>

      <div class="braid-canvas">
        <Show
          when={layout().positions.length > 0}
          fallback={
            <div style="padding:2rem 1rem;text-align:center;color:var(--kda-ink-subtle);font-size:0.8rem">
              Waiting for blocks to build the Chainweb braid…
            </div>
          }
        >
          <svg
            width={layout().width}
            height={layout().height}
            viewBox={`0 0 ${layout().width} ${layout().height}`}
            style="display:block;min-width:100%"
            role="img"
            aria-label="Interactive Chainweb block braid graph"
          >
            {/* Column height labels */}
            <For each={layout().uniqueHeights}>
              {(h, i) => (
                <text
                  x={layout().leftPad + i() * layout().colGap + layout().pillW / 2}
                  y={16}
                  text-anchor="middle"
                  fill="var(--kda-braid-label)"
                  font-size="11"
                  font-family="var(--kda-font-mono)"
                >
                  {`#${h}`}
                </text>
              )}
            </For>

            {/* Horizontal swimlane guides + chain labels */}
            <For each={layout().chainList}>
              {(cid, i) => {
                const cy = () => layout().topPad + i() * layout().rowGap + layout().pillH / 2;
                return (
                  <g>
                    <text
                      x={12}
                      y={cy() + 4}
                      fill="var(--kda-braid-label)"
                      font-size="11"
                      font-weight="550"
                      font-family="var(--kda-font-mono)"
                    >
                      {`C${cid}`}
                    </text>
                    <line
                      x1={layout().leftPad - 8}
                      y1={cy()}
                      x2={layout().width - 14}
                      y2={cy()}
                      stroke="var(--kda-braid-guide)"
                    />
                  </g>
                );
              }}
            </For>

            {/* Subtle baseline parent connectors */}
            <For each={layout().positions}>
              {(node) => {
                const parent = () => (node.block.parentHash ? layout().byHash.get(node.block.parentHash) : undefined);
                return (
                  <Show when={parent() !== undefined}>
                    <line
                      x1={parent()!.x + parent()!.w}
                      y1={parent()!.cy}
                      x2={node.x}
                      y2={node.cy}
                      stroke="var(--kda-braid-edge)"
                      stroke-width="1"
                    />
                  </Show>
                );
              }}
            </For>

            {/* Highlighted emerald parent link */}
            <Show when={activeParentEdge() !== null}>
              {() => {
                const edge = activeParentEdge()!;
                return (
                  <line
                    x1={edge.to.x + edge.to.w}
                    y1={edge.to.cy}
                    x2={edge.from.x}
                    y2={edge.from.cy}
                    stroke="var(--kda-emerald)"
                    stroke-width="2"
                  />
                );
              }}
            </Show>

            {/* Highlighted braided cyan adjacent neighbor curves */}
            <For each={activeNeighborEdges()}>
              {(edge) => {
                const mx = () => (edge.from.x + edge.to.x + edge.to.w) / 2;
                const d = () =>
                  `M ${edge.from.x} ${edge.from.cy} C ${mx()} ${edge.from.cy}, ${mx()} ${edge.to.cy}, ${edge.to.x + edge.to.w} ${edge.to.cy}`;
                return (
                  <path
                    d={d()}
                    fill="none"
                    stroke="var(--kda-cyan)"
                    stroke-width="1.75"
                    stroke-dasharray="4 3"
                  />
                );
              }}
            </For>

            {/* Block pills */}
            <For each={layout().positions}>
              {(node) => {
                const isHovered = () => hoveredHash() === node.block.hash;
                const isLinked = () => linkedHashes().has(node.block.hash);
                const hasTxs = () => node.block.txCount > 0;
                const fill = () =>
                  hasTxs()
                    ? isHovered()
                      ? "var(--kda-braid-tx-hover)"
                      : "var(--kda-braid-tx)"
                    : isHovered()
                      ? "var(--kda-braid-node-hover)"
                      : "var(--kda-braid-node)";
                const stroke = () =>
                  isHovered()
                    ? hasTxs()
                      ? "var(--kda-emerald)"
                      : "var(--kda-border-strong)"
                    : isLinked()
                      ? "var(--kda-cyan)"
                      : hasTxs()
                        ? "var(--kda-braid-tx-stroke)"
                        : "var(--kda-braid-node-stroke)";
                const textFill = () =>
                  hasTxs()
                    ? isHovered()
                      ? "var(--kda-braid-tx-ink-hover)"
                      : "var(--kda-braid-tx-ink)"
                    : isHovered()
                      ? "var(--kda-ink)"
                      : "var(--kda-braid-node-ink)";

                return (
                  <g
                    style="cursor:pointer"
                    tabIndex={0}
                    role="button"
                    aria-label={`Block height ${node.block.height} chain ${node.block.chainId}, ${node.block.txCount} transactions`}
                    onMouseEnter={() => setHoveredHash(node.block.hash)}
                    onMouseLeave={() => setHoveredHash(null)}
                    onFocus={() => setHoveredHash(node.block.hash)}
                    onBlur={() => setHoveredHash(null)}
                    onClick={() => navigate({ kind: "block", hash: node.block.hash })}
                    onKeyDown={(e: KeyboardEvent) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        navigate({ kind: "block", hash: node.block.hash });
                      }
                    }}
                  >
                    <Show when={node.block.hasContinuation || isLinked()}>
                      <rect
                        x={node.x - 2}
                        y={node.y - 2}
                        width={node.w + 4}
                        height={node.h + 4}
                        rx="6.5"
                        fill="none"
                        stroke="var(--kda-cyan)"
                        stroke-opacity="0.7"
                        stroke-width="1.25"
                      />
                    </Show>
                    <rect
                      x={node.x}
                      y={node.y}
                      width={node.w}
                      height={node.h}
                      rx="5"
                      fill={fill()}
                      stroke={stroke()}
                      stroke-width={isHovered() || isLinked() ? "1.5" : "1"}
                    />
                    <text
                      x={node.cx}
                      y={node.cy + 3.5}
                      text-anchor="middle"
                      fill={textFill()}
                      font-size="10.5"
                      font-weight={hasTxs() ? "600" : "500"}
                      font-family="var(--kda-font-mono)"
                    >
                      {hasTxs() ? `${node.block.txCount} tx` : shortHash(node.block.hash, 4, 3)}
                    </text>
                  </g>
                );
              }}
            </For>
          </svg>
        </Show>

        {/* Floating tooltip on hover/focus */}
        <Show when={hoveredNode() !== null}>
          {() => {
            const n = hoveredNode()!;
            const b = n.block;
            const left = Math.min(Math.max(12, n.x + n.w + 12), Math.max(12, layout().width - 230));
            const top = Math.max(10, Math.min(n.y - 8, layout().height - 96));
            return (
              <div class="braid-tooltip" style={`left:${left}px;top:${top}px`}>
                <div class="row-between" style="margin-bottom:0.2rem">
                  <strong class="mono" style="color:var(--kda-ink)">{`Chain ${b.chainId} · #${b.height}`}</strong>
                  <span class="subtle" style="font-size:0.7rem">{relativeTime(b.creationTime, nowMs())}</span>
                </div>
                <div class="mono subtle" style="font-size:0.71rem">{shortHash(b.hash, 12, 8)}</div>
                <div class="row-between" style="margin-top:0.35rem;font-size:0.72rem;color:var(--kda-ink-muted)">
                  <span>{`${b.txCount} user tx${b.txCount === 1 ? "" : "s"}`}</span>
                  <span class="num">{`${formatKda(b.totalGasUsedInKda, 6)} KDA`}</span>
                </div>
                <Show when={(b.neighbors?.length ?? 0) > 0}>
                  <div style="margin-top:0.25rem;font-size:0.69rem;color:var(--kda-cyan)">
                    {`Neighbors: ${b.neighbors!.map((nb) => `C${nb.chainId}`).join(", ")}`}
                  </div>
                </Show>
              </div>
            );
          }}
        </Show>
      </div>
    </section>
  );
}
