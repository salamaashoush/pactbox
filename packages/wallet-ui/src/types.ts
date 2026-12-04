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
  /** Optional pairing URI (e.g. from WalletConnect `onDisplayUri`) shown for scanning/copying. */
  readonly pairingUri?: string | null;
  /** Optional branding, copy, and per-wallet icon/description overrides. */
  readonly branding?: WalletUiBranding;
  /** Optional theme preset or custom token overrides (applied by `mountConnectDialog`). */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export interface AccountPickerProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  /** Optional formatted balance string for the active account (e.g. `"1,000.00 KDA"`). */
  readonly balance?: string;
  /** Optional WalletConnect pairing URI passed through to `ConnectDialog`. */
  readonly pairingUri?: string | null;
  /** Optional controlled open state for the embedded `ConnectDialog`. */
  readonly connectOpen?: boolean;
  /** Called whenever the embedded `ConnectDialog` opens or closes. */
  readonly onConnectOpenChange?: (open: boolean) => void;
  /** Optional branding, copy, trigger style, and per-wallet overrides. */
  readonly branding?: WalletUiBranding;
  /** Optional theme preset or custom token overrides (applied by `mountAccountPicker`). */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}
