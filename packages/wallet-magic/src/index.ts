import {
  type Account,
  type NetworkInfo,
  type SignatureEntry,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  WalletEvents,
  type WalletRuntime,
  makeWalletError,
  resolveRuntime,
  verifySignedCommands,
} from "@pact-toolbox/wallet";

export interface MagicAccountInfo {
  readonly accountName: string;
  readonly alias?: string;
  readonly networkId?: string;
  readonly chainIds?: readonly string[];
  readonly keyset: {
    readonly keys: readonly string[];
    readonly pred: string;
  };
}

export interface MagicSignedTx {
  readonly cmd: string;
  readonly hash?: string;
  readonly sigs: readonly { readonly pubKey?: string; readonly sig?: string | null }[];
}

/** Subset of `magic-sdk` with `@magic-ext/kadena` used by this adapter. */
export interface MagicInstanceLike {
  readonly user: {
    isLoggedIn(): Promise<boolean>;
    logout(): Promise<boolean>;
  };
  readonly kadena: {
    loginWithSpireKey(): Promise<MagicAccountInfo>;
    signTransactionWithSpireKey(tx: {
      readonly cmd: string;
      readonly hash: string;
      readonly sigs: readonly { readonly pubKey: string; readonly sig?: string }[];
    }): Promise<{ readonly transactions: readonly MagicSignedTx[] }>;
  };
}

export interface MagicWalletOptions {
  readonly apiKey: string;
  readonly rpcUrl?: string;
  readonly chainId?: string;
  readonly createAccountsOnChain?: boolean;
  /** Pre-initialised Magic instance, or a factory for tests and custom setups. */
  readonly magic?: MagicInstanceLike | ((networkId: string) => Promise<MagicInstanceLike>);
  readonly runtime?: WalletRuntime;
}

function toAccount(info: MagicAccountInfo, networkId: string): Account {
  const keys = [...info.keyset.keys];
  return {
    accountName: info.accountName,
    ...(info.alias !== undefined ? { label: info.alias } : {}),
    networkId: info.networkId ?? networkId,
    contract: "coin",
    keyset: { keys, pred: info.keyset.pred },
    existsOnChains: info.chainIds !== undefined ? [...info.chainIds] : [],
    publicKeys: keys,
  };
}

function normalizeSigs(asked: UnsignedCommand, returned: MagicSignedTx): readonly SignatureEntry[] {
  return returned.sigs.map((entry, index) => {
    const rawSig = entry.sig as unknown;
    const sig =
      rawSig === null || rawSig === undefined
        ? null
        : typeof rawSig === "string"
          ? rawSig
          : typeof rawSig === "object"
            ? JSON.stringify(rawSig)
            : null;
    return {
      pubKey: entry.pubKey ?? asked.sigs[index]?.pubKey ?? "",
      sig,
    };
  });
}

const DEFAULT_RPC_URLS: Readonly<Record<string, string>> = {
  mainnet01: "https://api.chainweb.com",
  testnet06: "https://api.testnet.chainweb-community.org",
};

function resolveRpcUrl(networkId: string, explicit: string | undefined, runtime: WalletRuntime): string {
  if (explicit !== undefined && explicit !== "") return explicit;
  const known = DEFAULT_RPC_URLS[networkId];
  if (known !== undefined) return known;
  throw makeWalletError(
    `Magic requires options.rpcUrl for network ${JSON.stringify(networkId)} (no default public RPC endpoint)`,
    runtime,
  );
}

/**
 * Magic adapter over `magic-sdk` and `@magic-ext/kadena`, signing each command
 * with `signTransactionWithSpireKey` and verifying every returned signature and
 * command text in Rust via `addSignatures`.
 */
export function magicWallet(options: MagicWalletOptions): Wallet {
  const events = new WalletEvents();
  let instance: MagicInstanceLike | undefined;
  let connectedNetwork: string | undefined;
  let connectedRpcUrl: string | undefined;
  let activeAccount: Account | undefined;

  async function ensureMagic(networkId: string, runtime: WalletRuntime): Promise<MagicInstanceLike> {
    if (instance !== undefined && connectedNetwork === networkId) return instance;
    try {
      if (options.magic !== undefined) {
        connectedRpcUrl = options.rpcUrl ?? DEFAULT_RPC_URLS[networkId];
        instance = typeof options.magic === "function" ? await options.magic(networkId) : options.magic;
      } else {
        const rpcUrl = resolveRpcUrl(networkId, options.rpcUrl, runtime);
        const [{ Magic }, { KadenaExtension }] = (await Promise.all([
          import("magic-sdk" as string),
          import("@magic-ext/kadena" as string),
        ])) as [
          { Magic: new (apiKey: string, opts: { extensions: unknown[] }) => MagicInstanceLike },
          {
            KadenaExtension: new (opts: {
              rpcUrl: string;
              chainId: string;
              networkId: string;
              createAccountsOnChain: boolean;
            }) => unknown;
          },
        ];
        const extension = new KadenaExtension({
          rpcUrl,
          chainId: options.chainId ?? "0",
          networkId,
          createAccountsOnChain: options.createAccountsOnChain ?? true,
        });
        connectedRpcUrl = rpcUrl;
        instance = new Magic(options.apiKey, { extensions: [extension] });
      }
    } catch (error) {
      if (error instanceof Error && error.name === "WalletError") throw error;
      throw makeWalletError(
        `Failed to initialise Magic: ${error instanceof Error ? error.message : String(error)}`,
        runtime,
      );
    }
    return instance;
  }

  return {
    id: "magic",
    name: "Magic",
    kind: "remote",
    detect(): Promise<boolean> {
      return Promise.resolve(options.magic !== undefined || options.apiKey !== "");
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      const rt = await resolveRuntime(options.runtime);
      const magic = await ensureMagic(networkId, rt);
      try {
        const info = await magic.kadena.loginWithSpireKey();
        activeAccount = toAccount(info, networkId);
        connectedNetwork = networkId;
        return [activeAccount];
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
    },
    async disconnect(): Promise<void> {
      const current = instance;
      instance = undefined;
      activeAccount = undefined;
      connectedNetwork = undefined;
      connectedRpcUrl = undefined;
      if (current !== undefined) {
        try {
          await current.user.logout();
        } catch {
          // Ignore logout errors when session already expired.
        }
      }
      events.emit("disconnect");
    },
    accounts(): Promise<readonly Account[]> {
      return Promise.resolve(activeAccount !== undefined ? [activeAccount] : []);
    },
    network(): Promise<NetworkInfo> {
      const networkId = connectedNetwork ?? "";
      const url = connectedRpcUrl ?? options.rpcUrl;
      return Promise.resolve({
        networkName: networkId,
        networkId,
        urls: url !== undefined && url !== "" ? [url] : [],
      });
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      if (instance === undefined || activeAccount === undefined) {
        throw makeWalletError("Magic is not connected", rt);
      }
      const returned: { cmd: string; sigs: readonly SignatureEntry[] }[] = [];
      for (const cmd of commands) {
        let result: { readonly transactions?: readonly MagicSignedTx[] } | undefined;
        try {
          result = await instance.kadena.signTransactionWithSpireKey({
            cmd: cmd.cmd,
            hash: cmd.hash,
            sigs: cmd.sigs.map((s) => ({
              pubKey: s.pubKey,
              ...(s.sig !== null ? { sig: s.sig } : {}),
            })),
          });
        } catch (error) {
          throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
        }
        const signed = Array.isArray(result?.transactions) ? result.transactions[0] : undefined;
        if (signed === undefined || typeof signed.cmd !== "string" || !Array.isArray(signed.sigs)) {
          throw makeWalletError("Magic returned an invalid signed transaction response", rt);
        }
        returned.push({ cmd: signed.cmd, sigs: normalizeSigs(cmd, signed) });
      }
      return verifySignedCommands(rt, commands, returned);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
