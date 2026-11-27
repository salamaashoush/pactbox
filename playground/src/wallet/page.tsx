import { DevWallet } from "@pact-toolbox/dev-wallet";
import { mountDevWallet } from "@pact-toolbox/wallet-ui";

/**
 * The development wallet on a page of its own, mounted in a shadow root as
 * an application of any framework would mount it: its sealed keys, the
 * networks it may sign for, and what it signed.
 */
const host = document.getElementById("wallet");
if (host === null) throw new Error("no #wallet in wallet.html");
const wallet = new DevWallet();
mountDevWallet(host, {
  wallet,
  accounts: [],
  chains: [],
  chain: 0,
  balances: () => Promise.resolve(new Map()),
  total: () => Promise.resolve(null),
  version: 0,
});
