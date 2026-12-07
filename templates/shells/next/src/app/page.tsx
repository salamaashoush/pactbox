"use client";

import { PactProvider } from "@pact-toolbox/react";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { AppView } from "../dapp/AppView.js";

const wallets = [eckoWallet(), chainweaverWallet()];

export default function Page() {
  return (
    <PactProvider
      network={network}
      wallets={wallets}
      chains={chains}
      chainId={String(chains[0] ?? 0)}
      registryOptions={{ storageKey: "pact-app:{{name}}:wallet" }}
      branding={{ appName: "{{name}}" }}
      onDeployed={onDeployed}
    >
      <AppView />
    </PactProvider>
  );
}
