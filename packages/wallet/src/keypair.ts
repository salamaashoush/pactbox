import { WalletEvents } from "./events.js";
import {
  type Account,
  type KeyDescriptor,
  type NetworkInfo,
  type SecretKey,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  type WalletRuntime,
} from "./types.js";
import { makeWalletError, resolveRuntime } from "./verify.js";

export interface KeypairEntry {
  /** The secret key: hex (32 bytes Ed25519, or 64 the seed then its public key; 64, 96 or 128 SLH-DSA), or `{ secretKey, scheme }`. */
  readonly secret: SecretKey;
  /** Account name; defaults to the key's own, `k:<publicKey>` or `q:<publicKey>`. */
  readonly accountName?: string;
  readonly label?: string;
  readonly contract?: string;
  readonly existsOnChains?: readonly string[];
}

export interface KeypairWalletOptions {
  readonly keys: readonly KeypairEntry[];
  readonly networkId: string;
  readonly networkName?: string;
  readonly urls?: readonly string[];
  readonly id?: string;
  readonly name?: string;
  readonly runtime?: WalletRuntime;
}

interface ResolvedKey {
  readonly secret: SecretKey;
  readonly key: KeyDescriptor;
  readonly account: Account;
}

/**
 * In-memory keypair wallet for Node scripts and tests, of Ed25519 and SLH-DSA
 * keys alike. All key derivation and signing run in Rust (`keyPair`,
 * `signWithKey`); SLH-DSA signing needs `@pactbox/node`.
 */
export function keypairWallet(options: KeypairWalletOptions): Wallet {
  const events = new WalletEvents();
  const id = options.id ?? "keypair";
  const name = options.name ?? "Keypair";
  let connectedNetwork = options.networkId;
  let connected = false;
  let resolved: ResolvedKey[] | undefined;

  async function ensureKeys(networkId: string): Promise<readonly ResolvedKey[]> {
    const rt = await resolveRuntime(options.runtime);
    if (resolved !== undefined && connectedNetwork === networkId) return resolved;
    resolved = options.keys.map((entry) => {
      const pair = rt.keyPair(entry.secret);
      const key: KeyDescriptor = {
        publicKey: pair.publicKey,
        scheme: pair.scheme,
        keysetKey: pair.keysetKey,
        account: pair.account,
      };
      const account: Account = {
        accountName: entry.accountName ?? key.account,
        ...(entry.label !== undefined ? { label: entry.label } : {}),
        networkId,
        contract: entry.contract ?? "coin",
        keyset: { keys: [key.keysetKey], pred: "keys-all" },
        existsOnChains: entry.existsOnChains ?? [],
        publicKeys: [key.publicKey],
        keys: [key],
      };
      return { secret: entry.secret, key, account };
    });
    return resolved;
  }

  return {
    id,
    name,
    kind: "local",
    detect(): Promise<boolean> {
      return Promise.resolve(options.keys.length > 0);
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      const keys = await ensureKeys(networkId);
      connectedNetwork = networkId;
      connected = true;
      return keys.map((k) => k.account);
    },
    disconnect(): Promise<void> {
      connected = false;
      events.emit("disconnect");
      return Promise.resolve();
    },
    async accounts(): Promise<readonly Account[]> {
      if (!connected) return [];
      const keys = await ensureKeys(connectedNetwork);
      return keys.map((k) => k.account);
    },
    network(): Promise<NetworkInfo> {
      return Promise.resolve({
        networkName: options.networkName ?? connectedNetwork,
        networkId: connectedNetwork,
        urls: options.urls ?? [],
      });
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      if (!connected) throw makeWalletError(`${name} is not connected`, rt);
      const keys = await ensureKeys(connectedNetwork);
      return commands.map((command) => {
        const decoded = rt.decodePayload(command.cmd);
        if (decoded.networkId !== null && decoded.networkId !== connectedNetwork) {
          throw makeWalletError(
            `${name} is connected to ${connectedNetwork}, not ${decoded.networkId}`,
            rt,
          );
        }
        let current = command;
        const needed = new Set(current.sigs.filter((s) => s.sig === null).map((s) => s.pubKey));
        for (const held of keys) {
          if (needed.has(held.key.publicKey)) {
            current = rt.signWithKey(current, held.secret);
          }
        }
        return current;
      });
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
