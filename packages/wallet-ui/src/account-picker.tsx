import {
  Button,
  IconButton,
  Inline,
  List,
  ListItem,
  Popover,
  PopoverAnchor,
  PopoverContent,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { Show, createSignal, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { Account, WalletRegistry } from "@pact-toolbox/wallet";

import { ConnectDialog } from "./connect-dialog.tsx";
import { walletStyles } from "./styles.ts";

export interface AccountPickerProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  /** Optional formatted balance string for the active account (e.g. `"100 KDA"`). */
  readonly balance?: string;
  /** Optional WalletConnect pairing URI passed through to `ConnectDialog`. */
  readonly pairingUri?: string | null;
}

const short = (account: string): string =>
  account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

/**
 * Compact account switcher and wallet connect trigger over a `WalletRegistry`.
 * When disconnected, opens `ConnectDialog`; when connected, lists accounts for
 * switching, lets users copy addresses, switch wallets, or disconnect.
 */
export function AccountPicker(props: AccountPickerProps) {
  const [activeWallet, setActiveWallet] = createSignal(props.registry.active);
  const [accounts, setAccounts] = createSignal<readonly Account[]>(props.registry.accounts);
  const [selected, setSelected] = createSignal<Account | null>(props.registry.account);
  const [network, setNetwork] = createSignal(props.registry.network);
  const [menuOpen, setMenuOpen] = createSignal(false);
  const [connectOpen, setConnectOpen] = createSignal(false);
  const [copiedAddr, setCopiedAddr] = createSignal<string | null>(null);

  function sync(): void {
    setActiveWallet(props.registry.active);
    setAccounts(props.registry.accounts);
    setSelected(props.registry.account);
    setNetwork(props.registry.network);
  }

  onSettled(() => {
    sync();
    return props.registry.onChange(sync);
  });

  function choose(account: Account): void {
    props.registry.selectAccount(account);
    setMenuOpen(false);
  }

  function copyAddress(accountName: string): void {
    void navigator.clipboard?.writeText(accountName).catch(() => {});
    setCopiedAddr(accountName);
    setTimeout(() => {
      if (copiedAddr() === accountName) setCopiedAddr(null);
    }, 1500);
  }

  function switchWallet(): void {
    setMenuOpen(false);
    setConnectOpen(true);
  }

  async function disconnect(): Promise<void> {
    setMenuOpen(false);
    await props.registry.disconnect();
  }

  function label(): string {
    const current = selected();
    if (current === null) return activeWallet()?.name ?? "Connected";
    return current.label ?? short(current.accountName);
  }

  return (
    <>
      <Show
        when={activeWallet() !== null}
        fallback={
          <Button size="sm" variant="outline" onPress={() => setConnectOpen(true)}>
            <WalletIcon aria-hidden="true" />
            Connect wallet
          </Button>
        }
      >
        <Popover isOpen={menuOpen()} onOpenChange={setMenuOpen}>
          <PopoverAnchor>
            <Button
              size="sm"
              variant="outline"
              onPress={() => setMenuOpen(!menuOpen())}
            >
              <WalletIcon aria-hidden="true" />
              {props.balance ? `${label()} · ${props.balance}` : label()}
              <ChevronDown aria-hidden="true" />
            </Button>
          </PopoverAnchor>
          <PopoverContent
            placement="bottom end"
            class={walletStyles.popover}
            aria-label="Connected wallet accounts"
          >
            <Stack gap={2}>
              <Inline gap={1}>
                <Text as="span" size="xs" color="muted">
                  {`${activeWallet()?.name ?? "Wallet"} · ${network()?.networkId || props.networkId}`}
                </Text>
              </Inline>
              <Show
                when={accounts().length > 0}
                fallback={
                  <Text as="p" size="xs" color="muted">
                    No accounts reported by this wallet.
                  </Text>
                }
              >
                <List
                  aria-label="Accounts"
                  items={accounts()}
                  getKey={(a: Account) => `${a.networkId}:${a.contract}:${a.accountName}`}
                  getTextValue={(a: Account) => a.label ?? a.accountName}
                  selectionMode="none"
                  divided
                >
                  {(a: Account) => {
                    const isCurrent =
                      selected()?.accountName === a.accountName &&
                      selected()?.networkId === a.networkId &&
                      selected()?.contract === a.contract;
                    return (
                      <ListItem
                        size="sm"
                        media={
                          <StatusIcon
                            kind={isCurrent ? "success" : "skipped"}
                            label={isCurrent ? "active" : "inactive"}
                          />
                        }
                        title={
                          <Text as="span" size="sm" lines={1} title={a.accountName}>
                            {a.label ?? short(a.accountName)}
                          </Text>
                        }
                        description={
                          a.label !== undefined ? (
                            <Text as="span" size="xs" color="muted" lines={1} title={a.accountName}>
                              {short(a.accountName)}
                            </Text>
                          ) : undefined
                        }
                        actions={
                          <Inline gap={0.5}>
                            <IconButton
                              label={`Copy ${a.accountName}`}
                              size="xs"
                              variant="ghost"
                              onPress={() => copyAddress(a.accountName)}
                            >
                              {copiedAddr() === a.accountName ? <Check /> : <Copy />}
                            </IconButton>
                            <Show when={!isCurrent}>
                              <Button size="xs" variant="ghost" onPress={() => choose(a)}>
                                Use
                              </Button>
                            </Show>
                          </Inline>
                        }
                      />
                    );
                  }}
                </List>
              </Show>
              <Inline gap={1}>
                <Button size="xs" variant="ghost" onPress={switchWallet}>
                  <ArrowLeftRight aria-hidden="true" />
                  Switch wallet
                </Button>
                <Button size="xs" variant="ghost" onPress={() => void disconnect()}>
                  <LogOut aria-hidden="true" />
                  Disconnect
                </Button>
              </Inline>
            </Stack>
          </PopoverContent>
        </Popover>
      </Show>
      <ConnectDialog
        registry={props.registry}
        networkId={props.networkId}
        open={connectOpen()}
        onOpenChange={setConnectOpen}
        pairingUri={props.pairingUri}
      />
    </>
  );
}
