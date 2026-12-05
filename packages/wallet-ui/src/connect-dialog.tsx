import {
  ConnectDialog as WalletConnectDialog,
  type ConnectFailure,
  ConnectNote,
  type WalletOption,
  WalletIcon,
  connectFailureKind,
  errorText,
} from "@barqjs/arc-wallet";
import { Inline } from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import type { DetectedWallet, Wallet, WalletKind, WalletRegistry } from "@pact-toolbox/wallet";

import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  /** A pairing URI (WalletConnect's `onDisplayUri`), shown as a code to scan while its wallet connects. */
  readonly pairingUri?: string | null;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const DESCRIPTIONS: Readonly<Record<string, string>> = {
  playground: "Built into the playground",
  dev: "Local development keys",
  ecko: "Browser extension",
  chainweaver: "Desktop app",
  walletconnect: "Scan a code with your phone",
  magic: "Email or passkey",
};

const KINDS: Readonly<Record<WalletKind, string>> = {
  injected: "Browser extension",
  local: "Desktop app on this computer",
  remote: "Another device",
  embedded: "Built into this page",
};

const INSTALL_URLS: Readonly<Record<string, string>> = {
  ecko: "https://wallet.ecko.finance/",
  chainweaver: "https://github.com/kadena-io/chainweaver/releases",
};

/** A wallet's logo for a tile: the app's override, the wallet's own, or the one drawn for its name. */
export function walletIconOf(wallet: Wallet, branding: WalletUiBranding | undefined) {
  return branding?.walletIcons?.[wallet.id] ?? wallet.icon ?? <WalletBrandIcon id={wallet.id} />;
}

/** What Kadena wallets say when they refuse, as the kind of failure it is. */
function failureOf(error: unknown, networkId: string, fallback: string | undefined): ConnectFailure {
  const detail = errorText(error);
  const kind = connectFailureKind(error);
  if (kind === "network") {
    return {
      kind,
      detail:
        detail.toLowerCase() === "network invalid"
          ? `It is on another network than ${networkId}. Switch networks in the wallet.`
          : `${detail} This app uses ${networkId}.`,
      alternative: fallback,
    };
  }
  return kind === "failed" ? { kind, alternative: fallback } : { kind };
}

/**
 * The connect dialog over a `WalletRegistry`: the registry's wallets, the
 * one connected last time first, and a code to scan for a wallet that pairs
 * across devices.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedWallet[] | undefined>(undefined);
  let request = 0;

  createEffect(
    () => props.open,
    (open, before) => {
      // Looked for as it opens, not again whenever a prop changes while it is open.
      if (!open || before === true) return;
      const mine = ++request;
      setDetected(undefined);
      void props.registry.detect().then(
        (found) => {
          if (mine === request) setDetected(found);
        },
        () => {
          if (mine === request) setDetected([]);
        },
      );
    },
  );

  function wallets(): WalletOption[] | undefined {
    const active = props.registry.active?.id;
    const last = props.registry.lastWalletId;
    return detected()?.map(({ wallet, available }) => ({
      id: wallet.id,
      name: wallet.name,
      description: props.branding?.walletDescriptions?.[wallet.id] ?? DESCRIPTIONS[wallet.id] ?? KINDS[wallet.kind],
      icon: walletIconOf(wallet, props.branding),
      available,
      connected: wallet.id === active,
      recent: wallet.id === last,
      ...(wallet.kind === "injected" ? { tag: "Installed" } : {}),
      ...(INSTALL_URLS[wallet.id] === undefined ? {} : { installUrl: INSTALL_URLS[wallet.id] }),
    }));
  }

  function embedded(): string | undefined {
    return detected()?.find(({ wallet, available }) => available && wallet.kind === "embedded")?.wallet.id;
  }

  function heading(): string {
    if (props.branding?.title !== undefined) return props.branding.title;
    return props.branding?.appName === undefined ? "Connect a wallet" : `Connect to ${props.branding.appName}`;
  }

  return (
    <WalletConnectDialog
      open={props.open}
      onOpenChange={props.onOpenChange}
      heading={
        <Inline gap={2} align="center">
          <Show when={props.branding?.appIcon}>
            {(icon: () => string) => <WalletIcon name={props.branding?.appName ?? ""} icon={icon()} size="sm" />}
          </Show>
          {heading()}
        </Inline>
      }
      description={
        props.branding?.description ??
        (props.branding?.showNetwork === false
          ? "Choose a Kadena wallet to continue."
          : `Choose a Kadena wallet to continue on ${props.networkId}.`)
      }
      wallets={wallets()}
      connect={async (id) => {
        await props.registry.connect(id, props.networkId);
        props.onConnected?.(id);
      }}
      failure={(error, wallet) => failureOf(error, props.networkId, embedded() === wallet.id ? undefined : embedded())}
      pairing={props.pairingUri ? { uri: props.pairingUri } : undefined}
      footer={
        <ConnectNote href={props.branding?.learnMoreUrl}>
          {props.branding?.disclaimer ?? "Connecting shares your accounts. Nothing moves without your approval."}
        </ConnectNote>
      }
    />
  );
}
