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
    id: "react-vite",
    label: "React + Vite",
    description: "Pact 5 contract, typed TS client, WalletRegistry, and React 19 UI. Previewed live.",
    options: { kind: "app", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "react-rsbuild",
    label: "React + Rsbuild",
    description: "Pact 5 contract and React 19 UI configured for Rsbuild & Rstest. Previewed live.",
    options: { kind: "app", framework: "react", bundler: "rsbuild", testRunner: "rstest" },
  },
  {
    id: "next",
    label: "Next.js App Router",
    description: "Pact 5 contract and Next.js 15 client page with Dev Wallet overlay.",
    options: { kind: "app", framework: "next", testRunner: "vitest" },
  },
  {
    id: "vanilla-vite",
    label: "Vanilla TypeScript",
    description: "Zero-framework TypeScript dApp with @pact-toolbox/wasm and WalletRegistry. Previewed live.",
    options: { kind: "app", framework: "vanilla", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "contracts",
    label: "Pact 5 Contracts",
    description: "Minimal contracts-only project with pact.toml, .pact module, and .repl test.",
    options: { kind: "contracts" },
  },
];

/** The file a new project opens on: its app's page, else its first script. */
export function entryOf(paths: readonly string[]): string | undefined {
  return (
    ["src/App.tsx", "src/app/page.tsx", "src/main.ts"].find((one) => paths.includes(one)) ??
    paths.find((one) => one.endsWith(".repl")) ??
    paths[0]
  );
}
