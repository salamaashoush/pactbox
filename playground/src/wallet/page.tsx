/**
 * Standalone entry for `wallet.html`: mounts the development wallet in a
 * shadow root with signing approval, inline unlock prompts, and the
 * `BroadcastChannel` / `postMessage` bridge so local dApps can connect to it.
 */
import { DevWallet } from "@pact-toolbox/dev-wallet";
import { attachDevWalletBridge } from "@pact-toolbox/wallet-dev";
import { approveSigning, mountDevWallet, requestUnlock } from "@pact-toolbox/wallet-ui";

const host = document.getElementById("root") ?? undefined;
const wallet = new DevWallet();
wallet.onApproval(approveSigning);
wallet.onUnlockRequest((names) => requestUnlock(wallet, names));
const detachBridge = attachDevWalletBridge(wallet, { walletName: "Standalone Dev Wallet" });

const unmount = mountDevWallet(host, {
  wallet,
  accounts: [],
  chains: [0],
  chain: 0,
  networkLabel: "Standalone",
  balances: () => Promise.resolve(new Map()),
  total: () => Promise.resolve(null),
  version: 0,
});

window.addEventListener("beforeunload", () => {
  detachBridge();
  unmount();
  wallet.destroy();
});
