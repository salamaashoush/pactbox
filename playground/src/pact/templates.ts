import type { ScaffoldOptions } from "./protocol.ts";

/** A project `pact new` writes, as the playground offers it. */
export interface PactTemplate {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  readonly options: ScaffoldOptions;
}

export const PROJECT_TEMPLATES: readonly PactTemplate[] = [
  {
    id: "todo",
    label: "Todo List (React + Vite)",
    description:
      "Per-account on-chain todo list with capability-scoped writes, filters, events, and Vitest tests. Previewed live.",
    options: { kind: "app", template: "todo", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "token",
    label: "Fungible Token · KIP-5 (React + Vite)",
    description:
      "KIP-5 fungible-v2 & fungible-xchain-v1 token with mint, burn, transfer, and live cross-chain SPV. Previewed live.",
    options: { kind: "app", template: "token", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "nft",
    label: "Marmalade v2 NFTs (React + Vite)",
    description:
      "NFT collection studio & fixed-price KDA marketplace powered by the real Marmalade v2 package. Previewed live.",
    options: { kind: "app", template: "nft", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "escrow",
    label: "Defpact Escrow (React + Vite)",
    description:
      "Two-step Pact defpact KDA escrow with buyer release and time-locked rollback refund. Previewed live.",
    options: { kind: "app", template: "escrow", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "crowdfund",
    label: "Crowdfunding Vault (React + Vite)",
    description:
      "Time-locked KDA crowdfunding vault with pledges, creator goal claim, and expired backer refunds. Previewed live.",
    options: { kind: "app", template: "crowdfund", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "multisig",
    label: "Multisig Treasury (React + Vite)",
    description:
      "M-of-N DAO treasury with owner proposals, approvals, revocations, and KDA payout execution. Previewed live.",
    options: { kind: "app", template: "multisig", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "amm",
    label: "Constant-Product AMM (React + Vite)",
    description:
      "Constant-product x*y=k DEX pool pairing KDA and a demo token with 0.3% fees, quotes, and LP shares. Previewed live.",
    options: { kind: "app", template: "amm", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "react-rsbuild",
    label: "Todo List (React + Rsbuild)",
    description: "Todo list: Pact 5 module, typed TS client and React 19 UI on Rsbuild, with Rstest tests. Previewed live.",
    options: { kind: "app", template: "todo", framework: "react", bundler: "rsbuild", testRunner: "rstest" },
  },
  {
    id: "next",
    label: "Todo List (Next.js App Router)",
    description: "Todo list: Pact 5 module, typed TS client and a Next.js client page with the Dev Wallet overlay, with Vitest tests.",
    options: { kind: "app", template: "todo", framework: "next", testRunner: "vitest" },
  },
  {
    id: "vanilla-vite",
    label: "Todo List (Vanilla TypeScript)",
    description: "Todo list: Pact 5 module and a zero-framework TypeScript UI on @pact-toolbox/wasm and WalletRegistry, with Vitest tests. Previewed live.",
    options: { kind: "app", template: "todo", framework: "vanilla", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "contracts",
    label: "Pact 5 Contracts Only",
    description: "Todo list as a Pact 5 module alone: pact.toml, the module and its .repl suite.",
    options: { kind: "contracts", template: "todo" },
  },
];

/** The file a new project opens on: its dApp view, else its page or first script. */
export function entryOf(paths: readonly string[]): string | undefined {
  return (
    ["src/dapp/AppView.tsx", "src/App.tsx", "src/app/page.tsx", "src/main.ts"].find((one) => paths.includes(one)) ??
    paths.find((one) => one.endsWith(".repl")) ??
    paths[0]
  );
}
