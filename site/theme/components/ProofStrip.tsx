import { PROOF_METRICS } from '../data/landingData';

export function ProofStrip() {
  return (
    <section className="kda-proof" aria-label="Platform metrics">
      <div className="kda-container">
        <div className="kda-proof-grid">
          {PROOF_METRICS.map((metric) => (
            <div key={metric.label} className="kda-proof-cell">
              <div className="kda-proof-value">{metric.value}</div>
              <div className="kda-proof-label">{metric.label}</div>
              <p className="kda-proof-detail">{metric.detail}</p>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
