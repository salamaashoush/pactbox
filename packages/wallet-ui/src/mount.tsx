import { defineIsland, mountIsland } from "@barqjs/arc";

import { AccountPicker } from "./account-picker.tsx";
import { ConnectDialog } from "./connect-dialog.tsx";
import { walletIsland } from "./island.ts";
import type { AccountPickerProps, ConnectDialogProps, MountHandle } from "./types.ts";

const connect = (p: () => ConnectDialogProps) => (
  <ConnectDialog
    registry={p().registry}
    networkId={p().networkId}
    open={p().open}
    onOpenChange={p().onOpenChange}
    onConnected={p().onConnected}
    pairingUri={p().pairingUri}
    branding={p().branding}
    theme={p().theme}
  />
);

const picker = (p: () => AccountPickerProps) => (
  <AccountPicker
    registry={p().registry}
    networkId={p().networkId}
    balance={p().balance}
    pairingUri={p().pairingUri}
    connectOpen={p().connectOpen}
    onConnectOpenChange={p().onConnectOpenChange}
    branding={p().branding}
    theme={p().theme}
  />
);

/** Mounts the wallet connect dialog in an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountIsland(container, props, connect, walletIsland<ConnectDialogProps>());
}

/** Mounts the account button and its picker in an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps> {
  return mountIsland(container, props, picker, walletIsland<AccountPickerProps>());
}

/**
 * Registers `<pact-wallet-connect>` and `<pact-account-picker>`, which take
 * their props through the `props` property, for pages of any framework.
 */
export function registerWalletElements(): void {
  defineIsland("pact-wallet-connect", connect, walletIsland<ConnectDialogProps>());
  defineIsland("pact-account-picker", picker, walletIsland<AccountPickerProps>());
}
