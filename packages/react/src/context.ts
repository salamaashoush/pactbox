import {
  type ReactElement,
  type ReactNode,
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type Wallet,
  WalletRegistry,
  type WalletRegistryOptions,
} from "@pact-toolbox/wallet";
import type {
  WalletThemePresetName,
  WalletUiBranding,
  WalletUiTheme,
} from "@pact-toolbox/wallet-ui";
import {
  type Accounts,
  type Client,
  type Fetch,
  type Network,
  accounts as accountsOn,
  createClient,
} from "@pact-toolbox/wasm";

export interface PactContextValue {
  readonly network: Network;
  readonly client: Client;
  readonly accounts: Accounts;
  readonly registry: WalletRegistry;
  readonly chainId: string;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
  /** Monotonically increments after successful transactions or hot redeploys so read hooks auto-refresh. */
  readonly chainRevision: number;
  /** Manually notifies read hooks (`useBalance`, `useLocalRead`) that on-chain state changed. */
  readonly notifyChainMutated: () => void;
}

const PactContext = createContext<PactContextValue | null>(null);

export interface PactProviderProps {
  /** Target Kadena network descriptor (from `virtual:pact-toolbox/network` or `network(...)`). */
  readonly network: Network;
  /** Optional pre-built Chainweb client; defaults to `createClient(network, { fetch })`. */
  readonly client?: Client;
  /** Optional custom `fetch` passed to `createClient` when `client` is omitted. */
  readonly fetch?: Fetch;
  /** Optional pre-created `WalletRegistry`; when omitted, one is created from `wallets` + auto-discovered Kadena providers. */
  readonly registry?: WalletRegistry;
  /** Explicit wallet adapters to register when `registry` is omitted (e.g. `[eckoWallet(), chainweaverWallet()]`). */
  readonly wallets?: readonly Wallet[];
  /** Options forwarded to `new WalletRegistry(...)` when `registry` is omitted. */
  readonly registryOptions?: WalletRegistryOptions;
  /** Default Chainweb chain ID used by `useBalance`, `useLocalRead`, and `useSendTransaction` (defaults to `"0"`). */
  readonly chainId?: string | number;
  /** Reconnect the previously chosen wallet on mount (defaults to `true`). */
  readonly autoReconnect?: boolean;
  /** Default wallet UI theme preset or token overrides inherited by `<ConnectButton>` and `<ConnectModal>`. */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  /** Default branding/copy overrides inherited by `<ConnectButton>` and `<ConnectModal>`. */
  readonly branding?: WalletUiBranding;
  /** Optional hot-deploy subscription (e.g. `onDeployed` from `virtual:pact-toolbox/network`) to auto-refetch queries on redeploy. */
  readonly onDeployed?: (listener: () => void) => () => void;
  readonly children: ReactNode;
}

/**
 * Declarative root provider for Kadena & Pact 5 React apps. Supplies the
 * Chainweb `client`, `network`, `WalletRegistry`, default `chainId`, wallet UI
 * `theme`/`branding`, and reactive chain invalidation to all hooks and
 * components beneath it.
 */
export function PactProvider(props: PactProviderProps): ReactElement {
  const {
    network,
    client: providedClient,
    fetch: customFetch,
    registry: providedRegistry,
    wallets,
    registryOptions,
    chainId: rawChainId = "0",
    autoReconnect = true,
    theme,
    branding,
    onDeployed: subscribeDeployed,
    children,
  } = props;

  const chainId = String(rawChainId);
  const [chainRevision, setChainRevision] = useState(0);

  const notifyChainMutated = useCallback(() => {
    setChainRevision((n) => n + 1);
  }, []);

  const ownedRegistryRef = useRef<WalletRegistry | null>(null);
  const registry = useMemo(() => {
    if (providedRegistry !== undefined) return providedRegistry;
    if (ownedRegistryRef.current === null) {
      ownedRegistryRef.current = new WalletRegistry(wallets ?? [], registryOptions);
    }
    return ownedRegistryRef.current;
  }, [providedRegistry]);

  useEffect(() => {
    return () => {
      ownedRegistryRef.current?.dispose();
      ownedRegistryRef.current = null;
    };
  }, []);

  const client = useMemo(() => {
    if (providedClient !== undefined) return providedClient;
    return createClient(network, customFetch !== undefined ? { fetch: customFetch } : undefined);
  }, [providedClient, network, customFetch]);

  const accounts = useMemo(
    () => accountsOn(network, customFetch !== undefined ? { fetch: customFetch } : {}),
    [network, customFetch],
  );

  useEffect(() => {
    if (providedClient !== undefined) return;
    return () => {
      client.close?.();
    };
  }, [providedClient, client]);

  useEffect(() => {
    if (!autoReconnect) return;
    void registry.reconnect(network.id).catch(() => {});
  }, [autoReconnect, registry, network.id]);

  useEffect(() => {
    if (subscribeDeployed === undefined) return;
    return subscribeDeployed(() => {
      setChainRevision((n) => n + 1);
    });
  }, [subscribeDeployed]);

  const value = useMemo<PactContextValue>(
    () => ({
      network,
      client,
      accounts,
      registry,
      chainId,
      ...(theme !== undefined ? { theme } : {}),
      ...(branding !== undefined ? { branding } : {}),
      chainRevision,
      notifyChainMutated,
    }),
    [network, client, accounts, registry, chainId, theme, branding, chainRevision, notifyChainMutated],
  );

  return createElement(PactContext.Provider, { value }, children);
}

/**
 * Returns the active `<PactProvider>` context (`network`, `client`, `registry`,
 * `chainId`, `theme`, `branding`, `chainRevision`, `notifyChainMutated`).
 */
export function usePact(): PactContextValue {
  const ctx = useContext(PactContext);
  if (ctx === null) {
    throw new Error("usePact() must be used inside a <PactProvider>");
  }
  return ctx;
}
