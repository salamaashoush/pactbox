import { Link } from '@rspress/core/theme';
import { CHAINWEB_CARDS } from '../data/landingData';

export function ChainwebRevolutionSection() {
  return (
    <section className="kda-section kda-section-alt" id="chainweb">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">Chainweb &amp; Revolution EVM</span>
          <h2 className="kda-section-title">
            Complete multi-chain node, EVM, mining, and indexing stack.
          </h2>
          <p className="kda-section-desc">
            Four production Rust binaries — keeping <code>mainnet01</code>,{' '}
            <code>testnet04</code>, <code>testnet06</code>, and{' '}
            <code>development</code> byte-identical to Chainweb 3.2.1 while
            scaling to 98-chain Revolution EVM with embedded{' '}
            <code>reth v2.11.0</code>.
          </p>
        </div>

        <div className="kda-cw-grid">
          {CHAINWEB_CARDS.map((card) => (
            <article key={card.id} className="kda-cw-card">
              <div className="kda-cw-card-top">
                <code className="kda-cw-binary">{card.binary}</code>
                <span className="kda-cw-badge">{card.badge}</span>
              </div>

              <h3 className="kda-cw-title">{card.title}</h3>
              <p className="kda-cw-summary">{card.summary}</p>

              <ul className="kda-cw-specs">
                {card.specs.map((spec) => (
                  <li key={spec}>
                    <span className="kda-cw-dot" aria-hidden="true" />
                    <span>{spec}</span>
                  </li>
                ))}
              </ul>

              <div className="kda-cw-cmd">
                <span className="kda-terminal-prompt" aria-hidden="true">
                  $
                </span>
                <code>{card.command}</code>
              </div>

              <div className="kda-cw-foot">
                <Link href={card.href} className="kda-inline-link">
                  {card.linkLabel}
                  <span aria-hidden="true">→</span>
                </Link>
              </div>
            </article>
          ))}
        </div>
        <div className="kda-arch-footer">
          <Link href="/chainweb/operators" className="kda-inline-link">
            Production Operator Runbook
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/chainweb/revolution-evm" className="kda-inline-link">
            Revolution EVM 98-Chain Spec
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/chainweb/node" className="kda-inline-link">
            Node &amp; Snapshot Migration
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
