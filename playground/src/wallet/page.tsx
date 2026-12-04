/**
 * Standalone entry for `wallet.html`: mounts the development wallet in a
 * shadow root with signing approval and inline unlock prompts.
 */
import { DevWallet } from "@pact-toolbox/dev-wallet";
import { approveSigning, mountDevWallet, requestUnlock } from "@pact-toolbox/wallet-ui/dev";

const host = document.getElementById("root") ?? undefined;
const wallet = new DevWallet();
wallet.onApproval(approveSigning);
wallet.onUnlockRequest((names) => requestUnlock(wallet, names));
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
  unmount();
  wallet.destroy();
}

window.addEventListener("pagehide", cleanup, { once: true });
if (import.meta.hot) {
  import.meta.hot.dispose(cleanup);
}
