import {
  type CSSProperties,
  Fragment,
  type ReactElement,
  type ReactNode,
  createElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import type { Account, Wallet } from "@pact-toolbox/wallet";
import type {
  ConnectButtonProps as WalletButtonProps,
  ConnectDialogProps,
  MountHandle,
  WalletThemePresetName,
  WalletUiBranding,
  WalletUiTheme,
} from "@pact-toolbox/wallet-ui";

import { usePact } from "./context.js";
import { useAccount, useBalance } from "./hooks.js";

let walletUiPromise: Promise<typeof import("@pact-toolbox/wallet-ui")> | null = null;

function loadWalletUi(): Promise<typeof import("@pact-toolbox/wallet-ui")> {
  if (walletUiPromise === null) {
    walletUiPromise = import("@pact-toolbox/wallet-ui");
  }
  return walletUiPromise;
}

export interface ConnectModalProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly networkId?: string;
  readonly pairingUri?: string | null;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
}

/**
 * Declarative React wrapper around `@pact-toolbox/wallet-ui`'s themed
 * `ConnectDialog` (Shadow DOM isolated, inherits `registry`, `network`, `theme`,
 * and `branding` from `<PactProvider>`).
 */
export function ConnectModal(props: ConnectModalProps): ReactElement {
  const { registry, network, theme: ctxTheme, branding: ctxBranding } = usePact();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<ConnectDialogProps> | null>(null);

  const networkId = props.networkId ?? network.id;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;

  const latestPropsRef = useRef<ConnectDialogProps>({
    registry,
    networkId,
    open: props.open,
    onOpenChange: props.onOpenChange,
    ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
    ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
    ...(branding !== undefined ? { branding } : {}),
    ...(theme !== undefined ? { theme } : {}),
  });
  latestPropsRef.current = {
    registry,
    networkId,
    open: props.open,
    onOpenChange: props.onOpenChange,
    ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
    ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
    ...(branding !== undefined ? { branding } : {}),
    ...(theme !== undefined ? { theme } : {}),
  };

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    let cancelled = false;
    void loadWalletUi().then((mod) => {
      if (cancelled) return;
      const handle = mod.mountConnectDialog(el, latestPropsRef.current);
      handleRef.current = handle;
    });
    return () => {
      cancelled = true;
      handleRef.current?.();
      handleRef.current = null;
    };
  }, [registry]);

  useEffect(() => {
    handleRef.current?.update({
      networkId,
      open: props.open,
      onOpenChange: props.onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
      ...(branding !== undefined ? { branding } : {}),
      ...(theme !== undefined ? { theme } : {}),
    });
  }, [networkId, props.open, props.onOpenChange, props.onConnected, props.pairingUri, branding, theme]);

  return createElement("div", { ref: hostRef, style: { display: "contents" } });
}

export interface ConnectButtonRenderProps {
  readonly account: Account | null;
  readonly accounts: readonly Account[];
  readonly wallet: Wallet | null;
  readonly address: string | null;
  readonly balance: string | null;
  readonly formattedBalance: string | null;
  readonly isConnected: boolean;
  readonly connectModalOpen: boolean;
  readonly openConnectModal: () => void;
  readonly closeConnectModal: () => void;
  readonly selectAccount: (account: Account) => void;
  readonly disconnect: () => Promise<void>;
}

export interface ConnectButtonProps {
  readonly networkId?: string;
  readonly chainId?: string | number;
  /** Pass `false` to disable automatic balance fetching for the trigger pill. */
  readonly showBalance?: boolean;
  /** Optional subtitle rendered under the balance in the wallet trigger/menu. */
  readonly balanceDetail?: string;
  readonly pairingUri?: string | null;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
  readonly className?: string;
  readonly style?: CSSProperties;
  /**
   * Optional render-prop escape hatch for building a 100% custom connect /
   * account button while still delegating the wallet selection modal to
   * `<ConnectModal>`.
   */
  readonly children?: (state: ConnectButtonRenderProps) => ReactNode;
}

/**
 * Drop-in declarative React wallet connect & account switcher button.
 *
 * - Without `children`: renders `@pact-toolbox/wallet-ui`'s themed Shadow DOM
 *   `ConnectButton` + `ConnectDialog` with live balance automatically fetched
 *   via `useBalance()`.
 * - With a `children` render prop: lets you render any custom React button UI
 *   while calling `openConnectModal()` to launch the themed wallet picker.
 */
export function ConnectButton(props: ConnectButtonProps): ReactElement {
  const { registry, network, chainId: ctxChainId, theme: ctxTheme, branding: ctxBranding } = usePact();
  const { account, accounts, wallet, address, isConnected, selectAccount, disconnect } = useAccount();
  const [internalOpen, setInternalOpen] = useState(false);

  const networkId = props.networkId ?? network.id;
  const chainId = props.chainId !== undefined ? String(props.chainId) : ctxChainId;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;
  const showBalance = props.showBalance ?? branding?.showBalance ?? true;
  const isOpen = props.connectOpen ?? internalOpen;

  const onOpenChangeProp = props.onConnectOpenChange;
  const setOpen = useCallback(
    (next: boolean): void => {
      setInternalOpen(next);
      onOpenChangeProp?.(next);
    },
    [onOpenChangeProp],
  );

  const { balance, formatted } = useBalance({
    chainId,
    enabled: showBalance && isConnected,
  });

  if (typeof props.children === "function") {
    return createElement(
      Fragment,
      null,
      props.children({
        account,
        accounts,
        wallet,
        address,
        balance,
        formattedBalance: formatted,
        isConnected,
        connectModalOpen: isOpen,
        openConnectModal: () => setOpen(true),
        closeConnectModal: () => setOpen(false),
        selectAccount,
        disconnect,
      }),
      createElement(ConnectModal, {
        open: isOpen,
        onOpenChange: setOpen,
        networkId,
        ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
        ...(theme !== undefined ? { theme } : {}),
        ...(branding !== undefined ? { branding } : {}),
      }),
    );
  }

  return createElement(ShadowConnectButton, {
    networkId,
    balance: showBalance && balance !== null ? balance : undefined,
    balanceDetail: props.balanceDetail,
    connectOpen: isOpen,
    onConnectOpenChange: setOpen,
    pairingUri: props.pairingUri,
    theme,
    branding,
    className: props.className,
    style: props.style,
    registry,
  });
}

function ShadowConnectButton(props: {
  readonly registry: ReturnType<typeof usePact>["registry"];
  readonly networkId: string;
  readonly balance?: string | undefined;
  readonly balanceDetail?: string | undefined;
  readonly connectOpen: boolean;
  readonly onConnectOpenChange: (open: boolean) => void;
  readonly pairingUri?: string | null | undefined;
  readonly theme?: WalletUiTheme | WalletThemePresetName | undefined;
  readonly branding?: WalletUiBranding | undefined;
  readonly className?: string | undefined;
  readonly style?: CSSProperties | undefined;
}): ReactElement {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<WalletButtonProps> | null>(null);

  const latestPropsRef = useRef<WalletButtonProps>({
    registry: props.registry,
    networkId: props.networkId,
    connectOpen: props.connectOpen,
    onConnectOpenChange: props.onConnectOpenChange,
    ...(props.balance !== undefined ? { balance: props.balance } : {}),
    ...(props.balanceDetail !== undefined ? { balanceDetail: props.balanceDetail } : {}),
    ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
    ...(props.branding !== undefined ? { branding: props.branding } : {}),
    ...(props.theme !== undefined ? { theme: props.theme } : {}),
  });
  latestPropsRef.current = {
    registry: props.registry,
    networkId: props.networkId,
    connectOpen: props.connectOpen,
    onConnectOpenChange: props.onConnectOpenChange,
    ...(props.balance !== undefined ? { balance: props.balance } : {}),
    ...(props.balanceDetail !== undefined ? { balanceDetail: props.balanceDetail } : {}),
    ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
    ...(props.branding !== undefined ? { branding: props.branding } : {}),
    ...(props.theme !== undefined ? { theme: props.theme } : {}),
  };

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    let cancelled = false;
    void loadWalletUi().then((mod) => {
      if (cancelled) return;
      const handle = mod.mountConnectButton(el, latestPropsRef.current);
      handleRef.current = handle;
    });
    return () => {
      cancelled = true;
      handleRef.current?.();
      handleRef.current = null;
    };
  }, [props.registry]);

  useEffect(() => {
    // Always include `balance` and `balanceDetail` (even when `undefined`) so
    // disconnecting or switching to an unfunded account clears stale values.
    handleRef.current?.update({
      networkId: props.networkId,
      connectOpen: props.connectOpen,
      onConnectOpenChange: props.onConnectOpenChange,
      balance: props.balance,
      balanceDetail: props.balanceDetail,
      ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    } as Partial<WalletButtonProps>);
  }, [
    props.networkId,
    props.balance,
    props.balanceDetail,
    props.connectOpen,
    props.onConnectOpenChange,
    props.pairingUri,
    props.branding,
    props.theme,
  ]);

  return createElement("div", {
    ref: hostRef,
    ...(props.className !== undefined ? { className: props.className } : {}),
    ...(props.style !== undefined ? { style: props.style } : {}),
  });
}

const AVATAR_GRADIENTS: readonly [string, string][] = [
  ["#3b82f6", "#6366f1"],
  ["#10b981", "#06b6d4"],
  ["#ec4899", "#f43f5e"],
  ["#f59e0b", "#ef4444"],
  ["#8b5cf6", "#d946ef"],
  ["#14b8a6", "#3b82f6"],
];

function hashSeed(seed: string): number {
  let hash = 0;
  for (let i = 0; i < seed.length; i++) {
    hash = (hash * 31 + seed.charCodeAt(i)) | 0;
  }
  return Math.abs(hash);
}

export interface AccountAvatarProps {
  readonly address: string;
  readonly label?: string;
  readonly size?: number;
  readonly className?: string;
  readonly style?: CSSProperties;
}

/**
 * Pure React deterministic gradient monogram avatar for building custom wallet
 * headers and account pickers.
 */
export function AccountAvatar(props: AccountAvatarProps): ReactElement {
  const size = props.size ?? 24;
  const [from, to] = AVATAR_GRADIENTS[hashSeed(props.address) % AVATAR_GRADIENTS.length] ?? [
    "#3b82f6",
    "#6366f1",
  ];
  const initial = (props.label ?? props.address).replace(/^[kq]:/, "").slice(0, 1).toUpperCase() || "K";

  return createElement(
    "span",
    {
      "aria-hidden": true,
      ...(props.className !== undefined ? { className: props.className } : {}),
      style: {
        display: "inline-flex",
        alignItems: "center",
        justifyContent: "center",
        width: size,
        height: size,
        borderRadius: "9999px",
        flexShrink: 0,
        background: `linear-gradient(135deg, ${from}, ${to})`,
        color: "#ffffff",
        fontWeight: 700,
        fontSize: `${Math.max(10, Math.round(size * 0.44))}px`,
        lineHeight: 1,
        userSelect: "none",
        ...props.style,
      },
    },
    initial,
  );
}
