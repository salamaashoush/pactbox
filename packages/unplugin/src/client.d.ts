declare module "virtual:pact-toolbox/network" {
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
  }

  export interface DeployedEvent {
    readonly revision: number;
    readonly modules: readonly string[];
  }

  export const network: PactNetworkLike;
  export const networks: Readonly<Record<string, PactNetworkLike>>;
  export const chains: readonly number[];
  export const namespace: string | null;
  export const accounts: readonly PublicDevAccount[];
  export function onDeployed(callback: (event: DeployedEvent) => void): () => void;
  export default network;
}

declare module "virtual:pact-toolbox/dev-wallet" {
  export interface DevAccountEntry {
    readonly name: string;
    readonly account: string;
    readonly public: string;
    readonly secret: string;
  }

  export const devAccounts: readonly DevAccountEntry[];
  export const devEndpoint: string;
  export const devNetworkId: string;
  export function mountDevWallet(): void;
  export function PactDevWallet(): null;
  export default PactDevWallet;
}
