import { type IslandHandle, defineIsland, mountIsland } from "@barqjs/arc";

import { ConnectButton, type ConnectButtonProps } from "./connect-button.tsx";
import { ConnectDialog, type ConnectDialogProps } from "./connect-dialog.tsx";
import { walletIsland } from "./island.ts";

/**
 * What a mounter returns: call it to unmount, or `update(partial)` to change
 * props without tearing down the shadow root or closing open overlays.
 */
export type MountHandle<P> = IslandHandle<P>;

const dialog = (p: () => ConnectDialogProps) => (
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

const button = (p: () => ConnectButtonProps) => (
  <ConnectButton
    registry={p().registry}
    networkId={p().networkId}
    balance={p().balance}
    balanceDetail={p().balanceDetail}
    pairingUri={p().pairingUri}
    connectOpen={p().connectOpen}
    onConnectOpenChange={p().onConnectOpenChange}
    branding={p().branding}
    theme={p().theme}
  />
);

/** Mounts the connect dialog in an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountIsland(container, props, dialog, walletIsland<ConnectDialogProps>());
}

/** Mounts the wallet button, its account menu and its connect dialog in an isolated shadow root. */
export function mountConnectButton(
  container: HTMLElement | undefined,
  props: ConnectButtonProps,
): MountHandle<ConnectButtonProps> {
  return mountIsland(container, props, button, walletIsland<ConnectButtonProps>());
}

/**
 * Registers `<pact-connect-button>` and `<pact-connect-dialog>`, which take
 * their props through the `props` property, for pages of any framework.
 */
export function registerWalletElements(): void {
  defineIsland("pact-connect-button", button, walletIsland<ConnectButtonProps>());
  defineIsland("pact-connect-dialog", dialog, walletIsland<ConnectDialogProps>());
}
