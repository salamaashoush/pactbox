import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { INSPECTOR_TABS, type InspectorTab } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const INSPECTOR_TAB_IDS = INSPECTOR_TABS.map((t) => t.id);

const VERIFY_CHECKS = [
  {
    prop: 'sum-conserved',
    solver: 'Z3 4.13',
    result: 'Proved',
    replay: '—',
    tone: 'pass' as const,
  },
  {
    prop: 'guard-enforced',
    solver: 'Z3 4.13',
    result: 'Proved',
    replay: '—',
    tone: 'pass' as const,
  },
  {
    prop: 'fee-bounded (bug demo)',
    solver: 'cvc5',
    result: 'Counterexample',
    replay: 'Confirmed',
    tone: 'warn' as const,
  },
];

const ZK_CHECKS = [
  {
    stage: 'Taint Analysis',
    detail: 'zk.witness -> hash-poseidon -> zk.disclose',
    status: 'Clean',
    tone: 'pass' as const,
  },
  {
    stage: 'Picus Uniqueness',
    detail: 'Under-constrained R1CS witness audit',
    status: 'Unique',
    tone: 'pass' as const,
  },
  {
    stage: 'kadena-zk Target',
    detail: 'BN254 R1CS + Groth16 Pact verifier',
    status: 'Emitted',
    tone: 'cyan' as const,
  },
  {
    stage: 'midnight Target',
    detail: 'MoonIr lowered via kda-pact-target-midnight',
    status: 'Emitted',
    tone: 'cyan' as const,
  },
];

const PQ_METRICS = [
  { label: 'SLH-DSA-128s Sign', value: '3.15 ms', sub: 'All cores · M5 Max' },
  { label: 'SLH-DSA-128s Verify', value: '49 µs', sub: 'Hardware SHA-256' },
  { label: 'Principal Prefix', value: 'q:', sub: 'NIST FIPS 205' },
];

const GAS_ROWS = [
  { fn: 'vault.withdraw', gas: '1,482 gas', pct: 38, cov: '100% cov' },
  { fn: 'vault.deposit', gas: '1,124 gas', pct: 29, cov: '100% cov' },
  { fn: 'vault.governance', gas: '412 gas', pct: 12, cov: '96% cov' },
];

function InspectorTelemetry({ id }: { id: InspectorTab['id'] }) {
  if (id === 'verify') {
    return (
      <div className="kda-telemetry-panel">
        <div className="kda-telemetry-bar">
          <span className="kda-telemetry-title">
            SMT Verification &amp; VM Replay
          </span>
          <span className="kda-telemetry-pill is-pass">
            Z3 / cvc5 · Concrete VM Replay
          </span>
        </div>

        <div className="kda-telemetry-body">
          <div className="kda-diff-table">
            <div className="kda-diff-row kda-diff-head">
              <span>@model Property</span>
              <span>Solver</span>
              <span>Result</span>
              <span>VM Replay</span>
            </div>
            {VERIFY_CHECKS.map((row) => (
              <div key={row.prop} className="kda-diff-row">
                <span className="kda-diff-field">{row.prop}</span>
                <span className="kda-diff-muted">{row.solver}</span>
                <span
                  className={`kda-badge-${row.tone === 'pass' ? 'ok' : 'warn'}`}
                >
                  {row.result}
                </span>
                <span className="kda-diff-replay">{row.replay}</span>
              </div>
            ))}
          </div>

          <div className="kda-finding-box">
            <div className="kda-finding-top">
              <span className="kda-finding-rule">
                Concrete Counterexample Replay · Confirmed vs Diverged
              </span>
              <span className="kda-badge-ok">Zero False Positives</span>
            </div>
            <p className="kda-finding-text">
              Every SMT counterexample from <code>Z3</code> or <code>cvc5</code>{' '}
              is re-executed directly inside <code>kda-pact-vm</code> and tagged{' '}
              <code>Confirmed</code> when the concrete run breaks the property
              or <code>Diverged</code> when an over-approximation caused it.
            </p>
          </div>
        </div>

        <div className="kda-telemetry-footer">
          <span>kda-pact-verify · SMT-LIB2 export (--smt-dir)</span>
          <span>pact verify --solver z3 | cvc5</span>
        </div>
      </div>
    );
  }

  if (id === 'zk') {
    return (
      <div className="kda-telemetry-panel">
        <div className="kda-telemetry-bar">
          <span className="kda-telemetry-title">
            Multi-Target ZK &amp; Privacy Pipeline
          </span>
          <span className="kda-telemetry-pill is-cyan">
            BN254 Groth16 + Midnight MoonIr
          </span>
        </div>

        <div className="kda-telemetry-body">
          <div className="kda-zk-list">
            {ZK_CHECKS.map((item) => (
              <div key={item.stage} className="kda-zk-row">
                <div>
                  <div className="kda-diff-field">{item.stage}</div>
                  <div className="kda-diff-muted">{item.detail}</div>
                </div>
                <span
                  className={
                    item.tone === 'cyan' ? 'kda-badge-cyan' : 'kda-badge-ok'
                  }
                >
                  {item.status}
                </span>
              </div>
            ))}
          </div>

          <div className="kda-stat-strip">
            <div className="kda-stat-card">
              <span className="kda-stat-k">Circuit IR</span>
              <span className="kda-stat-v">R1CS + ACIR</span>
              <span className="kda-stat-sub">kda-pact-zk-ir</span>
            </div>
            <div className="kda-stat-card">
              <span className="kda-stat-k">L1 Verifier</span>
              <span className="kda-stat-v">Groth16</span>
              <span className="kda-stat-sub">BN254 pairing</span>
            </div>
            <div className="kda-stat-card">
              <span className="kda-stat-k">Midnight</span>
              <span className="kda-stat-v">MoonIr</span>
              <span className="kda-stat-sub">kda-pact-target-midnight</span>
            </div>
          </div>
        </div>

        <div className="kda-telemetry-footer">
          <span>check_target taint &amp; Picus uniqueness audit</span>
          <span>pact build --target kadena-zk | midnight</span>
        </div>
      </div>
    );
  }

  return (
    <div className="kda-telemetry-panel">
      <div className="kda-telemetry-bar">
        <span className="kda-telemetry-title">
          Post-Quantum SLH-DSA &amp; Gas Profile
        </span>
        <span className="kda-telemetry-pill is-amber">
          NIST FIPS 205 · Chainweb33
        </span>
      </div>

      <div className="kda-telemetry-body">
        <div className="kda-stat-strip">
          {PQ_METRICS.map((m) => (
            <div key={m.label} className="kda-stat-card">
              <span className="kda-stat-k">{m.label}</span>
              <span className="kda-stat-v">{m.value}</span>
              <span className="kda-stat-sub">{m.sub}</span>
            </div>
          ))}
        </div>

        <div className="kda-gas-list">
          {GAS_ROWS.map((row) => (
            <div key={row.fn} className="kda-gas-row">
              <span className="kda-diff-field">{row.fn}</span>
              <div className="kda-gas-rail">
                <div
                  className="kda-gas-fill"
                  style={{ width: `${row.pct}%` }}
                />
              </div>
              <span className="kda-gas-val">{row.gas}</span>
              <span className="kda-badge-ok">{row.cov}</span>
            </div>
          ))}
        </div>
      </div>

      <div className="kda-telemetry-footer">
        <span>4-lane SHA-256 hardware kernel · Wasm SIMD128</span>
        <span>Per-step gas table &amp; line coverage</span>
      </div>
    </div>
  );
}

export function InspectorShowcaseSection() {
  const [activeId, setActiveId] = useState<InspectorTab['id']>(
    INSPECTOR_TABS[0]!.id,
  );
  const codeCopy = useCopyToClipboard();

  const activeTab =
    INSPECTOR_TABS.find((t) => t.id === activeId) ?? INSPECTOR_TABS[0]!;

  const tabElId = (id: InspectorTab['id']) => `kda-insp-tab-${id}`;
  const panelId = 'kda-insp-panel';

  const selectTab = (id: InspectorTab['id']) => {
    setActiveId(id);
    codeCopy.reset();
  };

  return (
    <section className="kda-section" id="guarantees">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">Advanced Pact 5 Guarantees</span>
          <h2 className="kda-section-title">
            Prove invariants, compile ZK proofs, and sign post-quantum.
          </h2>
          <p className="kda-section-desc">
            First-class security tooling built straight into the compiler
            pipeline — SMT formal proofs with concrete VM replay, multi-target
            ZK taint auditing, and NIST FIPS 205 SLH-DSA cryptography.
          </p>
        </div>

        <div
          className="kda-insp-tabs"
          role="tablist"
          aria-label="Advanced Pact 5 guarantees"
        >
          {INSPECTOR_TABS.map((tab) => {
            const isActive = tab.id === activeTab.id;
            return (
              <button
                key={tab.id}
                id={tabElId(tab.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={panelId}
                tabIndex={isActive ? 0 : -1}
                className={`kda-insp-tab${isActive ? ' is-active' : ''}`}
                onClick={() => selectTab(tab.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    INSPECTOR_TAB_IDS,
                    activeTab.id,
                    selectTab,
                    tabElId,
                  )
                }
              >
                <span className="kda-insp-tab-label">{tab.label}</span>
                <span className="kda-insp-tab-badge">{tab.badge}</span>
              </button>
            );
          })}
        </div>

        <div
          id={panelId}
          className="kda-insp-split"
          role="tabpanel"
          aria-labelledby={tabElId(activeTab.id)}
        >
          <div className="kda-terminal">
            <div className="kda-terminal-bar">
              <div className="kda-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="kda-terminal-file">{activeTab.filename}</span>
              <button
                type="button"
                className={`kda-copy-btn kda-copy-btn-dark${codeCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void codeCopy.copy(activeTab.code)}
                aria-label="Copy guarantee snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>
            <div className="kda-terminal-subbar">
              <span className="kda-terminal-file">{activeTab.badge}</span>
              <span className="kda-terminal-lang">{activeTab.language}</span>
            </div>
            <div className="kda-terminal-body kda-terminal-body-compact">
              <CodeView code={activeTab.code} language={activeTab.language} />
            </div>
          </div>

          <InspectorTelemetry id={activeTab.id} />
        </div>

        <div className="kda-arch-footer">
          <Link href="/pact-guide/formal-verification" className="kda-inline-link">
            Formal Verification (@model)
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/pact-guide/multi-target-and-zk" className="kda-inline-link">
            Multi-Target ZK &amp; Midnight
            <span aria-hidden="true">→</span>
          </Link>
          <Link
            href="/pact-guide/language-and-capabilities"
            className="kda-inline-link"
          >
            Capabilities &amp; Post-Quantum SLH-DSA
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
