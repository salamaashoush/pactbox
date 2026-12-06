/**
 * Lazy browser & HTTP EIP-1193 client for Kadena Chainweb Revolution EVM chains
 * (`evm-development` / `evm-testnet`, Chainweb chains 20..24).
 *
 * Browser simulation loads the isolated optional `kda-pact-evm-wasm` bundle on
 * demand so Pact-only sessions never fetch EVM/alloy WASM bytes (Decision D7/D10).
 * Compatible with viem's `custom(provider)` transport and EIP-1193 wallets.
 */

export type EvmNetworkName = "evm-development" | "evm-testnet";

export interface EvmChainMeta {
  readonly chainwebChainId: number;
  readonly ethChainId: number;
  readonly ethChainIdHex: `0x${string}`;
}

export const EVM_DEVNET_ACCOUNT = "0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6" as const;

export const EVM_NETWORK_CHAINS: Record<EvmNetworkName, readonly EvmChainMeta[]> = {
  "evm-development": [
    { chainwebChainId: 20, ethChainId: 1789, ethChainIdHex: "0x6fd" },
    { chainwebChainId: 21, ethChainId: 1790, ethChainIdHex: "0x6fe" },
    { chainwebChainId: 22, ethChainId: 1791, ethChainIdHex: "0x6ff" },
    { chainwebChainId: 23, ethChainId: 1792, ethChainIdHex: "0x700" },
    { chainwebChainId: 24, ethChainId: 1793, ethChainIdHex: "0x701" },
  ],
  "evm-testnet": [
    { chainwebChainId: 20, ethChainId: 5924, ethChainIdHex: "0x1724" },
    { chainwebChainId: 21, ethChainId: 5925, ethChainIdHex: "0x1725" },
    { chainwebChainId: 22, ethChainId: 5926, ethChainIdHex: "0x1726" },
    { chainwebChainId: 23, ethChainId: 5927, ethChainIdHex: "0x1727" },
    { chainwebChainId: 24, ethChainId: 5928, ethChainIdHex: "0x1728" },
  ],
};

export interface Eip1193RequestArgs {
  readonly method: string;
  readonly params?: readonly unknown[] | Record<string, unknown>;
}

export interface Eip1193Provider {
  request<T = unknown>(args: Eip1193RequestArgs): Promise<T>;
}

export interface EvmRpcError extends Error {
  readonly code: number;
  readonly data?: unknown;
}

export interface EvmWasmSimulatorHandle {
  rpc(requestJson: string): string;
  setAutoMine(enabled: boolean): void;
  mineBlock(): string;
  blockNumber(): bigint;
  chainId(): bigint;
  chainwebChainId(): number;
  eventProof(targetChain: number, height: bigint, txIndex: bigint, eventIndex: bigint): string;
  reset(): void;
  free?(): void;
}

export interface EvmSimProvider extends Eip1193Provider {
  readonly network: EvmNetworkName;
  readonly chainwebChainId: number;
  readonly ethChainId: number;
  setAutoMine(enabled: boolean): void;
  mineBlock(): string;
  blockNumber(): bigint;
  eventProof(targetChain: number, height: bigint, txIndex: bigint, eventIndex: bigint): string;
  reset(): void;
  dispose(): void;
}

interface OptionalEvmWasmModule {
  default?: () => Promise<unknown>;
  EvmSimulator?: new (network: string, chainId: number) => EvmWasmSimulatorHandle;
}

const EVM_WASM_SPECIFIERS = ["/evm-wasm/kda_pact_evm_wasm.js", "@pact-toolbox/evm-wasm"] as const;

let wasmProbePromise: Promise<OptionalEvmWasmModule | null> | undefined;

export function createRpcError(code: number, message: string, data?: unknown): EvmRpcError {
  const err = new Error(message) as Error & { code: number; data?: unknown };
  err.code = code;
  if (data !== undefined) {
    err.data = data;
  }
  return err;
}

export function evmChainMeta(network: EvmNetworkName, chainwebChainId: number): EvmChainMeta | undefined {
  return EVM_NETWORK_CHAINS[network].find((c) => c.chainwebChainId === chainwebChainId);
}

/**
 * Wraps an `EvmWasmSimulatorHandle` (from `kda-pact-evm-wasm`) as an EIP-1193
 * provider compatible with viem's `custom(provider)` transport.
 */
export function wrapEvmSimulator(
  network: EvmNetworkName,
  handle: EvmWasmSimulatorHandle,
): EvmSimProvider {
  let nextId = 1;
  return {
    network,
    chainwebChainId: handle.chainwebChainId(),
    ethChainId: Number(handle.chainId()),
    async request<T = unknown>(args: Eip1193RequestArgs): Promise<T> {
      const payload = JSON.stringify({
        jsonrpc: "2.0",
        id: nextId++,
        method: args.method,
        params: args.params ?? [],
      });
      const parsed = JSON.parse(handle.rpc(payload)) as {
        result?: T;
        error?: { code: number; message: string; data?: unknown };
      };
      if (parsed.error) {
        throw createRpcError(parsed.error.code, parsed.error.message, parsed.error.data);
      }
      return parsed.result as T;
    },
    setAutoMine(enabled: boolean): void {
      handle.setAutoMine(enabled);
    },
    mineBlock(): string {
      return handle.mineBlock();
    },
    blockNumber(): bigint {
      return handle.blockNumber();
    },
    eventProof(targetChain: number, height: bigint, txIndex: bigint, eventIndex: bigint): string {
      return handle.eventProof(targetChain, height, txIndex, eventIndex);
    },
    reset(): void {
      handle.reset();
    },
    dispose(): void {
      handle.free?.();
    },
  };
}

/**
 * Lazily loads the optional isolated `kda-pact-evm-wasm` bundle if present.
 */
export async function probeEvmWasm(): Promise<OptionalEvmWasmModule | null> {
  if (wasmProbePromise !== undefined) return wasmProbePromise;
  wasmProbePromise = (async () => {
    for (const specifier of EVM_WASM_SPECIFIERS) {
      try {
        const mod = (await import(/* @vite-ignore */ specifier)) as OptionalEvmWasmModule;
        if (typeof mod.default === "function") {
          await mod.default();
        }
        if (typeof mod.EvmSimulator === "function") {
          return mod;
        }
      } catch {
        // Try next optional browser WASM bundle location.
      }
    }
    return null;
  })();
  return wasmProbePromise;
}

/**
 * Creates a lazy-loaded in-browser EVM simulator provider for `network` and
 * `chainwebChainId` (20..24), or `null` if `kda-pact-evm-wasm` is not built.
 */
export async function createEvmWasmProvider(
  network: EvmNetworkName,
  chainwebChainId: number,
): Promise<EvmSimProvider | null> {
  const mod = await probeEvmWasm();
  if (!mod?.EvmSimulator) return null;
  return wrapEvmSimulator(network, new mod.EvmSimulator(network, chainwebChainId));
}

/**
 * Creates an EIP-1193 provider targeting a running `pact devnet start --evm`
 * HTTP endpoint (`POST {endpoint}/evm/{chainwebChainId}`).
 */
export function createEvmHttpProvider(
  endpoint: string,
  chainwebChainId: number,
  fetchImpl: typeof fetch = fetch,
): Eip1193Provider {
  const base = endpoint.replace(/\/+$/, "");
  const url = `${base}/evm/${chainwebChainId}`;
  let nextId = 1;
  return {
    async request<T = unknown>(args: Eip1193RequestArgs): Promise<T> {
      const response = await fetchImpl(url, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: nextId++,
          method: args.method,
          params: args.params ?? [],
        }),
      });
      if (!response.ok) {
        throw createRpcError(-32000, `HTTP ${response.status}: ${await response.text()}`);
      }
      const parsed = (await response.json()) as {
        result?: T;
        error?: { code: number; message: string; data?: unknown };
      };
      if (parsed.error) {
        throw createRpcError(parsed.error.code, parsed.error.message, parsed.error.data);
      }
      return parsed.result as T;
    },
  };
}
