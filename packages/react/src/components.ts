import {
  type CSSProperties,
  Fragment,
  type ReactElement,
  type ReactNode,
  createElement,
  useEffect,
  useRef,
  useState,
} from "react";
import type { Account, Wallet } from "@pact-toolbox/wallet";
import {
  type AccountPickerProps,
  type ConnectDialogProps,
  type MountHandle,
  type WalletThemePresetName,
  type WalletUiBranding,
  type WalletUiTheme,
  mountAccountPicker,
  mountConnectDialog,
} from "@pact-toolbox/wallet-ui";

import { usePact } from "./context.js";
import { useAccount, useBalance } from "./hooks.js";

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

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountConnectDialog(el, {
      registry,
      networkId,
      open: props.open,
      onOpenChange: props.onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
      ...(branding !== undefined ? { branding } : {}),
      ...(theme !== undefined ? { theme } : {}),
    });
    handleRef.current = handle;
    return () => {
      handle();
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
  /** Pass `false` to disable automatic `coin.get-balance` fetching for the trigger pill. */
  readonly showBalance?: boolean;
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
 *   `AccountPicker` + `ConnectDialog` with live balance automatically fetched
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

  const setOpen = (next: boolean): void => {
    setInternalOpen(next);
    props.onConnectOpenChange?.(next);
  };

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

  return createElement(ShadowAccountPicker, {
    networkId,
    balance: showBalance && formatted !== null ? formatted : undefined,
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

function ShadowAccountPicker(props: {
  readonly registry: ReturnType<typeof usePact>["registry"];
  readonly networkId: string;
  readonly balance?: string | undefined;
  readonly connectOpen: boolean;
  readonly onConnectOpenChange: (open: boolean) => void;
  readonly pairingUri?: string | null | undefined;
  readonly theme?: WalletUiTheme | WalletThemePresetName | undefined;
  readonly branding?: WalletUiBranding | undefined;
  readonly className?: string | undefined;
  readonly style?: CSSProperties | undefined;
}): ReactElement {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<AccountPickerProps> | null>(null);

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountAccountPicker(el, {
      registry: props.registry,
      networkId: props.networkId,
      connectOpen: props.connectOpen,
      onConnectOpenChange: props.onConnectOpenChange,
      ...(props.balance !== undefined ? { balance: props.balance } : {}),
      ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
    handleRef.current = handle;
    return () => {
      handle();
      handleRef.current = null;
    };
  }, [props.registry]);

  useEffect(() => {
    handleRef.current?.update({
      networkId: props.networkId,
      connectOpen: props.connectOpen,
      onConnectOpenChange: props.onConnectOpenChange,
      ...(props.balance !== undefined ? { balance: props.balance } : {}),
      ...(props.pairingUri !== undefined ? { pairingUri: props.pairingUri } : {}),
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
  }, [
    props.networkId,
    props.balance,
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
  ["#10b981", "#059669"],
  ["#8b5cf6", "#ec4899"],
  ["#f59e0b", "#ef4444"],
  ["#06b6d4", "#2563eb"],
  ["#ec4899", "#f43f5e"],
  ["#14b8a6", "#0284c7"],
  ["#6366f1", "#a855f7"],
];

function hashSeed(seed: string): number {
  let h = 2166136261;
  for (let i = 0; i < seed.length; i++) {
    h ^= seed.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return Math.abs(h);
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
  const initial = (props.label ?? props.address).replace(/^k:/, "").slice(0, 1).toUpperCase() || "K";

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
