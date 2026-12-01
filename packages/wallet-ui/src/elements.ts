/**
 * Framework-agnostic entry point for `@pact-toolbox/wallet-ui`: bundles the
 * Shadow DOM mounters, Custom Elements (`<pact-dev-wallet>`,
 * `<pact-wallet-connect>`, `<pact-account-picker>`), and signing/unlock
 * dialogs so React, Next.js, Vue, Svelte, or plain HTML apps can use them
 * without configuring a Barq compiler.
 */
export type { AccountPickerProps } from "./account-picker.tsx";
export {
  approveExternalSigning,
  approveSigning,
  requestConnection,
  requestUnlock,
  type ConnectionApprovalRequest,
  type ExternalSigningRequest,
  type ExternalSigningResult,
} from "./approval.tsx";
export type { ConnectDialogProps } from "./connect-dialog.tsx";
export {
  type MountHandle,
  type ThemedWalletViewProps,
  mountAccountPicker,
  mountConnectDialog,
  mountDevWallet,
  registerWalletElements,
} from "./mount.tsx";
export {
  WALLET_THEME_PRESETS,
  buildWalletThemeCss,
  createWalletTheme,
  type WalletRadiusPreset,
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiBranding,
  type WalletUiTheme,
} from "./theme.ts";
export { FUND_AMOUNT, type WalletTransferRequest, type WalletViewProps } from "./wallet-view.tsx";
