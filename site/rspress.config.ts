import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, type RspressPlugin } from '@rspress/core';
import { pluginLlms } from '@rspress/plugin-llms';
import { RemarkCodeBlockToGlobalComponentPluginFactory } from 'rspress-plugin-devkit';

const here = path.dirname(fileURLToPath(import.meta.url));
const basePath = process.env.DOCS_BASE_PATH ?? '/';

const pactGrammar = {
  ...JSON.parse(
    fs.readFileSync(
      path.join(here, '../editors/vscode/syntaxes/pact.tmLanguage.json'),
      'utf8',
    ),
  ),
  name: 'pact',
  aliases: ['repl'],
};

function kadenaMermaidPlugin(): RspressPlugin {
  const remarkMermaid = new RemarkCodeBlockToGlobalComponentPluginFactory({
    components: [
      {
        lang: 'mermaid',
        componentPath: path.join(here, 'theme/components/KadenaMermaid.tsx'),
        childrenProvider: () => [],
        propsProvider: (code: string) => ({ code }),
      },
    ],
  });
  return {
    name: 'kadena-mermaid',
    markdown: {
      remarkPlugins: [remarkMermaid.remarkPlugin],
      globalComponents: remarkMermaid.mdxComponents,
    },
    builderConfig: remarkMermaid.builderConfig,
  };
}

const SITE_DESCRIPTION =
  'Independent Rust-native Pact 5 compiler, VM, formal verifier, multi-target ZK/Midnight toolchain, TypeScript & React SDKs, zero-drift Playground, and full Chainweb + Revolution EVM node stack for the Kadena ecosystem.';

export default defineConfig({
  root: path.join(here, 'docs'),
  base: basePath,
  outDir: 'doc_build',
  title: 'PactBox',
  description: SITE_DESCRIPTION,
  lang: 'en',
  icon: '/favicon.svg',
  logo: {
    light: '/logo-light.svg',
    dark: '/logo-dark.svg',
  },
  logoText: '',
  globalStyles: path.join(here, 'theme/theme.css'),
  llms: false,
  plugins: [
    kadenaMermaidPlugin(),
    pluginLlms({
      exclude: ({ page }) => page.routePath === '/',
      mdFiles: { mdxToMd: true },
      llmsTxt: {
        name: 'llms.txt',
        onTitleGenerate: () =>
          '# PactBox\n\n> Independent Rust-native Pact 5 & Chainweb developer platform for the Kadena ecosystem: CLI toolchain, formal verification, BN254 Groth16 & Midnight ZK targets, TypeScript/React/Wallet SDKs, browser Playground, and full Chainweb + 98-chain Revolution EVM node, miner, and indexer.\n',
      },
      llmsFullTxt: { name: 'llms-full.txt' },
    }),
  ],
  head: [
    ['link', { rel: 'preconnect', href: 'https://fonts.googleapis.com' }],
    [
      'link',
      {
        rel: 'preconnect',
        href: 'https://fonts.gstatic.com',
        crossorigin: 'anonymous',
      },
    ],
    [
      'link',
      {
        rel: 'stylesheet',
        href: 'https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;600;700&family=Space+Grotesk:wght@500;600;700&display=swap',
      },
    ],
    ['meta', { name: 'theme-color', content: '#059669' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:site_name', content: 'PactBox' }],
    [
      'meta',
      {
        property: 'og:title',
        content: 'PactBox — Pact 5 & Chainweb, forged in Rust',
      },
    ],
    ['meta', { property: 'og:description', content: SITE_DESCRIPTION }],
    ['meta', { property: 'og:image', content: `${basePath}og.svg` }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
    [
      'meta',
      {
        name: 'twitter:title',
        content: 'PactBox — Pact 5 & Chainweb, forged in Rust',
      },
    ],
    ['meta', { name: 'twitter:description', content: SITE_DESCRIPTION }],
    ['meta', { name: 'twitter:image', content: `${basePath}og.svg` }],
  ],
  markdown: {
    showLineNumbers: true,
    defaultWrapCode: false,
    link: {
      checkDeadLinks: {
        excludes: (url: string) =>
          url === '/playground/' ||
          url === '/playground/index.html' ||
          url.endsWith('/playground/') ||
          url.endsWith('/playground/index.html'),
      },
    },
    shiki: {
      langs: [pactGrammar],
    },
  },
  themeConfig: {
    darkMode: true,
    enableContentAnimation: true,
    enableScrollToTop: true,
    lastUpdated: true,
    llmsUI: {
      placement: 'title',
      viewOptions: ['markdownLink', 'chatgpt', 'claude'],
    },
    socialLinks: [
      {
        icon: 'github',
        mode: 'link',
        content: 'https://github.com/salamaashoush/pactbox',
      },
    ],
    editLink: {
      docRepoBaseUrl:
        'https://github.com/salamaashoush/pactbox/edit/main/site/docs',
    },
    footer: {
      message:
        'Released under BSD-3-Clause · PactBox is an independent Rust reimplementation for the Kadena / kda-community ecosystem, not affiliated with or endorsed by Kadena LLC. Kadena, Chainweb, and Pact are trademarks of their respective owners.',
    },
    nav: [
      { text: 'Getting Started', link: '/getting-started/overview' },
      { text: 'Tutorials', link: '/tutorials/build-a-todo-dapp' },
      {
        text: 'Playground',
        items: [
          { text: 'Try Playground ↗', link: `${basePath}playground/` },
          { text: 'Playground Guide', link: '/sdk/playground' },
        ],
      },
      { text: 'Pact 5', link: '/pact-guide/language-and-capabilities' },
      { text: 'SDK & Wallets', link: '/sdk/overview' },
      { text: 'Chainweb & Ops', link: '/chainweb/operators' },
      { text: 'Reference', link: '/reference/cli' },
    ],
    sidebar: {
      '/': [
        {
          text: 'Getting Started',
          items: [
            { text: 'Overview', link: '/getting-started/overview' },
            { text: 'Installation & Editor Setup', link: '/getting-started/installation' },
            { text: '60-Second Quickstart', link: '/getting-started/quickstart' },
            { text: '7 Full-Stack Starters', link: '/getting-started/templates' },
            { text: 'Try Playground ↗', link: `${basePath}playground/` },
          ],
        },
        {
          text: 'End-to-End Tutorials',
          items: [
            { text: 'Build a Full-Stack Todo dApp', link: '/tutorials/build-a-todo-dapp' },
            { text: 'Marmalade v2 NFT Marketplace', link: '/tutorials/marmalade-nft-marketplace' },
            { text: 'Cross-Chain Escrow & SPV', link: '/tutorials/cross-chain-escrow-and-spv' },
            { text: 'Private ZK & Midnight Contracts', link: '/tutorials/private-zk-and-midnight' },
          ],
        },
        {
          text: 'Pact 5 & Toolchain',
          items: [
            { text: 'Language, Capabilities & Post-Quantum', link: '/pact-guide/language-and-capabilities' },
            { text: 'Defpacts & Cross-Chain SPV', link: '/pact-guide/defpacts-and-crosschain' },
            { text: 'Testing Contracts (.repl & JS)', link: '/pact-guide/testing' },
            { text: 'Packages & Marmalade v2', link: '/pact-guide/packages-and-marmalade' },
            { text: 'Deployment, Keystore & Journals', link: '/pact-guide/deployment' },
            { text: 'Formal Verification (@model)', link: '/pact-guide/formal-verification' },
            { text: 'Multi-Target ZK & Midnight', link: '/pact-guide/multi-target-and-zk' },
          ],
        },
        {
          text: 'TypeScript & Wallet SDKs',
          items: [
            { text: 'SDK Overview & Package Matrix', link: '/sdk/overview' },
            { text: 'Runtime (@pactbox/wasm & node)', link: '/sdk/runtime' },
            { text: 'React (@pactbox/react)', link: '/sdk/react' },
            { text: 'Wallets, Adapters & Shadow DOM UI', link: '/sdk/wallets' },
            { text: 'Bundler Plugins (@pactbox/unplugin)', link: '/sdk/bundlers' },
            { text: 'JS Test Runners (Vitest & Rstest)', link: '/sdk/testing-sdk' },
            { text: 'Programmatic Toolchain API', link: '/sdk/toolchain-api' },
            { text: 'Browser Playground IDE', link: '/sdk/playground' },
          ],
        },
        {
          text: 'Chainweb & Operators',
          items: [
            { text: 'Production Operator Runbook', link: '/chainweb/operators' },
            { text: 'Chainweb Node Architecture', link: '/chainweb/node' },
            { text: 'Revolution EVM (98 Chains & reth)', link: '/chainweb/revolution-evm' },
            { text: 'Chainweb Miner (CPU, GPU & Stratum)', link: '/chainweb/miner' },
            { text: 'Chainweb Indexer (GraphQL & REST)', link: '/chainweb/indexer' },
          ],
        },
        {
          text: 'Reference',
          items: [
            { text: 'CLI Reference (pact & pactup)', link: '/reference/cli' },
            { text: 'Manifest Schema (pact.toml)', link: '/reference/manifest' },
            { text: 'Architecture & Benchmarks', link: '/reference/architecture' },
            {
              text: 'Pact 5 Builtins Reference',
              collapsed: true,
              items: [
                { text: 'All Builtins Overview', link: '/reference/pact-builtins/' },
                { text: 'General', link: '/reference/pact-builtins/general' },
                { text: 'Database', link: '/reference/pact-builtins/database' },
                { text: 'Operators', link: '/reference/pact-builtins/operators' },
                { text: 'Capabilities', link: '/reference/pact-builtins/capabilities' },
                { text: 'Guards', link: '/reference/pact-builtins/guards' },
                { text: 'Keysets', link: '/reference/pact-builtins/keysets' },
                { text: 'Time', link: '/reference/pact-builtins/time' },
                { text: 'Commitments', link: '/reference/pact-builtins/commitments' },
                { text: 'SPV', link: '/reference/pact-builtins/spv' },
                { text: 'ZK & Pairing', link: '/reference/pact-builtins/zk' },
                { text: 'REPL Builtins', link: '/reference/pact-builtins/repl' },
                { text: 'REPL Extensions (PactBox)', link: '/reference/pact-builtins/repl-extensions' },
              ],
            },
          ],
        },
      ],
    },
  },
});
