import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { HERO_CODE_TABS, INSTALL_METHODS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const INSTALL_IDS = INSTALL_METHODS.map((m) => m.id);
const CODE_TAB_IDS = HERO_CODE_TABS.map((t) => t.id);

export function HeroSection() {
  const [installId, setInstallId] = useState(INSTALL_METHODS[0]!.id);
  const [codeTabId, setCodeTabId] = useState(HERO_CODE_TABS[0]!.id);

  const installCopy = useCopyToClipboard();
  const codeCopy = useCopyToClipboard();

  const activeInstall =
    INSTALL_METHODS.find((m) => m.id === installId) ?? INSTALL_METHODS[0]!;
  const activeTab =
    HERO_CODE_TABS.find((t) => t.id === codeTabId) ?? HERO_CODE_TABS[0]!;

  const installTabElId = (id: string) => `kda-install-tab-${id}`;
  const codeTabElId = (id: string) => `kda-hero-tab-${id}`;

  const selectInstall = (id: string) => {
    setInstallId(id);
    installCopy.reset();
  };

  const selectCodeTab = (id: string) => {
    setCodeTabId(id);
    codeCopy.reset();
  };

  return (
    <section className="kda-hero" aria-label="Introduction">
      <div className="kda-hero-backdrop" aria-hidden="true">
        <div className="kda-hero-glow-emerald" />
        <div className="kda-hero-glow-cyan" />
        <div className="kda-hero-grid" />
      </div>

      <div className="kda-container kda-hero-inner">
        {/* Left Column — Editorial Pitch, CTAs & Install Bar */}
        <div className="kda-hero-copy">
          <Link href="/reference/architecture" className="kda-status-pill">
            <span className="kda-status-dot" aria-hidden="true" />
            <span>
              PACT 5 · 54 RUST CRATES · REVOLUTION EVM · POST-QUANTUM SLH-DSA
            </span>
          </Link>

          <h1 className="kda-hero-title">
            Pact 5 &amp; Chainweb,
            <br />
            <span className="kda-hero-title-accent">forged in Rust.</span>
          </h1>

          <p className="kda-hero-lead">
            The complete, production-grade Rust platform for Kadena: a
            7.7–23.7× faster Pact 5 compiler &amp; VM, formal SMT verification,
            BN254 Groth16 &amp; Midnight ZK targets, post-quantum SLH-DSA,
            TypeScript/React/Shadow DOM wallets, a zero-install Browser
            Playground, and 98-chain Chainweb + Revolution EVM infrastructure.
          </p>

          <div className="kda-hero-actions">
            <Link
              href="/getting-started/quickstart"
              className="kda-btn kda-btn-primary"
            >
              Get Started in 60s
              <span aria-hidden="true">→</span>
            </Link>
            <a
              href={withBase('/playground/')}
              target="_blank"
              rel="noopener noreferrer"
              className="kda-btn kda-btn-secondary"
            >
              Try Playground
              <span aria-hidden="true">↗</span>
            </a>
            <Link
              href="/tutorials/build-a-todo-dapp"
              className="kda-btn kda-btn-ghost"
            >
              Tutorials
              <span aria-hidden="true">→</span>
            </Link>
          </div>

          {/* Tabbed Install Bar */}
          <div className="kda-install-box">
            <div className="kda-install-header">
              <div
                className="kda-install-tabs"
                role="tablist"
                aria-label="Install method"
              >
                {INSTALL_METHODS.map((method) => {
                  const isActive = method.id === activeInstall.id;
                  return (
                    <button
                      key={method.id}
                      id={installTabElId(method.id)}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      aria-controls="kda-install-panel"
                      tabIndex={isActive ? 0 : -1}
                      className={`kda-install-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectInstall(method.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          INSTALL_IDS,
                          activeInstall.id,
                          selectInstall,
                          installTabElId,
                        )
                      }
                    >
                      {method.label}
                    </button>
                  );
                })}
              </div>
              <button
                type="button"
                className={`kda-copy-btn${installCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void installCopy.copy(activeInstall.command)}
                aria-label="Copy install command"
              >
                {installCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>
            <div
              id="kda-install-panel"
              role="tabpanel"
              aria-labelledby={installTabElId(activeInstall.id)}
            >
              <div className="kda-install-cmd-row">
                <span className="kda-install-prompt" aria-hidden="true">
                  $
                </span>
                <code className="kda-install-cmd">{activeInstall.command}</code>
              </div>
              <div className="kda-install-note">{activeInstall.note}</div>
            </div>
          </div>
        </div>

        {/* Right Column — Always-Dark Forged Terminal Switcher */}
        <div className="kda-hero-terminal-wrap">
          <div className="kda-terminal kda-terminal-hero">
            <div className="kda-terminal-bar">
              <div className="kda-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>

              <div
                className="kda-terminal-tabs"
                role="tablist"
                aria-label="Interactive code examples"
              >
                {HERO_CODE_TABS.map((tab) => {
                  const isActive = tab.id === activeTab.id;
                  return (
                    <button
                      key={tab.id}
                      id={codeTabElId(tab.id)}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      aria-controls="kda-hero-code-panel"
                      tabIndex={isActive ? 0 : -1}
                      className={`kda-terminal-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectCodeTab(tab.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          CODE_TAB_IDS,
                          activeTab.id,
                          selectCodeTab,
                          codeTabElId,
                        )
                      }
                    >
                      {tab.label}
                    </button>
                  );
                })}
              </div>

              <button
                type="button"
                className={`kda-copy-btn kda-copy-btn-dark${codeCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void codeCopy.copy(activeTab.code)}
                aria-label="Copy code snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div
              id="kda-hero-code-panel"
              role="tabpanel"
              aria-labelledby={codeTabElId(activeTab.id)}
            >
              <div className="kda-terminal-subbar">
                <span className="kda-terminal-file">{activeTab.filename}</span>
                <span className="kda-terminal-lang">{activeTab.language}</span>
              </div>

              <div className="kda-terminal-body">
                <CodeView code={activeTab.code} language={activeTab.language} />
              </div>

              <div className="kda-terminal-footer">
                <div className="kda-terminal-runline">
                  <span className="kda-terminal-prompt" aria-hidden="true">
                    $
                  </span>
                  <span>{activeTab.terminalCmd}</span>
                </div>
                {activeTab.terminalLines.map((line) => (
                  <div
                    key={line.text}
                    className={`kda-terminal-out kda-terminal-out-${line.tone ?? 'muted'}`}
                  >
                    {line.text}
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
