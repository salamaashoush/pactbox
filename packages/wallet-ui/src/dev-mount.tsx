import { defineIsland, mountIsland } from "@barqjs/arc";

import { walletIsland } from "./island.ts";
import type { WalletThemePresetName, WalletUiTheme } from "./theme.ts";
import type { MountHandle } from "./mount.tsx";
import { WalletView, type WalletViewProps } from "./wallet-view.tsx";

export type ThemedWalletViewProps = WalletViewProps & {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
};

const view = (p: () => ThemedWalletViewProps) => (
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
    fundOpen={p().fundOpen}
    fundAccount={p().fundAccount}
    onFundOpenChange={p().onFundOpenChange}
    explorer={p().explorer}
    transfer={p().transfer}
    version={p().version}
  />
);

/** Mounts the development wallet panel in a shadow root of `container`, or of a new element on `<body>`. */
export function mountDevWallet(
  container: HTMLElement | undefined,
  props: ThemedWalletViewProps,
): MountHandle<ThemedWalletViewProps> {
  return mountIsland(container, props, view, walletIsland<ThemedWalletViewProps>());
}

/** Registers `<pact-dev-wallet>`, which takes its props through the `props` property. */
export function registerDevWalletElement(): void {
  defineIsland("pact-dev-wallet", view, walletIsland<ThemedWalletViewProps>());
}
