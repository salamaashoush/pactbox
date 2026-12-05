import type { WalletRegistry } from "@pact-toolbox/wallet";

import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";

/**
 * What `mountAccountPicker`, `mountConnectDialog` and `mountDevWallet`
 * return: call it to unmount, or `update(partial)` to change props without
 * tearing down the shadow root or closing open overlays.
 */
export type MountHandle<P> = (() => void) & {
  update(next: Partial<P>): void;
};

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  /** A pairing URI (WalletConnect's `onDisplayUri`), shown as a code to scan and copy. */
  readonly pairingUri?: string | null;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export interface AccountPickerProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  /** The active account's KDA balance as a decimal's text (`"1000.5"`), shown short with the exact value on hover. */
  readonly balance?: string;
  /** Optional WalletConnect pairing URI passed through to `ConnectDialog`. */
  readonly pairingUri?: string | null;
  /** Optional controlled open state for the embedded `ConnectDialog`. */
  readonly connectOpen?: boolean;
  /** Called whenever the embedded `ConnectDialog` opens or closes. */
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}
