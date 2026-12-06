import type { DevWallet } from "@pact-toolbox/dev-wallet";
import type { Account } from "@pact-toolbox/wallet";

/**
 * Projects a `DevWallet`'s currently held keys into standard `@pact-toolbox/wallet`
 * `Account` entries for `networkId`, enforcing `devWallet.isNetworkAllowed` and
 * ordering user keys ahead of named dev accounts ahead of generic `sender00..09`.
 */
export function accountsForDevWallet(devWallet: DevWallet, networkId: string): readonly Account[] {
  if (!devWallet.isNetworkAllowed(networkId)) {
    return [];
  }
  const isLocal = networkId === devWallet.localNetwork;
  const devByPub = new Map(devWallet.devAccounts.map((a) => [a.public, a]));
  const keys = devWallet.held.filter(
    (k) => !k.dev || (isLocal && (devByPub.size === 0 || devByPub.has(k.public))),
  );
  const sorted = [...keys].sort((a, b) => {
    const rank = (k: typeof a) => (!k.dev ? 0 : !k.name.startsWith("sender") ? 1 : 2);
    return rank(a) - rank(b);
  });
  return sorted.map((k) => ({
    accountName: (k.dev ? devByPub.get(k.public)?.account : undefined) ?? k.account,
    label: k.name,
    networkId,
    contract: "coin",
    keyset: { keys: [k.keysetKey], pred: "keys-all" },
    existsOnChains: [],
    publicKeys: [k.public],
    keys: [{ publicKey: k.public, scheme: k.scheme, keysetKey: k.keysetKey, account: k.account }],
  }));
}

/** Moves `activeHint` (matched by label or accountName) to index 0 without adding new accounts. */
export function prioritizeAccount(
  accounts: readonly Account[],
  activeHint: string | undefined,
): readonly Account[] {
  if (!activeHint || accounts.length <= 1) return accounts;
  const idx = accounts.findIndex((a) => a.label === activeHint || a.accountName === activeHint);
  if (idx <= 0) return accounts;
  return [accounts[idx]!, ...accounts.slice(0, idx), ...accounts.slice(idx + 1)];
}
