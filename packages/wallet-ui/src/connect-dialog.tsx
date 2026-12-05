import {
  CopyButton,
  HashDisplay,
  Inline,
  Link,
  type ProviderFailure,
  type ProviderOption,
  ProviderPicker,
  Stack,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import type { DetectedWallet, WalletKind } from "@pact-toolbox/wallet";

import type { ConnectDialogProps } from "./types.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

const DESCRIPTIONS: Readonly<Record<string, string>> = {
  playground: "Built-in Playground signer",
  dev: "Local development signer",
  ecko: "Browser extension wallet",
  chainweaver: "Kadena desktop wallet",
  walletconnect: "Scan a QR code with a mobile wallet",
  magic: "Email and SpireKey login",
};

const KINDS: Readonly<Record<WalletKind, string>> = {
  injected: "Browser extension",
  local: "Local desktop app",
  remote: "Remote wallet",
  embedded: "Built-in local signer",
};

const INSTALL_URLS: Readonly<Record<string, string>> = {
  ecko: "https://wallet.ecko.finance/",
  chainweaver: "https://github.com/kadena-io/chainweaver/releases",
};

function messageOf(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error);
  return raw.replace(/^(?:[A-Za-z]*Error:\s*)+/, "").trim() || "Connection failed.";
}

/** What Kadena wallets say when they refuse, in words a reader can act on. */
function failureOf(error: unknown, provider: ProviderOption, networkId: string, fallback?: string): ProviderFailure {
  const detail = messageOf(error);
  const name = provider.name;
  const alternative = fallback !== undefined && fallback !== provider.id ? { alternative: fallback } : {};
  if (/network/i.test(detail)) {
    return {
      title: `Wrong network in ${name}`,
      detail:
        detail.toLowerCase() === "network invalid"
          ? `${name} is on another network than ${networkId}. Switch networks inside ${name} and try again.`
          : detail,
      ...alternative,
    };
  }
  if (/reject|declin|cancel|denied/i.test(detail)) {
    return { title: "Connection cancelled", detail: `${name} rejected the request.`, tone: "warning" };
  }
  if (/lock|unlock|password/i.test(detail)) {
    return { title: `${name} is locked`, detail: `Unlock ${name} and try again.` };
  }
  return { title: `Could not connect to ${name}`, detail, ...alternative };
}

function safeHttpUrl(raw: string | undefined): string | undefined {
  if (raw === undefined) return undefined;
  try {
    const url = new URL(raw);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The connect dialog over a `WalletRegistry`: the registry's wallets as
 * providers, with Kadena's install links, descriptions and failure words.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedWallet[] | undefined>(undefined);
  const [pairingClosed, setPairingClosed] = createSignal<string | null | undefined>(undefined);
  let request = 0;

  createEffect(
    () => props.open,
    (open) => {
      if (!open) return;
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

  function providers(): ProviderOption[] | undefined {
    const active = props.registry.active?.id;
    return detected()?.map(({ wallet, available }) => {
      const icon = props.branding?.walletIcons?.[wallet.id] ?? wallet.icon;
      return {
        id: wallet.id,
        name: wallet.name,
        description: props.branding?.walletDescriptions?.[wallet.id] ?? DESCRIPTIONS[wallet.id] ?? KINDS[wallet.kind],
        icon: icon === undefined ? <WalletBrandIcon id={wallet.id} /> : <img src={icon} alt="" />,
        available,
        readyLabel: wallet.kind === "injected" ? "Installed" : "Ready",
        connected: wallet.id === active,
        ...(INSTALL_URLS[wallet.id] === undefined ? {} : { installUrl: INSTALL_URLS[wallet.id] }),
      };
    });
  }

  function embedded(): string | undefined {
    return detected()?.find(({ wallet, available }) => available && wallet.kind === "embedded")?.wallet.id;
  }

  function heading(): string {
    if (props.branding?.title !== undefined) return props.branding.title;
    return props.branding?.appName === undefined ? "Connect a wallet" : `Connect to ${props.branding.appName}`;
  }

  function pairing(): string | undefined {
    const uri = props.pairingUri ?? undefined;
    return uri === undefined || uri === pairingClosed() ? undefined : uri;
  }

  function pairingView() {
    const uri = pairing();
    if (uri === undefined) return undefined;
    return (
      <Stack gap={1}>
        <Text as="span" size="xs" color="muted">
          WalletConnect pairing
        </Text>
        <Inline gap={1} align="center">
          <HashDisplay value={uri} chars={14} copyable={false} />
          <CopyButton value={uri} label="Copy pairing URI" />
        </Inline>
      </Stack>
    );
  }

  return (
    <ProviderPicker
      open={props.open}
      onOpenChange={props.onOpenChange}
      heading={heading()}
      description={
        props.branding?.description ??
        (props.branding?.showNetwork === false
          ? "Choose a wallet to sign Kadena transactions."
          : `Choose a wallet to sign Kadena transactions on ${props.networkId}.`)
      }
      providers={providers()}
      connect={async (id) => {
        await props.registry.connect(id, props.networkId);
        props.onConnected?.(id);
      }}
      failure={(error, provider) => failureOf(error, provider, props.networkId, embedded())}
      detail={pairingView()}
      onBack={() => setPairingClosed(props.pairingUri)}
      footer={
        <Inline gap={1.5} align="center">
          <ShieldCheck size={14} aria-hidden="true" />
          <Text as="span" size="xs" color="muted">
            {props.branding?.disclaimer ?? "Signatures are verified locally in Rust"}
          </Text>
          <Show when={safeHttpUrl(props.branding?.learnMoreUrl)}>
            {(url: () => string) => <Link href={url()}>Learn more</Link>}
          </Show>
        </Inline>
      }
    />
  );
}
