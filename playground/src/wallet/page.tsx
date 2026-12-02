/**
 * Standalone entry for `wallet.html`: mounts the development wallet in a
 * shadow root with signing approval, inline unlock prompts, and the
 * `BroadcastChannel` / `postMessage` bridge so local dApps can connect to it.
 */
import { DevWallet } from "@pact-toolbox/dev-wallet";
import { attachDevWalletBridge } from "@pact-toolbox/wallet-dev";
import {
  approveExternalSigning,
  approveSigning,
  mountDevWallet,
  requestConnection,
  requestUnlock,
} from "@pact-toolbox/wallet-ui";

const host = document.getElementById("root") ?? undefined;
const wallet = new DevWallet();
wallet.onApproval(approveSigning);
wallet.onUnlockRequest((names) => requestUnlock(wallet, names));
const detachBridge = attachDevWalletBridge(wallet, {
  walletName: "Standalone Dev Wallet",
  onConnectRequest: (req) => requestConnection(req),
  onSignRequest: async (req) => (await approveExternalSigning(req)).approved,
});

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

let tornDown = false;
function cleanup(): void {
  if (tornDown) return;
  tornDown = true;
  detachBridge();
  unmount();
  wallet.destroy();
}

window.addEventListener("pagehide", cleanup, { once: true });
if (import.meta.hot) {
  import.meta.hot.dispose(cleanup);
}
