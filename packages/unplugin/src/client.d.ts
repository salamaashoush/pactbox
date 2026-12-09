declare module "virtual:pactbox/network" {
  export interface PactNetworkLike {
    readonly id: string;
    readonly url: string;
    readonly bindings: Readonly<Record<string, string>>;
    readonly local: boolean;
  }

  export interface PublicDevAccount {
    readonly name: string;
    readonly account: string;
    readonly publicKey: string;
    readonly scheme: string;
    readonly keysetKey: string;
  }

  export interface DeployedEvent {
    readonly revision: number;
    readonly modules: readonly string[];
  }

  export const network: PactNetworkLike;
  export const networks: Readonly<Record<string, PactNetworkLike>>;
  export const chains: readonly number[];
  export const namespace: string | null;
  export const graphql: string | null;
  export const explorer: string | null;
  export const accounts: readonly PublicDevAccount[];
  export function onDeployed(callback: (event: DeployedEvent) => void): () => void;
}

declare module "virtual:pactbox/dev-wallet" {
  export interface DevAccountEntry {
    readonly name: string;
    readonly account: string;
    readonly public: string;
    readonly secret: string;
    readonly scheme?: string;
    readonly keysetKey?: string;
  }

  export const devAccounts: readonly DevAccountEntry[];
  export const devEndpoint: string;
  export const devNetworkId: string;
  export const devChains: readonly number[];
  export const devExplorer: string | null;
  export function mountDevWallet(): void;
  export function PactDevWallet(): null;
}
