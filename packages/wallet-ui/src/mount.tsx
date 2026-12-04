import { AccountPicker } from "./account-picker.tsx";
import { ConnectDialog } from "./connect-dialog.tsx";
import { defineWalletElement, mountInShadow } from "./shadow.tsx";
import type { AccountPickerProps, ConnectDialogProps, MountHandle } from "./types.ts";

/** Mounts the wallet connect dialog in an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountInShadow(container, props, (p) => (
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
  ));
}

/** Mounts the account picker button and popover in an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps> {
  return mountInShadow(container, props, (p) => (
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
  ));
}

/**
 * Registers `<pact-wallet-connect>` and `<pact-account-picker>`, which take
 * their props through the `props` property, for pages of any framework.
 */
export function registerWalletElements(): void {
  defineWalletElement<ConnectDialogProps>("pact-wallet-connect", mountConnectDialog);
  defineWalletElement<AccountPickerProps>("pact-account-picker", mountAccountPicker);
}
