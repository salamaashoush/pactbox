import { AccountMenu, type WalletAddress, ConnectButton as WalletConnectButton } from "@barqjs/arc-wallet";
import { Show, createSignal, onSettled } from "@barqjs/core";
import type { Account, Wallet, WalletRegistry } from "@pact-toolbox/wallet";

import { ConnectDialog, walletIconOf } from "./connect-dialog.tsx";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";

export interface ConnectButtonProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  /** The active account's KDA balance as a decimal's text (`"1000.5"`). */
  readonly balance?: string;
  /** Under the balance: one chain's share, how many chains it is across. */
  readonly balanceDetail?: string;
  /** A pairing URI (WalletConnect's `onDisplayUri`), passed to the connect dialog. */
  readonly pairingUri?: string | null;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const keyOf = (account: Account): string => `${account.networkId}|${account.contract}|${account.accountName}`;

/**
 * The wallet button over a `WalletRegistry`: Connect wallet while nothing is
 * connected, and once a wallet is, its account with the KDA balance, its
 * public key, the wallet's other accounts, Switch wallet and Disconnect.
 */
export function ConnectButton(props: ConnectButtonProps) {
  const [wallet, setWallet] = createSignal<Wallet | null>(props.registry.active);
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

  function shown(account: Account) {
    return { id: keyOf(account), name: account.label ?? account.accountName, address: account.accountName };
  }

  // A `k:` or `q:` account is its key already; any other is guarded by keys worth showing.
  function keys(): WalletAddress[] {
    const account = selected();
    if (account === null) return [];
    const own = new Set(account.keys?.filter((k) => k.account === account.accountName).map((k) => k.publicKey));
    return account.publicKeys
      .filter((key) => account.accountName !== `k:${key}` && !own.has(key))
      .map((key, index) => ({ id: key, label: index === 0 ? "Public key" : `Public key ${String(index + 1)}`, address: key }));
  }

  function selectAccount(id: string): void {
    const account = accounts().find((one) => keyOf(one) === id);
    if (account !== undefined) props.registry.selectAccount(account);
  }

  return (
    <>
      <Show
        when={wallet()}
        fallback={
          <WalletConnectButton onPress={() => setConnectOpen(true)}>{props.branding?.connectLabel}</WalletConnectButton>
        }
      >
        {(active: () => Wallet) => (
          <AccountMenu
            account={
              selected() === null
                ? { id: active().id, name: active().name }
                : shown(selected() as Account)
            }
            wallet={{ name: active().name, icon: walletIconOf(active(), props.branding) }}
            network={network()?.networkId || props.networkId}
            expectedNetwork={props.networkId}
            balances={[
              {
                id: "kda",
                label: "KDA",
                value: props.balance,
                ...(props.balanceDetail === undefined ? {} : { detail: props.balanceDetail }),
              },
            ]}
            addresses={keys()}
            accounts={accounts().map(shown)}
            onSelectAccount={selectAccount}
            onSwitchWallet={() => setConnectOpen(true)}
            onDisconnect={() => void props.registry.disconnect()}
            showBalance={props.branding?.showBalance !== false}
          />
        )}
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
