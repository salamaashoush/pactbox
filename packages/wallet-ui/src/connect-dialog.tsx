import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Inline,
  InlineAlert,
  List,
  ListItem,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { DetectedWallet, WalletKind, WalletRegistry } from "@pact-toolbox/wallet";

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
}

const KIND_LABELS: Record<WalletKind, string> = {
  injected: "Browser extension",
  local: "Local app",
  remote: "Remote wallet",
  embedded: "Development wallet",
};

/**
 * Wallet connect dialog over a `WalletRegistry`: detects available adapters,
 * shows their availability, connects on `networkId`, and reports wallet errors.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedWallet[]>([]);
  const [detecting, setDetecting] = createSignal(false);
  const [connecting, setConnecting] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  let detectReqId = 0;

  createEffect(
    () => props.open,
    (isOpen) => {
      if (!isOpen) return;
      const reqId = ++detectReqId;
      setError(null);
      setDetecting(true);
      void props.registry
        .detect()
        .then((list) => {
          if (reqId !== detectReqId) return;
          setDetected(list);
        })
        .catch((err: unknown) => {
          if (reqId !== detectReqId) return;
          setError(String(err).replace(/^Error: /, ""));
        })
        .finally(() => {
          if (reqId === detectReqId) setDetecting(false);
        });
    },
  );

  async function choose(item: DetectedWallet): Promise<void> {
    if (!item.available || connecting() !== null) return;
    setError(null);
    setConnecting(item.wallet.id);
    try {
      await props.registry.connect(item.wallet.id, props.networkId);
      props.onConnected?.(item.wallet.id);
      props.onOpenChange(false);
    } catch (err) {
      setError(String(err).replace(/^Error: /, ""));
    } finally {
      setConnecting(null);
    }
  }

  return (
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent aria-label="Connect wallet">
        <DialogHeader>
          <DialogTitle>Connect wallet</DialogTitle>
          <DialogDescription>
            {`Choose a wallet for ${props.networkId}.`}
          </DialogDescription>
        </DialogHeader>
        <Stack gap={2}>
          <Show when={error()}>
            {(message) => <InlineAlert tone="danger">{message()}</InlineAlert>}
          </Show>
          <Show
            when={!detecting()}
            fallback={
              <Text as="p" size="sm" color="muted">
                Detecting wallets…
              </Text>
            }
          >
            <Show
              when={detected().length > 0}
              fallback={
                <Text as="p" size="sm" color="muted">
                  No wallets registered.
                </Text>
              }
            >
            <List
              aria-label="Available wallets"
              items={detected()}
              getKey={(item: DetectedWallet) => item.wallet.id}
              getTextValue={(item: DetectedWallet) => item.wallet.name}
              selectionMode="none"
              divided
            >
              {(item: DetectedWallet) => (
                <ListItem
                  size="sm"
                  media={
                    <StatusIcon
                      kind={item.available ? "success" : "skipped"}
                      label={item.available ? "available" : "not detected"}
                    />
                  }
                  title={
                    <Inline gap={1} wrap={false}>
                      <WalletIcon aria-hidden="true" />
                      <Text as="span" size="sm" lines={1}>
                        {item.wallet.name}
                      </Text>
                    </Inline>
                  }
                  description={
                    <Text as="span" size="xs" color="muted">
                      {item.available
                        ? KIND_LABELS[item.wallet.kind]
                        : `${KIND_LABELS[item.wallet.kind]} · not detected`}
                    </Text>
                  }
                  actions={
                    <Button
                      size="xs"
                      variant={item.available ? "primary" : "ghost"}
                      isDisabled={!item.available || connecting() !== null}
                      onPress={() => void choose(item)}
                    >
                      {connecting() === item.wallet.id ? "Connecting…" : "Connect"}
                    </Button>
                  }
                />
              )}
            </List>
            </Show>
          </Show>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
