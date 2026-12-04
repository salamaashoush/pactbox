import { defineWalletElement, mountInShadow } from "./shadow.tsx";
import type { WalletThemePresetName, WalletUiTheme } from "./theme.ts";
import type { MountHandle } from "./types.ts";
import { WalletView, type WalletViewProps } from "./wallet-view.tsx";

export type ThemedWalletViewProps = WalletViewProps & {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
};

/**
 * Mounts the development wallet panel into `container`'s shadow root (or a
 * newly appended host element on `document.body` when omitted).
 */
export function mountDevWallet(
  container: HTMLElement | undefined,
  props: ThemedWalletViewProps,
): MountHandle<ThemedWalletViewProps> {
  return mountInShadow(container, props, (p) => (
    <WalletView
      wallet={p().wallet}
      accounts={p().accounts}
      chains={p().chains}
      chain={p().chain}
      activeAccount={p().activeAccount}
      onSelectAccount={p().onSelectAccount}
      networkLabel={p().networkLabel}
      balances={p().balances}
      total={p().total}
      fund={p().fund}
      transfer={p().transfer}
      version={p().version}
    />
  ));
}

/** Registers `<pact-dev-wallet>`, which takes its props through the `props` property. */
export function registerDevWalletElement(): void {
  defineWalletElement<ThemedWalletViewProps>("pact-dev-wallet", mountDevWallet);
}
