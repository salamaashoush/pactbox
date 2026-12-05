import {
  AccountAvatar,
  AccountCard,
  Badge,
  Button,
  type ContextOption,
  ContextPicker,
  FormattedNumber,
  InlineAlert,
} from "@barqjs/arc";
import { Show, createSignal, onSettled } from "@barqjs/core";
import { ArrowLeftRight } from "@barqjs/lucide/icons/arrow-left-right";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { Account } from "@pact-toolbox/wallet";

import { ConnectDialog } from "./connect-dialog.tsx";
import type { AccountPickerProps } from "./types.ts";

const keyOf = (account: Account): string => `${account.networkId}|${account.contract}|${account.accountName}`;

const short = (account: string): string =>
  account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

/**
 * The account button over a `WalletRegistry`: Connect wallet while nothing
 * is connected, and once something is, the account with its balance, the
 * wallet's other accounts, Switch wallet and Disconnect.
 */
export function AccountPicker(props: AccountPickerProps) {
  const [wallet, setWallet] = createSignal(props.registry.active);
  const [accounts, setAccounts] = createSignal<readonly Account[]>(props.registry.accounts);
  const [selected, setSelected] = createSignal<Account | null>(props.registry.account);
  const [network, setNetwork] = createSignal(props.registry.network);
  const [ownOpen, setOwnOpen] = createSignal(false);

  function sync(): void {
    setWallet(props.registry.active);
    setAccounts(props.registry.accounts);
    setSelected(props.registry.account);
    setNetwork(props.registry.network);
  }
  onSettled(() => {
    sync();
    return props.registry.onChange(sync);
  });

  const connectOpen = (): boolean => props.connectOpen ?? ownOpen();
  function setConnectOpen(open: boolean): void {
    setOwnOpen(open);
    props.onConnectOpenChange?.(open);
  }

  const name = (account: Account): string => account.label ?? short(account.accountName);
  const balance = (): string | undefined => (props.branding?.showBalance === false ? undefined : props.balance);
  const walletNetwork = (): string | undefined => network()?.networkId || undefined;
  const mismatch = (): boolean => walletNetwork() !== undefined && walletNetwork() !== props.networkId;

  function options(): ContextOption[] {
    return accounts().map((account) => ({
      id: keyOf(account),
      label: name(account),
      description: short(account.accountName),
      icon: <AccountAvatar seed={account.accountName} size="sm" />,
      keywords: [account.accountName],
    }));
  }

  function choose(id: string): void {
    if (id === "switch") {
      setConnectOpen(true);
      return;
    }
    if (id === "disconnect") {
      void props.registry.disconnect();
      return;
    }
    const account = accounts().find((one) => keyOf(one) === id);
    if (account !== undefined) props.registry.selectAccount(account);
  }

  return (
    <>
      <Show
        when={wallet() !== null}
        fallback={
          <Button onPress={() => setConnectOpen(true)}>
            <WalletIcon aria-hidden="true" />
            {props.branding?.connectLabel ?? "Connect wallet"}
          </Button>
        }
      >
        <ContextPicker
          label={`${wallet()?.name ?? "Wallet"} account`}
          value={selected() === null ? undefined : keyOf(selected() as Account)}
          groups={[
            { id: "accounts", label: "Accounts", options: options() },
            {
              id: "wallet",
              label: wallet()?.name ?? "Wallet",
              options: [
                { id: "switch", label: "Switch wallet", icon: <ArrowLeftRight /> },
                { id: "disconnect", label: "Disconnect", icon: <LogOut /> },
              ],
            },
          ]}
          trigger={{
            label: selected() === null ? (wallet()?.name ?? "Connected") : name(selected() as Account),
            icon: <AccountAvatar seed={selected()?.accountName ?? wallet()?.id ?? ""} size="sm" />,
            meta:
              balance() === undefined ? undefined : (
                <>
                  <FormattedNumber value={balance() ?? "0"} options={{ notation: "compact", maximumFractionDigits: 2 }} />
                  {" KDA"}
                </>
              ),
          }}
          onSelect={choose}
          header={
            <AccountCard
              name={selected() === null ? (wallet()?.name ?? "Connected") : name(selected() as Account)}
              address={selected()?.accountName}
              status={<Badge variant={mismatch() ? "destructive" : "secondary"}>{walletNetwork() ?? props.networkId}</Badge>}
              balance={balance()}
              unit="KDA"
            >
              <Show when={mismatch()}>
                <InlineAlert tone="warning" title="Another network">
                  {`${wallet()?.name ?? "The wallet"} is on ${walletNetwork() ?? ""}; this app signs on ${props.networkId}. Switch networks in the wallet.`}
                </InlineAlert>
              </Show>
            </AccountCard>
          }
        />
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
