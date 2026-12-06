import { Button, type ContextGroup, type ContextOption, ContextPicker, type Tone } from "@barqjs/arc";
import { Globe } from "@barqjs/lucide/icons/globe";
import { Plus } from "@barqjs/lucide/icons/plus";

import type { IndexerInfo } from "../pact/remote.ts";
import type { PublicNetwork } from "../pact/protocol.ts";

export type NetworkTarget =
  | { kind: "local"; postQuantum?: boolean }
  | { kind: "public"; id: string; count: number }
  | { kind: "custom"; url: string; id: string; chains: readonly number[]; indexer?: IndexerInfo };

export type CustomNodeEntry = Extract<NetworkTarget, { kind: "custom" }>;

export interface NetworkChoices {
  target: NetworkTarget;
  chains: readonly number[];
  chain: number;
  localChainCount: number;
  localSource: string;
  publicNetworks: readonly PublicNetwork[];
  customNodes: readonly CustomNodeEntry[];
}

/** A test network is amber, the main one blue, the browser's own green. */
export function targetTone(target: NetworkTarget, publicNetworks: readonly PublicNetwork[]): Tone {
  if (target.kind === "local") return "neutral";
  if (target.kind === "public") {
    const known = publicNetworks.find((n) => n.id === target.id);
    return known?.signable === true || target.id.includes("test") ? "warning" : "info";
  }
  return "neutral";
}

/** The option id a target is chosen by. */
export function targetId(target: NetworkTarget): string {
  if (target.kind === "local") return target.postQuantum === true ? "local:post-quantum" : "local";
  if (target.kind === "public") return `public:${target.id}`;
  return `custom:${target.url}`;
}

/** The target in a few words: a custom node by its host too, so one on `development` reads apart from the browser's. */
export function shortTargetName(target: NetworkTarget): string {
  if (target.kind === "local") return target.postQuantum === true ? "development · post-quantum" : "development";
  if (target.kind === "public") return target.id;
  const host = target.url.replace(/^https?:\/\//, "").replace(/\/+$/, "");
  return target.id === "" ? host : `${target.id} · ${host}`;
}

function customNodes(choices: NetworkChoices): readonly CustomNodeEntry[] {
  const current = choices.target;
  if (current.kind === "custom" && !choices.customNodes.some((n) => n.url === current.url)) {
    return [current, ...choices.customNodes];
  }
  return choices.customNodes;
}

/** The networks to read and call on, grouped where they run. */
export function networkGroups(choices: NetworkChoices): ContextGroup[] {
  const groups: ContextGroup[] = [
    {
      id: "browser",
      label: "In the browser",
      options: [
        {
          id: "local",
          label: "development",
          description: `${String(choices.localChainCount)} chains · ${choices.localSource}`,
          tone: "neutral",
        },
        {
          id: "local:post-quantum",
          label: "development · post-quantum",
          description: "SLH-DSA keys and q: accounts, from genesis",
          tone: "neutral",
          keywords: ["slh-dsa", "pq", "quantum"],
        },
      ],
    },
  ];
  if (choices.publicNetworks.length > 0) {
    groups.push({
      id: "public",
      label: "Public networks",
      options: choices.publicNetworks.map(
        (net): ContextOption => ({
          id: `public:${net.id}`,
          label: net.id,
          description: `${String(net.count)} chains${net.signable ? "" : " · read-only"}`,
          tone: net.signable || net.id.includes("test") ? "warning" : "info",
          keywords: [net.signable ? "testnet" : "mainnet"],
        }),
      ),
    });
  }
  const nodes = customNodes(choices);
  if (nodes.length > 0) {
    groups.push({
      id: "custom",
      label: "Custom nodes",
      options: nodes.map(
        (node): ContextOption => ({
          id: `custom:${node.url}`,
          label: node.id || "custom",
          description:
            node.indexer?.blockHeight !== undefined
              ? `${node.url} · block ${String(node.indexer.blockHeight)}`
              : `${node.url} · ${String(node.chains.length)} chains`,
          icon: <Globe />,
        }),
      ),
    });
  }
  return groups;
}

/** The chains of the chosen network, by number. */
export function chainGroup(chains: readonly number[], layout: "list" | "grid"): ContextGroup {
  return {
    id: "chains",
    label: "Chain",
    layout,
    options: chains.map((c) => ({ id: `chain:${String(c)}`, label: layout === "grid" ? String(c) : `Chain ${String(c)}` })),
  };
}

/** The target an option id chooses, if it names one. */
export function targetOf(id: string, choices: NetworkChoices): NetworkTarget | undefined {
  if (id === "local") return { kind: "local" };
  if (id === "local:post-quantum") return { kind: "local", postQuantum: true };
  if (id.startsWith("public:")) {
    const net = choices.publicNetworks.find((n) => `public:${n.id}` === id);
    return net === undefined ? undefined : { kind: "public", id: net.id, count: net.count };
  }
  if (id.startsWith("custom:")) return customNodes(choices).find((n) => `custom:${n.url}` === id);
  return undefined;
}

export interface NetworkPickerProps extends NetworkChoices {
  onSelectTarget: (target: NetworkTarget) => void;
  onSelectChain: (chain: number) => void;
  onCustomNode: () => void;
}

/** The title bar's network and chain. */
export function NetworkPicker(props: NetworkPickerProps) {
  const starting = () => props.chains.length === 0;
  return (
    <ContextPicker
      label="Network"
      value={[targetId(props.target), `chain:${String(props.chain)}`]}
      groups={[...networkGroups(props), ...(starting() ? [] : [chainGroup(props.chains, "grid")])]}
      trigger={{
        label: starting() ? "Starting…" : shortTargetName(props.target),
        tone: starting() ? "warning" : targetTone(props.target, props.publicNetworks),
        meta: starting() ? undefined : `Ch ${String(props.chain)}`,
      }}
      onSelect={(id) => {
        if (id.startsWith("chain:")) props.onSelectChain(Number(id.slice(6)));
        else {
          const target = targetOf(id, props);
          if (target !== undefined) props.onSelectTarget(target);
        }
      }}
      footer={
        <Button size="xs" variant="ghost" onPress={props.onCustomNode}>
          <Plus aria-hidden="true" />
          A node by its URL…
        </Button>
      }
    />
  );
}
