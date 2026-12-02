import {
  type DependencyList,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type {
  Account,
  DetectedWallet,
  NetworkInfo,
  Wallet,
} from "@pact-toolbox/wallet";
import {
  type Command,
  type LocalOptions,
  type Result,
  type UnsignedCommand,
  exec,
  isSigned,
} from "@pact-toolbox/wasm";

import { usePact } from "./context.js";

export interface UseAccountResult {
  readonly account: Account | null;
  readonly accounts: readonly Account[];
  readonly wallet: Wallet | null;
  readonly network: NetworkInfo | null;
  /** Active account's address (`account.accountName`), or `null` when disconnected. */
  readonly address: string | null;
  /** Primary Ed25519 signing public key of the active account, or `null`. */
  readonly publicKey: string | null;
  readonly isConnected: boolean;
  readonly status: "connected" | "disconnected";
  readonly selectAccount: (account: Account) => void;
  readonly disconnect: () => Promise<void>;
}

interface RegistrySnapshot {
  readonly account: Account | null;
  readonly accounts: readonly Account[];
  readonly wallet: Wallet | null;
  readonly network: NetworkInfo | null;
}

/**
 * Subscribes reactively to the active wallet & account in `WalletRegistry`
 * using `useSyncExternalStore`. Ideal for building completely custom wallet UI.
 */
export function useAccount(): UseAccountResult {
  const { registry } = usePact();
  const snapRef = useRef<RegistrySnapshot | null>(null);

  const getSnapshot = useCallback((): RegistrySnapshot => {
    const prev = snapRef.current;
    if (
      prev !== null &&
      prev.account === registry.account &&
      prev.accounts === registry.accounts &&
      prev.wallet === registry.active &&
      prev.network === registry.network
    ) {
      return prev;
    }
    const next: RegistrySnapshot = {
      account: registry.account,
      accounts: registry.accounts,
      wallet: registry.active,
      network: registry.network,
    };
    snapRef.current = next;
    return next;
  }, [registry]);

  const subscribe = useCallback(
    (onStoreChange: () => void) => registry.onChange(onStoreChange),
    [registry],
  );

  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  const selectAccount = useCallback(
    (account: Account) => {
      registry.selectAccount(account);
    },
    [registry],
  );

  const disconnect = useCallback(() => registry.disconnect(), [registry]);

  return {
    account: snap.account,
    accounts: snap.accounts,
    wallet: snap.wallet,
    network: snap.network,
    address: snap.account?.accountName ?? null,
    publicKey: snap.account?.publicKeys[0] ?? null,
    isConnected: snap.wallet !== null,
    status: snap.wallet !== null ? "connected" : "disconnected",
    selectAccount,
    disconnect,
  };
}

export interface UseWalletsResult {
  /** All registered + discovered wallet adapters. */
  readonly wallets: readonly Wallet[];
  /** Probe results (`{ wallet, available }`) for each adapter. */
  readonly detected: readonly DetectedWallet[];
  readonly isDetecting: boolean;
  readonly refresh: () => Promise<readonly DetectedWallet[]>;
}

/**
 * Lists and probes all registered + EIP-6963-discovered Kadena wallet adapters
 * so custom connect dialogs can render installed vs installable wallets.
 */
export function useWallets(): UseWalletsResult {
  const { registry } = usePact();
  const [wallets, setWallets] = useState<readonly Wallet[]>(() => registry.wallets);
  const [detected, setDetected] = useState<readonly DetectedWallet[]>([]);
  const [isDetecting, setIsDetecting] = useState(true);
  const walletIdsRef = useRef<string>(registry.wallets.map((w) => w.id).join("\0"));

  const refresh = useCallback(async (): Promise<readonly DetectedWallet[]> => {
    setIsDetecting(true);
    try {
      const list = await registry.detect();
      const current = registry.wallets;
      walletIdsRef.current = current.map((w) => w.id).join("\0");
      setWallets(current);
      setDetected(list);
      return list;
    } finally {
      setIsDetecting(false);
    }
  }, [registry]);

  useEffect(() => {
    void refresh();
    return registry.onChange(() => {
      const nextIds = registry.wallets.map((w) => w.id).join("\0");
      if (nextIds !== walletIdsRef.current) {
        walletIdsRef.current = nextIds;
        void refresh();
      }
    });
  }, [registry, refresh]);

  return { wallets, detected, isDetecting, refresh };
}

export interface UseConnectResult {
  readonly connect: (walletId: string, networkId?: string) => Promise<readonly Account[]>;
  readonly disconnect: () => Promise<void>;
  readonly isPending: boolean;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Connects or disconnects a wallet adapter in the active `WalletRegistry`.
 */
export function useConnect(): UseConnectResult {
  const { registry, network } = usePact();
  const [isPending, setIsPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const connect = useCallback(
    async (walletId: string, networkId?: string): Promise<readonly Account[]> => {
      setIsPending(true);
      setError(null);
      try {
        return await registry.connect(walletId, networkId ?? network.id);
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        throw nextErr;
      } finally {
        setIsPending(false);
      }
    },
    [registry, network.id],
  );

  const disconnect = useCallback(async () => {
    setError(null);
    await registry.disconnect();
  }, [registry]);

  const reset = useCallback(() => setError(null), []);

  return { connect, disconnect, isPending, error, reset };
}

export interface UseSignResult {
  readonly sign: (commands: readonly UnsignedCommand[]) => Promise<readonly UnsignedCommand[]>;
  readonly isPending: boolean;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Signs one or more unsigned Pact commands through the connected wallet.
 */
export function useSign(): UseSignResult {
  const { registry } = usePact();
  const [isPending, setIsPending] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const sign = useCallback(
    async (commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> => {
      setIsPending(true);
      setError(null);
      try {
        return await registry.sign(commands);
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        throw nextErr;
      } finally {
        setIsPending(false);
      }
    },
    [registry],
  );

  const reset = useCallback(() => setError(null), []);

  return { sign, isPending, error, reset };
}

export interface UseBalanceOptions {
  /** Account name to query; defaults to the connected wallet's active account. */
  readonly account?: string | null;
  /** Chain ID to query; defaults to `<PactProvider chainId>`. */
  readonly chainId?: string | number;
  /** Set `false` to pause automatic querying. */
  readonly enabled?: boolean;
}

export interface UseBalanceResult {
  /** Raw Pact decimal balance string (e.g. `"1000.0"`), or `null` if unfunded / disconnected. */
  readonly balance: string | null;
  /** Formatted balance string (e.g. `"1,000.00 KDA"`), or `null` when unavailable. */
  readonly formatted: string | null;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<void>;
}

function extractDecimalString(raw: unknown): string | null {
  if (raw === null || raw === undefined) return null;
  const val =
    typeof raw === "object" && raw !== null
      ? "decimal" in raw
        ? (raw as { decimal: unknown }).decimal
        : "value" in raw
          ? (raw as { value: unknown }).value
          : raw
      : raw;
  const text = String(val);
  return text.length > 0 ? text : null;
}

function formatKdaBalance(raw: string | null): string | null {
  if (raw === null) return null;
  const trimmed = raw.trim();
  const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(trimmed);
  if (!match) return `${trimmed} KDA`;
  const sign = match[1] ?? "";
  const wholeRaw = (match[2] ?? "0").replace(/^0+(?=\d)/, "");
  const whole = wholeRaw.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const fracRaw = (match[3] ?? "").replace(/0+$/, "");
  const frac = fracRaw.length < 2 ? fracRaw.padEnd(2, "0") : fracRaw.slice(0, 4);
  return `${sign}${whole}.${frac} KDA`;
}

/**
 * Queries `(coin.get-balance <account>)` on `chainId` and automatically
 * refreshes when the active account changes, a transaction succeeds, or
 * contracts redeploy.
 */
export function useBalance(options: UseBalanceOptions = {}): UseBalanceResult {
  const { client, network, chainId: defaultChainId, chainRevision } = usePact();
  const { address } = useAccount();

  const targetAccount = options.account !== undefined ? options.account : address;
  const chainId = options.chainId !== undefined ? String(options.chainId) : defaultChainId;
  const enabled = options.enabled ?? true;

  const [balance, setBalance] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const seqRef = useRef(0);

  const refetch = useCallback(async () => {
    const seq = ++seqRef.current;
    if (!enabled || !targetAccount) {
      setBalance(null);
      setError(null);
      setIsLoading(false);
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      const cmd = exec('(coin.get-balance (read-msg "account"))')
        .data("account", targetAccount)
        .meta({ chainId, sender: targetAccount })
        .build(network);
      const res = await client.local(cmd, { preflight: false, signatureVerification: false });
      if (seq !== seqRef.current) return;
      if (res.result.status === "success") {
        setBalance(extractDecimalString(res.result.data));
      } else {
        // Account not yet created in coin-table -> null balance without surfacing a hard error.
        setBalance(null);
      }
    } catch (err) {
      if (seq !== seqRef.current) return;
      setError(err instanceof Error ? err : new Error(String(err)));
      setBalance(null);
    } finally {
      if (seq === seqRef.current) setIsLoading(false);
    }
  }, [enabled, targetAccount, chainId, network, client]);

  useEffect(() => {
    void refetch();
  }, [refetch, chainRevision]);

  return {
    balance,
    formatted: formatKdaBalance(balance),
    isLoading,
    error,
    refetch,
  };
}

export interface UseLocalReadOptions {
  readonly enabled?: boolean;
  readonly preflight?: boolean;
  readonly signatureVerification?: boolean;
}

export interface UseLocalReadResult<R> {
  /** Decoded Pact return value when `status === "success"`, otherwise `null`. */
  readonly data: R | null;
  /** Full Chainweb `/local` `Result<R>` envelope. */
  readonly result: Result<R> | null;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => Promise<void>;
}

/**
 * Declarative read-only `/local` contract query hook. Accepts a builder
 * function returning a typed `Command<R>` (or `null` to skip) and re-runs
 * whenever `deps` change, a transaction lands, or contracts redeploy.
 */
export function useLocalRead<R = unknown>(
  buildCommand: () => Command<R> | null | undefined,
  deps: DependencyList = [],
  options: UseLocalReadOptions = {},
): UseLocalReadResult<R> {
  const { client, chainRevision } = usePact();
  const enabled = options.enabled ?? true;
  const preflight = options.preflight ?? false;
  const signatureVerification = options.signatureVerification ?? false;

  const [data, setData] = useState<R | null>(null);
  const [result, setResult] = useState<Result<R> | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<Error | null>(null);

  const builderRef = useRef(buildCommand);
  builderRef.current = buildCommand;
  const seqRef = useRef(0);

  const refetch = useCallback(async () => {
    const seq = ++seqRef.current;
    if (!enabled) {
      setIsLoading(false);
      return;
    }
    const cmd = builderRef.current();
    if (cmd === null || cmd === undefined) {
      setData(null);
      setResult(null);
      setError(null);
      setIsLoading(false);
      return;
    }
    setIsLoading(true);
    setError(null);
    try {
      const localOpts: LocalOptions = { preflight, signatureVerification };
      const res = await client.local<R>(cmd, localOpts);
      if (seq !== seqRef.current) return;
      setResult(res);
      if (res.result.status === "success") {
        setData(res.result.data);
      } else {
        setData(null);
        setError(new Error(res.result.error.message));
      }
    } catch (err) {
      if (seq !== seqRef.current) return;
      setData(null);
      setResult(null);
      setError(err instanceof Error ? err : new Error(String(err)));
    } finally {
      if (seq === seqRef.current) setIsLoading(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, enabled, preflight, signatureVerification, ...deps]);

  useEffect(() => {
    void refetch();
  }, [refetch, chainRevision]);

  return { data, result, isLoading, error, refetch };
}

export type TransactionStatus = "idle" | "signing" | "sending" | "polling" | "success" | "error";

export interface SendTransactionOutcome<R = unknown> {
  readonly requestKey: string;
  readonly result: Result<R>;
  readonly data: R;
  readonly gas: number;
}

export interface UseSendTransactionResult<R = unknown> {
  readonly send: (command: Command<R> | UnsignedCommand) => Promise<SendTransactionOutcome<R>>;
  readonly status: TransactionStatus;
  readonly isPending: boolean;
  readonly data: R | null;
  readonly result: Result<R> | null;
  readonly requestKey: string | null;
  readonly gas: number | null;
  readonly error: Error | null;
  readonly reset: () => void;
}

/**
 * Declarative write-transaction hook: signs an unsigned Pact command through
 * the connected wallet, submits it to Chainweb `/send`, polls `/poll` until
 * mined, and automatically refreshes all `useBalance` & `useLocalRead` hooks
 * under `<PactProvider>`.
 */
export function useSendTransaction<R = unknown>(): UseSendTransactionResult<R> {
  const { client, registry, notifyChainMutated } = usePact();
  const [status, setStatus] = useState<TransactionStatus>("idle");
  const [data, setData] = useState<R | null>(null);
  const [result, setResult] = useState<Result<R> | null>(null);
  const [requestKey, setRequestKey] = useState<string | null>(null);
  const [gas, setGas] = useState<number | null>(null);
  const [error, setError] = useState<Error | null>(null);

  const send = useCallback(
    async (command: Command<R> | UnsignedCommand): Promise<SendTransactionOutcome<R>> => {
      setStatus("signing");
      setError(null);
      try {
        const [signed] = await registry.sign([command]);
        if (!signed) throw new Error("Wallet did not return a signed command");
        if (!isSigned(signed)) {
          throw new Error("Command is missing one or more required signatures");
        }

        setStatus("sending");
        const [descriptor] = await client.send(signed);
        if (!descriptor) throw new Error("Node did not return a request key");
        setRequestKey(descriptor.requestKey);

        setStatus("polling");
        const polled = await client.poll([descriptor]);
        const outcome = polled[descriptor.requestKey] as Result<R> | undefined;
        if (!outcome) {
          throw new Error(`No transaction result returned for ${descriptor.requestKey}`);
        }
        setResult(outcome);
        setGas(outcome.gas);
        if (outcome.result.status !== "success") {
          throw new Error(outcome.result.error.message);
        }

        setData(outcome.result.data);
        setStatus("success");
        notifyChainMutated();
        return {
          requestKey: descriptor.requestKey,
          result: outcome,
          data: outcome.result.data,
          gas: outcome.gas,
        };
      } catch (err) {
        const nextErr = err instanceof Error ? err : new Error(String(err));
        setError(nextErr);
        setStatus("error");
        throw nextErr;
      }
    },
    [client, registry, notifyChainMutated],
  );

  const reset = useCallback(() => {
    setStatus("idle");
    setData(null);
    setResult(null);
    setRequestKey(null);
    setGas(null);
    setError(null);
  }, []);

  return {
    send,
    status,
    isPending: status === "signing" || status === "sending" || status === "polling",
    data,
    result,
    requestKey,
    gas,
    error,
    reset,
  };
}
