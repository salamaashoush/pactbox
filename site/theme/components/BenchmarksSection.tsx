import { Link } from '@rspress/core/theme';
import { BENCHMARK_ROWS, PARITY_GUARANTEES } from '../data/landingData';

export function BenchmarksSection() {
  return (
    <section className="kda-section" id="benchmarks">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">Measured Server Performance</span>
          <h2 className="kda-section-title">
            7.7× to 23.7× faster end-to-end. Exact Pact 5.4.1 parity.
          </h2>
          <p className="kda-section-desc">
            Driven through the exact same HTTP/1.1 client with identical signed
            commands, signature verification, in-memory SQLite storage, and
            result encoding — measured with PGO on Apple M5 Max against the
            Haskell <code>pact 5.4.1</code> reference binary.
          </p>
        </div>

        <div className="kda-bench-split">
          {/* Left: Measured Bar Chart */}
          <div className="kda-bench-panel">
            <div className="kda-bench-head">
              <div>
                <div className="kda-bench-panel-title">
                  Server Path Latency (p50, lower is better)
                </div>
                <div className="kda-bench-panel-sub">
                  kda-pact-bench · PGO release vs pact-5.4.1
                </div>
              </div>

              <div className="kda-bench-legend" aria-hidden="true">
                <span className="kda-legend-item">
                  <span className="kda-legend-swatch is-ours" />
                  kadena-rs (PGO)
                </span>
                <span className="kda-legend-item">
                  <span className="kda-legend-swatch is-ref" />
                  Pact 5.4.1
                </span>
              </div>
            </div>

            <div className="kda-bench-rows">
              {BENCHMARK_ROWS.map((row) => {
                const maxVal = Math.max(row.oursUs, row.refUs);
                const oursPct = Math.max(
                  4,
                  Math.round((row.oursUs / maxVal) * 100),
                );
                const refPct = Math.max(
                  4,
                  Math.round((row.refUs / maxVal) * 100),
                );

                return (
                  <div key={row.label} className="kda-bench-row">
                    <div className="kda-bench-row-top">
                      <div>
                        <div className="kda-bench-label">{row.label}</div>
                        <div className="kda-bench-note">
                          {row.note} · <span>{row.throughput}</span>
                        </div>
                      </div>
                      <span className="kda-bench-ratio">{row.ratioBadge}</span>
                    </div>

                    <div className="kda-bench-bars">
                      <div className="kda-bar-track">
                        <span className="kda-bar-name">kadena-rs</span>
                        <div className="kda-bar-rail">
                          <div
                            className="kda-bar-fill is-ours"
                            style={{ width: `${oursPct}%` }}
                          />
                        </div>
                        <span className="kda-bar-val is-ours">
                          {row.oursDisplay}
                        </span>
                      </div>

                      <div className="kda-bar-track">
                        <span className="kda-bar-name">Pact 5.4.1</span>
                        <div className="kda-bar-rail">
                          <div
                            className="kda-bar-fill is-ref"
                            style={{ width: `${refPct}%` }}
                          />
                        </div>
                        <span className="kda-bar-val">{row.refDisplay}</span>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>

            <p className="kda-bench-footnote">
              Measured on Apple M5 Max (18-core, 48 GiB) with{' '}
              <code>just pgo</code> (fat LTO + profile-guided optimization +
              mimalloc) vs official arm64 <code>pact 5.4.1</code>. Speed-up
              badges quote clean-load reference ratios (7.7×–23.7×) from{' '}
              <code>docs/performance.md</code>.
            </p>
          </div>

          {/* Right: Built for Parity, Engineered for Speed Card */}
          <aside className="kda-parity-card">
            <div className="kda-parity-head">
              <span className="kda-eyebrow">
                Built for Parity, Engineered for Speed
              </span>
              <h3 className="kda-parity-title">
                Observable behaviour matched down to error text, gas, and log
                hashes.
              </h3>
            </div>

            <ul className="kda-parity-list">
              {PARITY_GUARANTEES.map((item) => (
                <li key={item.title}>
                  <span className="kda-check-mark" aria-hidden="true">
                    ✓
                  </span>
                  <span>
                    <strong>{item.title}</strong> — {item.detail}
                  </span>
                </li>
              ))}
            </ul>

            <div className="kda-parity-footer">
              <Link href="/reference/architecture" className="kda-inline-link">
                Inspect full benchmark &amp; parity methodology
                <span aria-hidden="true">→</span>
              </Link>
            </div>
          </aside>
        </div>
      </div>
    </section>
  );
}
