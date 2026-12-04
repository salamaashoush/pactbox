import {
  type ButtonVariant,
  Badge,
  Button,
  DescriptionList,
  HashDisplay,
  List,
  ListItem,
  PersonAvatar,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Stack,
  Text,
} from "@barqjs/arc";
import { Show, createSignal, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { Account } from "@pact-toolbox/wallet";

import { ConnectDialog } from "./connect-dialog.tsx";
import type { AccountPickerProps } from "./types.ts";

const short = (account: string): string =>
  account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

const TRIGGER_VARIANTS: Readonly<Record<string, ButtonVariant>> = {
  pill: "default",
  rounded: "outline",
  minimal: "ghost",
};

/**
 * The account button over a `WalletRegistry`: it opens the `ConnectDialog`
 * while nothing is connected, and a popover with the account, its balance,
 * the wallet's other accounts, Switch wallet and Disconnect once something is.
 */
export function AccountPicker(props: AccountPickerProps) {
  const [activeWallet, setActiveWallet] = createSignal(props.registry.active);
  const [accounts, setAccounts] = createSignal<readonly Account[]>(props.registry.accounts);
  const [selected, setSelected] = createSignal<Account | null>(props.registry.account);
  const [network, setNetwork] = createSignal(props.registry.network);
  const [menuOpen, setMenuOpen] = createSignal(false);
  const [internalConnectOpen, setInternalConnectOpen] = createSignal(false);

  function connectOpen(): boolean {
    return props.connectOpen ?? internalConnectOpen();
  }

  function setConnectOpen(next: boolean): void {
    setInternalConnectOpen(next);
    props.onConnectOpenChange?.(next);
  }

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

  const keyOf = (a: Account): string => `${a.networkId}|${a.contract}|${a.accountName}`;

  function choose(key: string): void {
    const account = accounts().find((a) => keyOf(a) === key);
    if (account === undefined) return;
    props.registry.selectAccount(account);
    setMenuOpen(false);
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

  function variant(): ButtonVariant {
    return TRIGGER_VARIANTS[props.branding?.triggerVariant ?? "pill"] ?? "default";
  }

  return (
    <>
      <Show
        when={activeWallet() !== null}
        fallback={
          <Button variant={variant()} onPress={() => setConnectOpen(true)}>
            <WalletIcon aria-hidden="true" />
            {props.branding?.connectLabel ?? "Connect wallet"}
          </Button>
        }
      >
        <Popover isOpen={menuOpen()} onOpenChange={setMenuOpen}>
          <PopoverTrigger>
            <Button variant={variant()}>
              <Show when={props.branding?.showBalance !== false && props.balance}>
                {(bal) => <span>{bal()}</span>}
              </Show>
              <Show when={props.branding?.showAvatar !== false}>
                <PersonAvatar person={{ name: label() }} size="sm" />
              </Show>
              {label()}
              <ChevronDown aria-hidden="true" />
            </Button>
          </PopoverTrigger>
          <PopoverContent placement="bottom end" aria-label="Connected wallet accounts">
            <Stack gap={3}>
              <DescriptionList
                density="compact"
                layout="stacked"
                items={[
                  {
                    id: "account",
                    term: "Account",
                    details: (
                      <Show when={selected()} fallback={activeWallet()?.name ?? "Connected"}>
                        {(acct) => <HashDisplay value={acct().accountName} chars={8} copyLabel="Copy address" />}
                      </Show>
                    ),
                  },
                  {
                    id: "network",
                    term: "Network",
                    details: <Badge variant="secondary">{network()?.networkId || props.networkId}</Badge>,
                  },
                  ...(props.balance !== undefined
                    ? [{ id: "balance", term: "Balance", details: <Text numeric>{props.balance}</Text> }]
                    : []),
                ]}
              />

              <Show when={accounts().length > 1}>
                <List
                  aria-label={`${activeWallet()?.name ?? "Wallet"} accounts`}
                  items={accounts()}
                  getKey={keyOf}
                  getTextValue={(a) => a.label ?? a.accountName}
                  selectionMode="single"
                  selectionBehavior="replace"
                  virtual={{ rowHeight: 44, height: "12rem" }}
                  disallowEmptySelection
                  selectedKeys={selected() === null ? [] : [keyOf(selected()!)]}
                  onSelectionChange={(keys) => {
                    if (keys === "all") return;
                    const [key] = keys;
                    if (key !== undefined) choose(String(key));
                  }}
                >
                  {(a) => (
                    <ListItem
                      size="xs"
                      title={a.label ?? short(a.accountName)}
                      description={<Text as="span" size="xs" color="muted" mono>{short(a.accountName)}</Text>}
                      media={<PersonAvatar person={{ name: a.label ?? a.accountName }} size="sm" />}
                      mediaVariant="image"
                    />
                  )}
                </List>
              </Show>

              <Stack gap={1}>
                <Button variant="outline" size="sm" onPress={switchWallet}>
                  <ArrowLeftRight aria-hidden="true" />
                  Switch wallet
                </Button>
                <Button variant="ghost" size="sm" onPress={() => void disconnect()}>
                  <LogOut aria-hidden="true" />
                  Disconnect
                </Button>
              </Stack>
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
        branding={props.branding}
        theme={props.theme}
      />
    </>
  );
}
