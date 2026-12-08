import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';

export function FinalCtaFooter() {
  const logoSrc = withBase('/logo.svg');
  const llmsUrl = withBase('/llms.txt');
  const playgroundUrl = withBase('/playground/');

  return (
    <div className="kda-closing">
      <section className="kda-cta-section" aria-label="Get started">
        <div className="kda-container">
          <div className="kda-cta-box">
            <div className="kda-cta-copy">
              <span className="kda-eyebrow">Ready to Build with PactBox</span>
              <h2 className="kda-cta-title">
                Ship Pact 5 &amp; Chainweb at Rust speed.
              </h2>
              <p className="kda-cta-desc">
                Install <code>pact</code> via <code>pactup</code>, launch the
                zero-install Browser Playground, or run production Chainweb
                nodes — with formal verification, ZK targets, TypeScript SDKs,
                and hybrid Pact + EVM infrastructure built right into PactBox.
              </p>
            </div>
            <div className="kda-cta-actions-col">
              <div className="kda-cta-actions">
                <Link
                  href="/getting-started/quickstart"
                  className="kda-btn kda-btn-primary"
                >
                  Get Started in 60s
                  <span aria-hidden="true">→</span>
                </Link>
                <a
                  href={playgroundUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="kda-btn kda-btn-secondary"
                >
                  Try in Playground
                  <span aria-hidden="true">↗</span>
                </a>
              </div>
              <div className="kda-cta-secondary-links">
                <Link
                  href="/tutorials/build-a-todo-dapp"
                  className="kda-inline-link"
                >
                  Tutorials
                  <span aria-hidden="true">→</span>
                </Link>
                <Link href="/chainweb/operators" className="kda-inline-link">
                  Operator Runbook
                  <span aria-hidden="true">→</span>
                </Link>
              </div>
            </div>
          </div>
        </div>
      </section>

      <footer className="kda-footer">
        <div className="kda-container kda-footer-inner">
          <div className="kda-footer-brand">
            <div className="kda-footer-logo-row">
              <img src={logoSrc} alt="PactBox" width={28} height={28} />
              <span className="kda-footer-name">
                pact<span>box</span>
              </span>
            </div>
            <p className="kda-footer-copy">
              BSD-3-Clause · Independent Rust reimplementation for the Kadena /{' '}
              <code>kda-community</code> ecosystem.
            </p>
          </div>

          <nav className="kda-footer-links" aria-label="Footer navigation">
            <Link href="/getting-started/overview" className="kda-footer-link">
              Getting Started
            </Link>
            <Link
              href="/tutorials/build-a-todo-dapp"
              className="kda-footer-link"
            >
              Tutorials
            </Link>
            <a
              href={playgroundUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="kda-footer-link"
            >
              Playground ↗
            </a>
            <Link
              href="/getting-started/templates"
              className="kda-footer-link"
            >
              Starters
            </Link>
            <Link
              href="/pact-guide/formal-verification"
              className="kda-footer-link"
            >
              Verification
            </Link>
            <Link
              href="/pact-guide/multi-target-and-zk"
              className="kda-footer-link"
            >
              ZK &amp; Midnight
            </Link>
            <Link href="/sdk/overview" className="kda-footer-link">
              SDKs &amp; Wallets
            </Link>
            <Link href="/chainweb/operators" className="kda-footer-link">
              Operators
            </Link>
            <Link href="/chainweb/revolution-evm" className="kda-footer-link">
              Multi-Chain EVM
            </Link>
            <Link href="/reference/cli" className="kda-footer-link">
              CLI
            </Link>
            <a
              href={llmsUrl}
              target="_blank"
              rel="noreferrer"
              className="kda-footer-link"
            >
              llms.txt
            </a>
            <a
              href="https://github.com/salamaashoush/pactbox"
              target="_blank"
              rel="noreferrer"
              className="kda-footer-link"
            >
              GitHub
            </a>
          </nav>
        </div>
        <div className="kda-container">
          <p className="kda-footer-notice">
            PactBox is an independent community project and is not affiliated
            with, endorsed by, or sponsored by Kadena LLC. Kadena, Chainweb, and
            Pact are trademarks of their respective owners, used descriptively
            to denote protocol and language compatibility.
          </p>
        </div>
      </footer>
    </div>
  );
}
