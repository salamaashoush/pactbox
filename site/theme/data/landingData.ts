export type CodeLanguage = 'pact' | 'ts' | 'toml' | 'bash' | 'json';

export interface InstallMethod {
  readonly id: string;
  readonly label: string;
  readonly command: string;
  readonly note: string;
}

export interface TerminalOutputLine {
  readonly text: string;
  readonly tone?: 'pass' | 'accent' | 'muted' | 'warn';
}

export interface HeroCodeTab {
  readonly id: string;
  readonly label: string;
  readonly filename: string;
  readonly language: CodeLanguage;
  readonly code: string;
  readonly terminalCmd: string;
  readonly terminalLines: readonly TerminalOutputLine[];
}

export interface ProofMetric {
  readonly value: string;
  readonly label: string;
  readonly detail: string;
}

export interface WorkflowHighlight {
  readonly title: string;
  readonly detail: string;
}

export interface WorkflowLink {
  readonly label: string;
  readonly href: string;
}

export interface WorkflowSurface {
  readonly id: string;
  readonly eyebrow: string;
  readonly title: string;
  readonly drawerTitle: string;
  readonly tagline: string;
  readonly description: string;
  readonly highlights: readonly WorkflowHighlight[];
  readonly cliCommand: string;
  readonly filename: string;
  readonly language: CodeLanguage;
  readonly code: string;
  readonly links: readonly WorkflowLink[];
}

export interface PlaygroundShowcaseView {
  readonly id: 'preview' | 'ide' | 'wallet';
  readonly label: string;
  readonly lightImage: string;
  readonly darkImage: string;
  readonly alt: string;
  readonly windowTitle: string;
  readonly statusBadge: string;
  readonly caption: string;
}

export interface EditorTarget {
  readonly id: string;
  readonly name: string;
  readonly badge: string;
  readonly description: string;
  readonly href: string;
  readonly linkLabel: string;
}

export interface StarterTemplate {
  readonly id: string;
  readonly name: string;
  readonly category: string;
  readonly badge: string;
  readonly summary: string;
  readonly command: string;
  readonly contractFile: string;
  readonly highlights: readonly string[];
  readonly snippet: string;
}

export interface SdkLayerTab {
  readonly id: string;
  readonly label: string;
  readonly badge: string;
  readonly filename: string;
  readonly language: CodeLanguage;
  readonly summary: string;
  readonly code: string;
  readonly footerNote: string;
  readonly docLabel: string;
  readonly docHref: string;
}

export interface InspectorTab {
  readonly id: 'verify' | 'zk' | 'pq-gas';
  readonly label: string;
  readonly badge: string;
  readonly filename: string;
  readonly language: CodeLanguage;
  readonly code: string;
}

export interface BenchmarkRow {
  readonly label: string;
  readonly note: string;
  readonly oursUs: number;
  readonly refUs: number;
  readonly oursDisplay: string;
  readonly refDisplay: string;
  readonly ratioBadge: string;
  readonly throughput: string;
}

export interface ParityGuarantee {
  readonly title: string;
  readonly detail: string;
}

export interface ChainwebCard {
  readonly id: string;
  readonly binary: string;
  readonly badge: string;
  readonly title: string;
  readonly summary: string;
  readonly specs: readonly string[];
  readonly command: string;
  readonly href: string;
  readonly linkLabel: string;
}

export const INSTALL_METHODS: readonly InstallMethod[] = [
  {
    id: 'pactup',
    label: 'One-Shot Installer',
    command:
      "curl --proto '=https' --tlsv1.2 -sSf https://salamaashoush.github.io/pactbox/install.sh | sh",
    note: 'Rustup-style wizard: installs pactup, pact, chainweb-node, miner, indexer & shell PATH.',
  },
  {
    id: 'homebrew',
    label: 'Homebrew',
    command: 'brew install salamaashoush/tap/pactbox',
    note: 'Installs all five PactBox binaries on macOS and Linux via Homebrew.',
  },
  {
    id: 'scaffold',
    label: 'Scaffold App',
    command: 'npx create-pactbox-app my-app --template todo',
    note: 'Generates contracts, .repl & Vitest tests, devnet wiring, and a React UI.',
  },
  {
    id: 'cargo',
    label: 'Cargo',
    command: 'cargo install pactbox-cli pactbox-up',
    note: 'Builds the native Rust 2024 pact CLI and pactup manager from crates.io.',
  },
  {
    id: 'sdk',
    label: 'TypeScript SDK',
    command:
      'npm install @pactbox/wasm @pactbox/react @pactbox/wallet',
    note: '297 KB gzipped SIMD128 runtime, React hooks, and Shadow DOM wallet stack.',
  },
];

export const HERO_CODE_TABS: readonly HeroCodeTab[] = [
  {
    id: 'pact-model',
    label: 'Pact 5',
    filename: 'pact/vault.pact',
    language: 'pact',
    code: `(module vault GOVERNANCE
  @model [(defproperty non-negative-bal (a:string)
            (>= (at 'balance (read accounts a 'after)) 0.0))]

  (defcap GOVERNANCE () (enforce-keyset 'admin))

  (defcap WITHDRAW:bool (account:string amount:decimal)
    @managed amount WITHDRAW-mgr
    (enforce (> amount 0.0) "Amount must be positive")
    (enforce-guard (at 'guard (read accounts account))))

  (defun withdraw:decimal (account:string amount:decimal)
    @model [(property (non-negative-bal account))]
    (with-capability (WITHDRAW account amount)
      (with-read accounts account { 'balance := bal }
        (enforce (>= bal amount) "Insufficient balance")
        (update accounts account { 'balance: (- bal amount) })
        (- bal amount)))))`,
    terminalCmd: 'pact verify pact/vault.repl --solver z3',
    terminalLines: [
      { text: '  ✓ vault.withdraw: non-negative-bal (proved, 14 ms)', tone: 'pass' },
      { text: '  ✓ 1 module verified · 0 violations · VM replay ready', tone: 'accent' },
    ],
  },
  {
    id: 'ts-react',
    label: 'React SDK',
    filename: 'src/App.tsx',
    language: 'ts',
    code: `import { PactProvider, ConnectButton, useLocalRead, useSendTransaction }
  from "@pactbox/react";
import { network, chains, onDeployed } from "virtual:pactbox/network";
import { todos } from "./pact/todos";

function TodoBoard() {
  const { data: items } = useLocalRead(() => todos.getTodos("alice"), []);
  const { send, status } = useSendTransaction();
  return (
    <button onClick={() => send(todos.createTodo("alice", "1", "Ship Pact 5"))}>
      Add Todo ({status}) · {items?.length ?? 0} on chain
    </button>
  );
}

export function App() {
  return (
    <PactProvider network={network} chains={chains} onDeployed={onDeployed} theme="kadena">
      <ConnectButton />
      <TodoBoard />
    </PactProvider>
  );
}`,
    terminalCmd: 'pact dev',
    terminalLines: [
      { text: '  ✓ devnet up on http://127.0.0.1:1848 (10 chains · petersen)', tone: 'pass' },
      { text: '  ✓ deployed free.todos · generated src/pact/todos.ts', tone: 'accent' },
    ],
  },
  {
    id: 'marmalade',
    label: 'Marmalade v2',
    filename: 'pact.toml',
    language: 'toml',
    code: `[project]
name = "studio-nft"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[dependencies]
marmalade-v2 = { git = "https://github.com/salamaashoush/marmalade", tag = "v2.0.0-pact.1", path = "pact" }

[networks.local]
namespace = "free"
chains = "pair"
genesis = "development"
accounts = ["alice", "bob"]
packages = ["marmalade-v2"]`,
    terminalCmd: 'pact new studio-nft --app --template nft && pact test',
    terminalLines: [
      { text: '  ✓ resolved marmalade-v2 (v2.0.0-pact.1) into pact.lock', tone: 'pass' },
      { text: '  ✓ pact/nft_studio.repl: 14 expectations passed in 31 ms', tone: 'accent' },
    ],
  },
  {
    id: 'zk-midnight',
    label: 'ZK & Midnight',
    filename: 'pact/commit.pact',
    language: 'pact',
    code: `(module private-commit GOVERNANCE
  @model [(targets ["kadena-zk" "midnight"])]
  (defcap GOVERNANCE () true)
  (defschema note commitment:integer)
  (deftable notes:{note})

  (defun commit-secret:integer (tag:string)
    @model [(zk)]
    (let ((secret:integer (zk.witness 'spend-secret))
          (nonce:integer  (zk.witness 'nonce)))
      (let ((c (hash-poseidon secret nonce)))
        (let ((pub-c (zk.disclose c)))
          (insert notes tag { 'commitment: pub-c })
          pub-c)))))`,
    terminalCmd: 'pact build pact/commit.pact --target kadena-zk',
    terminalLines: [
      { text: '  ✓ taint check clean · zk.disclose boundary verified', tone: 'pass' },
      { text: '  ✓ emitted BN254 R1CS + Groth16 verifier (or --target midnight MoonIr)', tone: 'accent' },
    ],
  },
  {
    id: 'chainweb-evm',
    label: 'Chainweb',
    filename: 'devnet.sh',
    language: 'bash',
    code: `# Launch 98-chain Pact + EVM devnet with Post-Quantum Chainweb33
pact devnet start --evm --post-quantum

# Or run a full production Chainweb node with embedded reth v2.12.1
pactbox-chainweb-node run \\
  --chainweb-version evm-development \\
  --database-directory ./data/chainweb`,
    terminalCmd: 'pact devnet status',
    terminalLines: [
      { text: '  ✓ 98 chains (0-19 Pact, 20-24 EVM, 25-97 Minimal) · EVM RPC /evm/20 · SLH-DSA q: active', tone: 'pass' },
      { text: '  ✓ service API http://127.0.0.1:1848 · embedded stock reth v2.12.1 ready', tone: 'accent' },
    ],
  },
];

export const PROOF_METRICS: readonly ProofMetric[] = [
  {
    value: '7.7×–23.7×',
    label: 'Faster Execution',
    detail: 'Measured end-to-end vs. the reference Pact 5.4.1 engine.',
  },
  {
    value: '297 KB',
    label: 'Browser Runtime',
    detail: 'Gzipped WebAssembly SDK with SIMD128 acceleration.',
  },
  {
    value: '7 Starters',
    label: 'Zero-Drift Templates',
    detail: 'Identical full-stack apps locally and in the Playground.',
  },
  {
    value: 'Pact + EVM',
    label: 'Multi-Chain Scale',
    detail: 'Braided Pact and native EVM chains with SPV proofs.',
  },
  {
    value: 'FIPS 205',
    label: 'Post-Quantum Ready',
    detail: 'Native Ed25519 and SLH-DSA signing built into the stack.',
  },
];

export const WORKFLOW_SURFACES: readonly WorkflowSurface[] = [
  {
    id: 'cli-toolchain',
    eyebrow: 'Surface 01 · CLI & Compiler',
    title: 'CLI & Toolchain',
    drawerTitle: '30 subcommands from scaffold to formal proof and deployment.',
    tagline: 'pact, pactup, LSP, formatter, package manager, Z3 verifier',
    description:
      'One native Rust binary drives interactive REPL sessions, .repl test runners with gas and coverage, pact.toml package resolution, deterministic deployment journals, @model SMT verification, and multi-target ZK builds.',
    highlights: [
      {
        title: 'Editor-Grade LSP & Formatter',
        detail: 'Hover docs for all 199 builtins, diagnostics, go-to-def, and pact fmt.',
      },
      {
        title: 'Resumable Deploy Journals',
        detail: 'Deterministic multi-chain plans with encrypted keystore and external signers.',
      },
      {
        title: 'Native Package Manager',
        detail: 'Git & registry dependencies pinned in pact.lock — including Marmalade v2.',
      },
      {
        title: 'Zero-Boilerplate Codegen',
        detail: 'Generates strictly typed TypeScript descriptors directly from ModuleInterface.',
      },
    ],
    cliCommand: 'pact check && pact test --gas-report && pact verify pact/vault.repl',
    filename: 'workflow.sh',
    language: 'bash',
    code: `# Scaffold, resolve packages, generate TypeScript descriptors, and verify
pact new treasury --app --template multisig
cd treasury

pact check                       # typecheck + target & taint checks
pact test --gas-report           # run .repl suite with gas table report
pact verify pact/treasury.repl   # Z3 / cvc5 SMT proof + VM replay
pact codegen                     # emit typed TS contract descriptors
pact deploy --network testnet    # journaled multi-chain deployment`,
    links: [
      { label: 'CLI Reference (30 subcommands)', href: '/reference/cli' },
      { label: 'Testing Contracts (.repl & JS)', href: '/pact-guide/testing' },
      { label: 'Manifest Schema (pact.toml)', href: '/reference/manifest' },
    ],
  },
  {
    id: 'ts-wallet-stack',
    eyebrow: 'Surface 02 · Frontend & Testing',
    title: 'TypeScript & Wallet Stack',
    drawerTitle: 'Typed runtime, React hooks, Shadow DOM wallets, and bundlers.',
    tagline: '@pactbox/wasm, react, wallet-ui, unplugin, vitest, rstest',
    description:
      'Build web and Node.js dApps against the exact same Rust Pact 5 & crypto core compiled to SIMD128 WebAssembly. Pair zero-style-leak Shadow DOM wallet modals with live hot-redeploy bundler plugins.',
    highlights: [
      {
        title: '297 KB SIMD128 Runtime',
        detail: '@pactbox/wasm & @pactbox/node share one Rust bindings API.',
      },
      {
        title: 'Shadow DOM Wallet UI',
        detail: '6 presets (kadena, midnight, emerald, violet, minimal, default) + 5 adapters.',
      },
      {
        title: '5 Bundler Integrations',
        detail: 'Vite, Rsbuild (pluginPactbox), Next.js (withPactbox), Rspack, webpack.',
      },
      {
        title: 'Vitest & Rstest Runners',
        detail: 'Isolated chain fixtures and Pact-aware matchers for end-to-end JS suites.',
      },
    ],
    cliCommand: 'npm install @pactbox/wasm @pactbox/react @pactbox/wallet-ui',
    filename: 'rsbuild.config.ts',
    language: 'ts',
    code: `import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginPactbox } from "@pactbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [
    pluginReact(),
    // Auto-wires virtual:pactbox/network, dev-wallet, and secret-leak scan
    pluginPactbox(),
  ],
});`,
    links: [
      { label: 'SDK Overview & Package Matrix', href: '/sdk/overview' },
      { label: 'Wallets & Shadow DOM UI', href: '/sdk/wallets' },
      { label: 'Bundler Plugins (unplugin)', href: '/sdk/bundlers' },
    ],
  },
  {
    id: 'browser-playground',
    eyebrow: 'Surface 03 · Zero-Install IDE',
    title: 'Browser Playground',
    drawerTitle: 'Zero-drift browser IDE sharing all 7 starters and live Wasm workers.',
    tagline: 'In-browser Pact 5 VM, ZK prover, EVM sim, and Dev Wallet',
    description:
      'Edit, typecheck, execute, and preview every Pact 5 starter directly in the browser. Dedicated WebAssembly modules run the toolchain, BN254 Groth16 ZK circuits, isolated EVM simulator, and post-quantum Dev Wallet off the main thread.',
    highlights: [
      {
        title: 'Zero-Drift Starter Parity',
        detail: 'Loads the exact same 7 starter sources scaffolded by pact new.',
      },
      {
        title: 'Dedicated Wasm Modules',
        detail: 'pactbox-toolchain-wasm, pactbox-zk-wasm, pactbox-evm-wasm, dev-wallet-wasm.',
      },
      {
        title: 'Worker-Isolated Signing',
        detail: 'Ed25519 and SLH-DSA-128s signing run inside a dedicated Web Worker.',
      },
      {
        title: 'Live Multi-Chain Preview',
        detail: 'Hot-deploys contracts into an in-browser Chainweb network with React preview.',
      },
    ],
    cliCommand: 'pact new my-app --app --template amm',
    filename: 'playground-stack.toml',
    language: 'toml',
    code: `# Browser Playground Wasm crates (compiled with wasm32 + simd128)
[wasm_modules]
runtime   = "pactbox-runtime-wasm"     # 297 KB gzipped (< 300 KiB budget)
toolchain = "pactbox-toolchain-wasm"   # compiler, typechecker, LSP, codegen
devwallet = "pactbox-dev-wallet-wasm"  # Ed25519 + SLH-DSA worker signer
zk        = "pactbox-zk-wasm"          # BN254 Groth16 prover & verifier
evm       = "pactbox-evm-wasm"         # isolated browser EVM simulator`,
    links: [
      { label: 'Browser Playground IDE', href: '/sdk/playground' },
      { label: 'Programmatic Toolchain API', href: '/sdk/toolchain-api' },
      { label: '7 Full-Stack Starters', href: '/getting-started/templates' },
    ],
  },
  {
    id: 'chainweb-infra',
    eyebrow: 'Surface 04 · Consensus & Indexing',
    title: 'Chainweb Infrastructure',
    drawerTitle: 'Production multi-chain Pact + EVM nodes, GPU/Stratum miners, and GraphQL indexers.',
    tagline: 'pactbox-chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer, reth v2.12.1',
    description:
      'Operate validating mainnet01, testnet04, testnet06, and hybrid Pact + EVM networks with native Rust binaries. Backed by RocksDB 10.4.2 with Haskell SQLite snapshot import, GPU/Stratum mining, and a real-time GraphQL + REST indexer.',
    highlights: [
      {
        title: 'Byte-Identical Wire Parity',
        detail: 'Matches chainweb-node 3.2.1 headers, payloads, SPV proofs, and REST APIs.',
      },
      {
        title: 'Embedded reth v2.12.1',
        detail: '21-field Prague EVM headers, 0x420 SHA-512/256 precompile, and cross-chain SPV.',
      },
      {
        title: 'CPU, WGSL GPU & Stratum Miner',
        detail: 'Blake2s-256 midstate workers across CPU threads, wgpu GPUs, and ASIC Stratum.',
      },
      {
        title: 'SQLite WAL + FTS5 Indexer',
        detail: '26 GraphQL queries, 5 subscriptions, and chainweb-data REST endpoints.',
      },
    ],
    cliCommand: 'pact devnet start --evm --post-quantum',
    filename: 'chainweb-ops.sh',
    language: 'bash',
    code: `# Start local 98-chain Pact + EVM devnet with post-quantum Chainweb33
pact devnet start --evm --post-quantum

# Snapshot and rewind devnet state in milliseconds
SNAP=$(pact devnet snapshot)
pact devnet time --advance 86400
pact devnet revert "$SNAP"

# Production stack binaries
pactbox-chainweb-node run --chainweb-version mainnet01 --database-directory /var/lib/chainweb
pactbox-chainweb-miner --node 127.0.0.1:1848 --worker gpu --public-key <pubkey>
pactbox-chainweb-indexer --chainweb-version mainnet01 --node http://127.0.0.1:1848 \\
  --indexer-database ./indexer.sqlite --service-port 3000`,
    links: [
      { label: 'Production Operator Runbook', href: '/chainweb/operators' },
      { label: 'Chainweb Node & Snapshots', href: '/chainweb/node' },
      { label: 'Hybrid Pact & EVM (98 Chains)', href: '/chainweb/revolution-evm' },
    ],
  },
];

export const PLAYGROUND_SHOWCASE_VIEWS: readonly PlaygroundShowcaseView[] = [
  {
    id: 'preview',
    label: 'Live dApp & Deploy',
    lightImage: '/screenshots/playground-preview-light.png',
    darkImage: '/screenshots/playground-preview-dark.png',
    alt: 'PactBox Browser Playground showing the Todo List React + Vite live preview and multi-chain deploy plan',
    windowTitle: 'playground.pactbox · Todo List (React + Vite)',
    statusBadge: 'WASM SIMD128 · 0 INSTALL',
    caption:
      'Live multi-chain deploy plan, real-time React dApp preview, and zero-drift starter parity running 100% in WebAssembly.',
  },
  {
    id: 'ide',
    label: 'Pact 5 Editor & REPL',
    lightImage: '/screenshots/playground-pact-repl-light.png',
    darkImage: '/screenshots/playground-pact-repl-dark.png',
    alt: 'PactBox Browser Playground showing Monaco editor with Pact 5 LSP diagnostics and interactive REPL',
    windowTitle: 'playground.pactbox · Monaco + Pact 5 LSP + REPL',
    statusBadge: '10 CHAINS · 12 MODULES',
    caption:
      'In-browser Monaco editor with pact lsp diagnostics, hover docs from all 199 builtins, interactive REPL execution, and live gas & coverage analysis.',
  },
  {
    id: 'wallet',
    label: 'Dev Wallet & Transactions',
    lightImage: '/screenshots/playground-wallet-light.png',
    darkImage: '/screenshots/playground-wallet-dark.png',
    alt: 'PactBox Browser Playground showing Dev Wallet accounts and multi-chain transaction explorer',
    windowTitle: 'playground.pactbox · Multi-Chain Transactions & Signer',
    statusBadge: '12 DEV ACCOUNTS · EIP-6963',
    caption:
      'Instant switching across pre-funded accounts (alice, bob, sender00–sender09), one-click faucet funding, and live transaction inspection across chains 0–9.',
  },
];

export const EDITOR_TARGETS: readonly EditorTarget[] = [
  {
    id: 'vscode',
    name: 'VS Code',
    badge: 'pact lsp + TextMate',
    description:
      'Full Pact 5 Language Server diagnostics, hover documentation for all 199 builtins, go-to-definition, and TextMate grammar highlighting.',
    href: '/getting-started/installation',
    linkLabel: 'VS Code Setup',
  },
  {
    id: 'zed',
    name: 'Zed & Tree-sitter',
    badge: 'tree-sitter-pact + LSP',
    description:
      'Structural syntax queries via editors/tree-sitter-pact paired with native pact lsp integration for sub-millisecond feedback.',
    href: '/getting-started/installation',
    linkLabel: 'Zed & Tree-sitter Setup',
  },
  {
    id: 'cli-fmt',
    name: 'CLI & Formatter',
    badge: 'pact fmt · check · doc',
    description:
      'Deterministic formatting with pact fmt, static type/target/taint validation via pact check, and offline builtin docs via pact doc.',
    href: '/reference/cli',
    linkLabel: 'CLI & Formatter Reference',
  },
];

export const STARTER_TEMPLATES: readonly StarterTemplate[] = [
  {
    id: 'todo',
    name: 'todo',
    category: 'CRUD & Guards',
    badge: 'Account-Owned State',
    summary:
      'Per-account todo lists protected by per-row guards, soft-delete semantics, and emitted Pact events.',
    command: 'pact new my-todo --app --template todo',
    contractFile: 'pact/todos.pact',
    highlights: [
      'Per-row owner guard enforcement via OWNER capability',
      'Soft-delete schema with @event emissions for UI sync',
      'Zero-drift Playground + Vitest + .repl test suite',
    ],
    snippet: `(defcap OWNER:bool (owner:string id:string)
  (enforce-guard (at 'guard (read todos (todo-key owner id)))))

(defcap TODO_CREATED:bool (owner:string id:string title:string)
  @event true)`,
  },
  {
    id: 'token',
    name: 'token',
    category: 'Fungible Standard',
    badge: 'KIP-5 + XChain',
    summary:
      'Production-grade fungible token implementing fungible-v2 and fungible-xchain-v1 with admin minting, burning, and SPV cross-chain transfers.',
    command: 'pact new my-token --app --template token',
    contractFile: 'pact/token.pact',
    highlights: [
      'Implements fungible-v2 and fungible-xchain-v1 interfaces',
      '12-decimal precision, managed TRANSFER capability, and supply ledger',
      '20-chain cross-chain defpact transfer-crosschain flow',
    ],
    snippet: `(module my-token GOVERNANCE
  (implements fungible-v2)
  (implements fungible-xchain-v1)
  (defconst PRECISION:integer 12)
  (defconst VALID_CHAIN_IDS:[string] (map (int-to-str 10) (enumerate 0 19))))`,
  },
  {
    id: 'nft',
    name: 'nft',
    category: 'Marmalade v2',
    badge: 'Real Package Dep',
    summary:
      'Marmalade v2 NFT studio and atomic fixed-price KDA marketplace wired to the real marmalade-v2 git package in pact.toml.',
    command: 'pact new my-nft --app --template nft',
    contractFile: 'pact/nft_studio.pact',
    highlights: [
      'Real marmalade-v2 git dependency pinned in pact.toml & pact.lock',
      '1-of-1 non-fungible, collection-bound, immutable-URI policies',
      'Capability-guarded marketplace escrow with up to 25% creator royalty',
    ],
    snippet: `(defconst NFT-POLICIES:object{concrete-policy-bool}
  { 'non-fungible-policy: true
  , 'collection-policy: true
  , 'non-updatable-uri-policy: true })`,
  },
  {
    id: 'escrow',
    name: 'escrow',
    category: 'Multi-Step Defpact',
    badge: 'step-with-rollback',
    summary:
      'Two-step KDA escrow powered by Pact defpact and a module capability-guarded coin vault with post-deadline buyer refunds.',
    command: 'pact new my-escrow --app --template escrow',
    contractFile: 'pact/escrow.pact',
    highlights: [
      'Two-step defpact trade with step-with-rollback refund path',
      'Principal vault account derived via create-capability-guard',
      'Atomic release to seller or timeout refund to buyer',
    ],
    snippet: `(defpact trade:string (buyer:string buyer-guard:guard seller:string
    seller-guard:guard amount:decimal memo:string deadline:time)
  (step-with-rollback
    ;; Step 0: lock buyer KDA in capability-guarded vault
    (with-capability (ESCROW_VAULT) ...)))`,
  },
  {
    id: 'crowdfund',
    name: 'crowdfund',
    category: 'DeFi Vault',
    badge: 'Time-Locked Goal',
    summary:
      'Time-locked KDA crowdfunding vault where creators claim funds once the goal is reached and backers reclaim full refunds after deadline.',
    command: 'pact new my-crowdfund --app --template crowdfund',
    contractFile: 'pact/crowdfund.pact',
    highlights: [
      'Real KDA custody inside a capability-guarded module vault',
      'Goal threshold enforcement and deadline-gated backer refunds',
      'Per-backer pledge ledger and live progress tracking UI',
    ],
    snippet: `(defschema campaign
  id:string title:string creator:string creator-guard:guard
  goal:decimal raised:decimal deadline:time claimed:bool backer-count:integer)
(deftable campaigns:{campaign})`,
  },
  {
    id: 'multisig',
    name: 'multisig',
    category: 'DAO Governance',
    badge: 'M-of-N Treasury',
    summary:
      'M-of-N DAO treasury holding real KDA behind a per-vault capability guard: owners propose payouts, collect M approvals, and execute on-chain.',
    command: 'pact new my-multisig --app --template multisig',
    contractFile: 'pact/treasury.pact',
    highlights: [
      'Configurable M-of-N owner threshold per treasury vault',
      'On-chain proposal lifecycle with duplicate-approval protection',
      'Isolated per-vault principal accounts in coin',
    ],
    snippet: `(defschema vault
  id:string name:string owners:[string]
  threshold:integer proposal-count:integer)
(defschema proposal
  id:string vault-id:string recipient:string amount:decimal)`,
  },
  {
    id: 'amm',
    name: 'amm',
    category: 'DEX Liquidity',
    badge: 'x * y = k Pool',
    summary:
      'Constant-product x*y=k automated market maker pairing real KDA (coin) with PUSD, 0.3% swap fee, slippage bounds, and LP share accounting.',
    command: 'pact new my-amm --app --template amm',
    contractFile: 'pact/dex_pool.pact',
    highlights: [
      'Constant-product KDA/PUSD pool with 0.3% (997/1000) LP fee',
      'Slippage protection, add/remove liquidity, and LP share mint/burn',
      'Includes built-in PUSD faucet and real-time swap quote UI',
    ],
    snippet: `(defconst FEE-NUMERATOR:decimal 997.0)
(defconst FEE-DENOMINATOR:decimal 1000.0)
(defschema pool
  reserve-kda:decimal reserve-token:decimal
  total-lp:decimal volume-kda:decimal swap-count:integer)`,
  },
];

export const SDK_STACK_TABS: readonly SdkLayerTab[] = [
  {
    id: 'runtime',
    label: 'wasm & node',
    badge: '297 KB gzip · SIMD128',
    filename: 'client.ts',
    language: 'ts',
    summary:
      'Single Rust bindings API compiled to WebAssembly (@pactbox/wasm) and native N-API (@pactbox/node). Builds, hashes, signs Ed25519, and verifies Ed25519 + SLH-DSA commands with zero runtime drift.',
    code: `import { createClient, network, Transaction, capability }
  from "@pactbox/wasm";

const net = network("mainnet01", { url: "https://api.chainweb-community.org" });
const client = createClient(net);

const tx = Transaction.exec('(coin.get-balance "alice")')
  .meta({ chainId: "0", sender: "alice", gasLimit: 1500 })
  .signer(alicePubKey, [capability("coin.GAS")]);

const res = await client.local(tx.build(net));
if (res.result.status === "success") console.log("Balance:", res.result.data);`,
    footerNote:
      'Ed25519 signing + SLH-DSA verify in WASM · SLH-DSA signing in @pactbox/node & dev-wallet',
    docLabel: 'Runtime SDK Guide',
    docHref: '/sdk/runtime',
  },
  {
    id: 'react',
    label: 'react',
    badge: 'Hooks & Auto-Refetch',
    filename: 'TransferCard.tsx',
    language: 'ts',
    summary:
      'Declarative React 19 provider and hooks backed by useSyncExternalStore. Mutations and hot-redeploy events automatically increment chainRevision to refresh useBalance and useLocalRead queries.',
    code: `import { useAccount, useBalance, useSendTransaction, ConnectButton }
  from "@pactbox/react";
import { Transaction, capability } from "@pactbox/wasm";

export function TransferCard() {
  const { address, publicKey } = useAccount();
  const { balance } = useBalance({ account: address });
  const { send, status, requestKey } = useSendTransaction();

  const onSend = () => send(
    Transaction.exec(\`(coin.transfer "\${address}" "bob" 1.0)\`)
      .signer(publicKey!, [
        capability("coin.GAS"),
        capability("coin.TRANSFER", address, "bob", { decimal: "1.0" }),
      ])
  );

  return <><ConnectButton /><p>{balance} KDA ({status} · {requestKey})</p></>;
}`,
    footerNote: 'PactProvider · useAccount · useBalance · useLocalRead · useSendTransaction · useCrossChainTransfer',
    docLabel: 'React SDK Guide',
    docHref: '/sdk/react',
  },
  {
    id: 'wallets',
    label: 'wallet-ui',
    badge: 'Shadow DOM · 6 Themes',
    filename: 'wallets.ts',
    language: 'ts',
    summary:
      'Zero-CSS-leak Shadow DOM modal and button components with 6 built-in theme presets (default, midnight, kadena, emerald, violet, minimal) and adapters for Ecko, Chainweaver, WalletConnect, Magic, and Dev Wallet.',
    code: `import { eckoWallet } from "@pactbox/wallet-ecko";
import { chainweaverWallet } from "@pactbox/wallet-chainweaver";
import { walletConnectWallet } from "@pactbox/wallet-walletconnect";
import { magicWallet } from "@pactbox/wallet-magic";
import { devWalletAdapter } from "@pactbox/wallet-dev";
import type { DevWallet } from "@pactbox/dev-wallet";

export const createWallets = (devWallet: DevWallet) => [
  eckoWallet(),
  chainweaverWallet(),
  walletConnectWallet({ projectId: process.env.WC_ID! }),
  magicWallet({ apiKey: process.env.MAGIC_KEY! }),
  devWalletAdapter(devWallet),
];`,
    footerNote: 'Shadow DOM isolation · 6 theme presets · Ed25519 + SLH-DSA q: account support',
    docLabel: 'Wallets & Shadow DOM UI',
    docHref: '/sdk/wallets',
  },
  {
    id: 'unplugin',
    label: 'unplugin',
    badge: '5 Bundlers',
    filename: 'bundlers.ts',
    language: 'ts',
    summary:
      'Drop-in plugins for Vite, Rsbuild, Next.js (Turbopack + webpack), Rspack, and webpack. Auto-spawns pact dev, exposes virtual:pactbox/network, hot-redeploys contracts, and scans production builds to block dev secret leaks.',
    code: `// Vite / Rspack / webpack -> pactbox()
import { pactbox } from "@pactbox/unplugin/vite";

// Rsbuild -> pluginPactbox()
import { pluginPactbox } from "@pactbox/unplugin/rsbuild";

// Next.js (Turbopack + webpack) -> withPactbox()
import { withPactbox } from "@pactbox/unplugin/next";

export default withPactbox({ reactStrictMode: true });`,
    footerNote: 'Supported: Vite · Rsbuild (pluginPactbox) · Next.js · Rspack · webpack',
    docLabel: 'Bundler Plugins Guide',
    docHref: '/sdk/bundlers',
  },
  {
    id: 'testing',
    label: 'vitest & rstest',
    badge: 'Isolated Fixtures',
    filename: 'escrow.test.ts',
    language: 'ts',
    summary:
      'First-class JavaScript test harnesses for Vitest (@pactbox/vitest) and Rstest (@pactbox/rstest) with cached snapshot fixtures and Pact-aware assertion matchers.',
    code: `import { describe, test, expect, defineFixture } from "@pactbox/vitest";
import { escrow } from "../src/pact/index.js";

const escrowFixture = defineFixture("escrow", async ({ client, accounts }) => {
  const [desc] = await client.send(openEscrow(accounts.alice, accounts.bob));
  const res = await client.listen<string>(desc);
  return res.result.status === "success" ? res.result.data : "";
});

describe("escrow defpact", () => {
  test("releases buyer KDA to seller on step 1", async ({ client, accounts, snapshot }) => {
    const pactId = await snapshot.loadFixture(escrowFixture);
    const [desc] = await client.send(releaseEscrow(accounts.alice, pactId));
    const res = await client.listen(desc);
    expect(res).toSucceed();
    expect(res).toEmit(escrow.event.ESCROW_RELEASED);
  });
});`,
    footerNote: 'Works identically with @pactbox/vitest and @pactbox/rstest',
    docLabel: 'JS Test Runners Guide',
    docHref: '/sdk/testing-sdk',
  },
];

export const INSPECTOR_TABS: readonly InspectorTab[] = [
  {
    id: 'verify',
    label: 'Formal Verification',
    badge: '@model · Z3 / cvc5',
    filename: 'pact/ledger.pact',
    language: 'pact',
    code: `(module ledger GOVERNANCE
  @model [
    (defproperty sum-conserved ()
      (= (column-delta accounts 'balance) 0.0))
    (defproperty guard-enforced (from:string)
      (when (row-written accounts from)
        (row-enforced accounts 'guard from)))
  ]
  (defun transfer:string (from:string to:string amt:decimal)
    @model [(property (sum-conserved))
            (property (guard-enforced from))]
    (with-capability (TRANSFER from to amt)
      (debit from amt)
      (credit to amt))))`,
  },
  {
    id: 'zk',
    label: 'Multi-Target ZK & Midnight',
    badge: 'Groth16 · MoonIr',
    filename: 'pact/shielded.pact',
    language: 'pact',
    code: `(module shielded-vote GOVERNANCE
  @model [(targets ["kadena-zk" "midnight"])]
  (defcap GOVERNANCE () true)

  (defun cast-ballot:integer (choice:integer)
    @model [(zk)]
    (let ((nullifier:integer (zk.witness 'voter-secret)))
      (enforce (or (= choice 0) (= choice 1)) "Binary vote")
      (let ((tag (zk.disclose (hash-poseidon nullifier choice))))
        (insert ballots (int-to-str 10 tag) { 'choice: choice })
        tag))))`,
  },
  {
    id: 'pq-gas',
    label: 'Post-Quantum & Gas Profiling',
    badge: 'SLH-DSA · Gas & Cov',
    filename: 'pq-profile.sh',
    language: 'bash',
    code: `# Generate NIST FIPS 205 SLH-DSA-SHA2-128s keypair (q: principal)
pact keygen --scheme SLH-DSA-SHA2-128s

# Run .repl tests with per-step gas model and line coverage report
pact test pact/vault.repl --gas-report --coverage

# Boot local devnet with Chainweb33 post-quantum fork from genesis
pact devnet start --post-quantum --indexer`,
  },
];

export const BENCHMARK_ROWS: readonly BenchmarkRow[] = [
  {
    label: 'marmalade-mint',
    note: 'Marmalade v2 ledger mint with MINT cap & policy manager',
    oursUs: 68.1,
    refUs: 1683.0,
    oursDisplay: '68.1 µs',
    refDisplay: '1,683.0 µs',
    ratioBadge: '23.7× faster',
    throughput: '23,575 batched ops/s',
  },
  {
    label: 'marmalade-transfer',
    note: 'Marmalade v2 ledger transfer between k: accounts',
    oursUs: 75.4,
    refUs: 1735.6,
    oursDisplay: '75.4 µs',
    refDisplay: '1,735.6 µs',
    ratioBadge: '22.0× faster',
    throughput: '20,698 batched ops/s',
  },
  {
    label: 'coin-balance',
    note: 'coin.get-balance read query through /local',
    oursUs: 23.6,
    refUs: 386.6,
    oursDisplay: '23.6 µs',
    refDisplay: '386.6 µs',
    ratioBadge: '16.3× faster',
    throughput: '38,793 ops/s',
  },
  {
    label: 'deploy-coin',
    note: 'Full coin-v5 module parse, lower, check, and deploy',
    oursUs: 352.3,
    refUs: 2596.1,
    oursDisplay: '352.3 µs',
    refDisplay: '2,596.1 µs',
    ratioBadge: '8.4× faster',
    throughput: '2,785 deploys/s',
  },
  {
    label: 'coin-transfer',
    note: 'Signed Ed25519 coin.transfer scoped to coin.TRANSFER',
    oursUs: 58.2,
    refUs: 471.3,
    oursDisplay: '58.2 µs',
    refDisplay: '471.3 µs',
    ratioBadge: '7.7× faster',
    throughput: '29,224 batched ops/s',
  },
];

export const PARITY_GUARANTEES: readonly ParityGuarantee[] = [
  {
    title: 'Differential Conformance Suite',
    detail:
      '62/62 official pact-tests (1,387 expectations) plus 20,000-case num-fuzz differential checks against Pact 5.4.1.',
  },
  {
    title: 'Deterministic Consensus Paths',
    detail:
      'Zero HashMap iteration, zero floats, and zero platform-sized integers anywhere on consensus or VM execution paths.',
  },
  {
    title: 'Byte-Identical Chainweb Formats',
    detail:
      'mainnet01, testnet04, testnet06, and development match chainweb-node 3.2.1 headers, payloads, tx-log hashes, and REST codecs.',
  },
  {
    title: 'Compiled Evaluator + Module Cache',
    detail:
      'Frame-slot compiled trees, prepared SQLite QPSG statements, mimalloc, and PGO deliver 6–32 MiB peak RSS vs 73–339 MiB.',
  },
];

export const CHAINWEB_CARDS: readonly ChainwebCard[] = [
  {
    id: 'node',
    binary: 'pactbox-chainweb-node',
    badge: 'RocksDB 10.4.2',
    title: 'Multi-Chain Validating Node',
    summary:
      'Follows cuts over pinned-peer-ID TLS, validates and mines multi-chain blocks, handles reorgs, and imports Haskell SQLite snapshots cleanly.',
    specs: [
      'RocksDB 10.4.2 blocks/ & chain-<id>/ stores',
      'Haskell SQLite snapshot import',
      '2 ms hardlink Checkpoint backups',
      'P2P & Service REST parity with 3.2.1',
    ],
    command:
      'pactbox-chainweb-node run --chainweb-version mainnet01 --database-directory /var/lib/chainweb',
    href: '/chainweb/node',
    linkLabel: 'Node Operations Guide',
  },
  {
    id: 'hybrid-evm',
    binary: 'pactbox-chainweb-reth',
    badge: 'Pact + EVM · reth v2.12.1',
    title: 'Hybrid Pact & EVM Execution',
    summary:
      'Braids 20 Pact chains with native EVM chains powered by embedded stock reth v2.12.1, full JSON-RPC 2.0, and trustless cross-chain SPV proofs.',
    specs: [
      '21-field Prague EVM header & RLP/SPV codecs',
      '0x420 SHA-512/256 precompile for Pact SPV',
      'Pure-Rust wasm EVM simulator + JSON-RPC 2.0',
      'Engine API HTTP+JWT client or embedded reth',
    ],
    command: 'pact devnet start --evm --post-quantum',
    href: '/chainweb/revolution-evm',
    linkLabel: 'Hybrid Pact & EVM Guide',
  },
  {
    id: 'miner',
    binary: 'pactbox-chainweb-miner',
    badge: 'CPU · WGSL GPU · Stratum',
    title: 'High-Throughput Miner',
    summary:
      'Standalone Chainweb mining client supporting multi-core CPU threads, cross-platform wgpu/WGSL GPU kernels, and Stratum ASIC pools.',
    specs: [
      'Blake2s-256 midstate + multi-lane final block',
      'Cross-platform wgpu / WGSL GPU kernel',
      'Stratum server for ASIC mining rigs',
      'Direct Chainweb mining work/solve wire API',
    ],
    command:
      'pactbox-chainweb-miner --node 127.0.0.1:1848 --worker gpu --public-key <pubkey>',
    href: '/chainweb/miner',
    linkLabel: 'Miner Configuration',
  },
  {
    id: 'indexer',
    binary: 'pactbox-chainweb-indexer',
    badge: 'GraphQL + REST · FTS5',
    title: 'Canonical GraphQL Indexer',
    summary:
      'Indexes canonical blocks, transactions, transfers, and events into SQLite WAL with FTS5 search, GraphQL subscriptions, and chainweb-data REST.',
    specs: [
      'SQLite WAL + FTS5 full-text search',
      '26 async-graphql queries & 5 subscriptions',
      'chainweb-data compatible REST endpoints',
      'Circulating supply & genesis release tracking',
    ],
    command:
      'pactbox-chainweb-indexer --chainweb-version mainnet01 --node http://127.0.0.1:1848 --indexer-database ./indexer.sqlite --service-port 3000',
    href: '/chainweb/indexer',
    linkLabel: 'Indexer & GraphQL API',
  },
];
