import { Link } from '@rspress/core/theme';

const TOP_SURFACES = [
  { label: 'pact CLI & pactup', sub: '30 subcommands · REPL · deploy' },
  { label: 'Pact LSP & Formatter', sub: '199 builtin docs · diagnostics' },
  { label: 'TypeScript & Wallet SDKs', sub: '@pact-toolbox/* · 297 KB wasm' },
  { label: 'Browser Playground', sub: '7 starters · ZK & EVM workers' },
];

const CORE_ENGINE_STAGES = [
  'Syntax & Lexer',
  'IR & Name Resolution',
  'Typecheck & Interface',
  'Compiled VM & Gas',
  'Formal Verify (Z3/cvc5)',
  'ZK IR & Target Taint',
];

const BOTTOM_TARGETS = [
  {
    name: '20-Chain Pact',
    badge: 'L1 Parity',
    detail: 'mainnet01 · testnet04 · testnet06 · development',
    accent: 'emerald' as const,
  },
  {
    name: '98-Chain Revolution EVM',
    badge: 'reth v2.11.0',
    detail: 'evm-development & evm-testnet · 0x420 SPV precompile',
    accent: 'cyan' as const,
  },
  {
    name: 'BN254 Groth16 & Midnight',
    badge: 'Multi-Target ZK',
    detail: 'R1CS / ACIR Pact verifier & Midnight MoonIr',
    accent: 'cyan' as const,
  },
  {
    name: 'Miner & Indexer',
    badge: 'Operations',
    detail: 'CPU/WGSL/Stratum miner · GraphQL + FTS5 indexer',
    accent: 'amber' as const,
  },
];

export function ArchitectureDiagram() {
  return (
    <section className="kda-section kda-section-alt" id="architecture">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">One Implementation Per Concern</span>
          <h2 className="kda-section-title">
            54 Rust crates. Zero shadow parsers. One source of truth.
          </h2>
          <p className="kda-section-desc">
            Every developer surface flows into one Rust 2024 compiler, VM, and
            cryptography core — targeting 20-chain Pact, 98-chain Revolution EVM
            with embedded <code>reth v2.11.0</code>, BN254 Groth16, Midnight{' '}
            <code>MoonIr</code>, and production Chainweb infrastructure.
          </p>
        </div>

        <div className="kda-arch-shell">
          {/* Tier 1: Developer Surfaces */}
          <div className="kda-arch-tier-label">01 · Developer Surfaces</div>
          <div className="kda-arch-tier kda-arch-tier-top">
            {TOP_SURFACES.map((node) => (
              <div key={node.label} className="kda-arch-node">
                <div className="kda-arch-node-title">{node.label}</div>
                <div className="kda-arch-node-sub">{node.sub}</div>
              </div>
            ))}
          </div>

          {/* Converging Animated Braided SVG Connectors */}
          <div className="kda-arch-connectors" aria-hidden="true">
            <svg
              viewBox="0 0 1000 58"
              preserveAspectRatio="none"
              className="kda-arch-svg"
              aria-hidden="true"
            >
              <title>Surfaces converging into the kadena-rs Core Rust Engine</title>
              <path
                d="M 125 0 C 125 32, 455 22, 455 58"
                className="kda-arch-path"
              />
              <path
                d="M 375 0 C 375 28, 485 24, 485 58"
                className="kda-arch-path"
              />
              <path
                d="M 625 0 C 625 28, 515 24, 515 58"
                className="kda-arch-path"
              />
              <path
                d="M 875 0 C 875 32, 545 22, 545 58"
                className="kda-arch-path"
              />
              <path
                d="M 125 0 C 125 32, 455 22, 455 58"
                className="kda-arch-pulse is-emerald"
              />
              <path
                d="M 375 0 C 375 28, 485 24, 485 58"
                className="kda-arch-pulse is-cyan kda-arch-pulse-d1"
              />
              <path
                d="M 625 0 C 625 28, 515 24, 515 58"
                className="kda-arch-pulse is-emerald kda-arch-pulse-d2"
              />
              <path
                d="M 875 0 C 875 32, 545 22, 545 58"
                className="kda-arch-pulse is-cyan kda-arch-pulse-d3"
              />
            </svg>
          </div>

          {/* Tier 2: Core Rust Engine */}
          <div className="kda-arch-core">
            <div className="kda-arch-core-head">
              <span className="kda-arch-core-tag">02 · CORE RUST ENGINE</span>
              <h3 className="kda-arch-core-title">
                <code>kda-pact-*</code> &amp; <code>kda-chainweb-*</code>{' '}
                Deterministic Pipeline
              </h3>
              <p className="kda-arch-core-sub">
                Shared Blake2b/2s, Ed25519 &amp; SLH-DSA crypto, CBOR storage
                codecs, exact big-decimal arithmetic, and compiled frame-slot VM
                with zero HashMap iteration or floats on consensus paths.
              </p>
            </div>
            <div className="kda-arch-pills">
              {CORE_ENGINE_STAGES.map((stage) => (
                <span key={stage} className="kda-arch-pill">
                  {stage}
                </span>
              ))}
            </div>
          </div>

          {/* Diverging Animated Braided SVG Connectors */}
          <div className="kda-arch-connectors" aria-hidden="true">
            <svg
              viewBox="0 0 1000 58"
              preserveAspectRatio="none"
              className="kda-arch-svg"
              aria-hidden="true"
            >
              <title>Core Rust Engine targeting Chainweb, EVM, ZK, and Indexer</title>
              <path
                d="M 455 0 C 455 32, 125 22, 125 58"
                className="kda-arch-path"
              />
              <path
                d="M 485 0 C 485 28, 375 24, 375 58"
                className="kda-arch-path"
              />
              <path
                d="M 515 0 C 515 28, 625 24, 625 58"
                className="kda-arch-path"
              />
              <path
                d="M 545 0 C 545 32, 875 22, 875 58"
                className="kda-arch-path"
              />
              <path
                d="M 455 0 C 455 32, 125 22, 125 58"
                className="kda-arch-pulse is-emerald"
              />
              <path
                d="M 485 0 C 485 28, 375 24, 375 58"
                className="kda-arch-pulse is-cyan kda-arch-pulse-d1"
              />
              <path
                d="M 515 0 C 515 28, 625 24, 625 58"
                className="kda-arch-pulse is-cyan kda-arch-pulse-d2"
              />
              <path
                d="M 545 0 C 545 32, 875 22, 875 58"
                className="kda-arch-pulse is-emerald kda-arch-pulse-d3"
              />
            </svg>
          </div>

          {/* Tier 3: Chainweb & Execution Targets */}
          <div className="kda-arch-tier-label">03 · Chainweb &amp; Targets</div>
          <div className="kda-arch-tier kda-arch-tier-bottom">
            {BOTTOM_TARGETS.map((target) => (
              <div
                key={target.name}
                className={`kda-arch-target is-${target.accent}`}
              >
                <div className="kda-arch-target-top">
                  <span className="kda-arch-target-name">{target.name}</span>
                  <span className="kda-arch-target-badge">{target.badge}</span>
                </div>
                <p className="kda-arch-target-detail">{target.detail}</p>
              </div>
            ))}
          </div>
        </div>

        <div className="kda-arch-footer">
          <Link href="/reference/architecture" className="kda-inline-link">
            Read Architecture &amp; Benchmarks
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/chainweb/revolution-evm" className="kda-inline-link">
            Explore Revolution EVM 98-Chain Graph
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
