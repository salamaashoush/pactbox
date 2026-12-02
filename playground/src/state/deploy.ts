import type { DeploySetup, PublicNetwork } from "../pact/protocol.ts";
import type { RemoteTarget } from "../pact/remote.ts";
import type { NetworkTarget } from "../views/NetworkSwitcher.tsx";

export type ResolvedDeployTarget =
  | { readonly kind: "local"; readonly networkName: string }
  | { readonly kind: "remote"; readonly networkName: string; readonly target: RemoteTarget };

type SetupNetwork = Extract<DeploySetup, { networks: unknown }>["networks"][number];

/**
 * Resolves the authoritative target for Deploy / Preview Plan from the active
 * top-bar `NetworkTarget` and the manifest's `pact.toml` `[networks.*]` setup.
 *
 * Crucially, if the user switched the top-bar target to a public network
 * (`testnet06`, `mainnet01`) or a custom node URL, this NEVER silently falls
 * back to the local in-browser WASM devnet.
 */
export function resolveDeployTarget(
  activeTarget: NetworkTarget,
  chosenNet: SetupNetwork | undefined,
  fallbackNetName: string,
  publicNetworks: readonly PublicNetwork[],
): ResolvedDeployTarget {
  if (activeTarget.kind === "custom") {
    return {
      kind: "remote",
      networkName: chosenNet?.name ?? (fallbackNetName || "local"),
      target: {
        id: activeTarget.id,
        url: activeTarget.url,
        chains: activeTarget.chains,
      },
    };
  }
  if (activeTarget.kind === "public") {
    const pub = publicNetworks.find((n) => n.id === activeTarget.id);
    const matchingManifest =
      chosenNet !== undefined && chosenNet.networkId === activeTarget.id ? chosenNet : undefined;
    return {
      kind: "remote",
      networkName: matchingManifest?.name ?? activeTarget.id,
      target: {
        id: activeTarget.id,
        url: matchingManifest?.url ?? undefined,
        chains: matchingManifest?.chains ?? Array.from({ length: pub?.count ?? 20 }, (_, i) => i),
      },
    };
  }
  if (chosenNet !== undefined && chosenNet.kind === "remote") {
    return {
      kind: "remote",
      networkName: chosenNet.name,
      target: {
        id: chosenNet.networkId,
        url: chosenNet.url ?? undefined,
        chains: chosenNet.chains,
      },
    };
  }
  return {
    kind: "local",
    networkName: fallbackNetName,
  };
}

/** Stable scope key for separating transaction and faucet history by active network target. */
export function activeNetworkScope(target: NetworkTarget): string {
  if (target.kind === "local") return "local";
  if (target.kind === "public") return `public:${target.id}`;
  return `custom:${target.url.replace(/\/+$/, "")}`;
}
