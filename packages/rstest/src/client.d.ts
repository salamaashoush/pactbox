declare module "virtual:pact-toolbox/network" {
  import type { NetworkLike } from "@pact-toolbox/test";

  export interface PublicDevAccount {
    readonly name: string;
    readonly account: string;
    readonly publicKey: string;
  }

  export const network: NetworkLike;
  export const networks: Readonly<Record<string, NetworkLike>>;
  export const chains: readonly number[];
  export const namespace: string | null;
  export const accounts: readonly PublicDevAccount[];
  export function onDeployed(cb: (event: { readonly revision: number; readonly modules: readonly string[] }) => void): () => void;
  export function getNetwork(): NetworkLike;
  export default network;
}
