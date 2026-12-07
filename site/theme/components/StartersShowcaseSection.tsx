import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { STARTER_TEMPLATES } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const STARTER_IDS = STARTER_TEMPLATES.map((t) => t.id);

export function StartersShowcaseSection() {
  const [activeId, setActiveId] = useState(STARTER_TEMPLATES[2]!.id);
  const cmdCopy = useCopyToClipboard();

  const activeStarter =
    STARTER_TEMPLATES.find((t) => t.id === activeId) ?? STARTER_TEMPLATES[0]!;
  const starterStem = activeStarter.contractFile
    .replace(/^pact\//, '')
    .replace(/\.pact$/, '');

  const tabElId = (id: string) => `kda-starter-tab-${id}`;
  const panelId = 'kda-starter-panel';

  const selectStarter = (id: string) => {
    setActiveId(id);
    cmdCopy.reset();
  };

  return (
    <section className="kda-section" id="starters">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">7 Full-Stack Starters</span>
          <h2 className="kda-section-title">
            Production Pact 5 patterns, zero-drift with the Playground.
          </h2>
          <p className="kda-section-desc">
            Every template ships with audited Pact 5 contracts,{' '}
            <code>.repl</code> and Vitest suites, <code>pact.toml</code>{' '}
            manifests, and React dApp frontends — compiled from the exact same
            sources used by the Browser Playground.
          </p>
        </div>

        <div
          className="kda-starter-grid"
          role="tablist"
          aria-label="Full-stack starter templates"
        >
          {STARTER_TEMPLATES.map((tpl) => {
            const isActive = tpl.id === activeStarter.id;
            return (
              <button
                key={tpl.id}
                id={tabElId(tpl.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={panelId}
                tabIndex={isActive ? 0 : -1}
                className={`kda-starter-pill${isActive ? ' is-active' : ''}`}
                onClick={() => selectStarter(tpl.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    STARTER_IDS,
                    activeStarter.id,
                    selectStarter,
                    tabElId,
                  )
                }
              >
                <span className="kda-starter-pill-top">
                  <span className="kda-starter-name">{tpl.name}</span>
                  <span className="kda-starter-cat">{tpl.category}</span>
                </span>
                <span className="kda-starter-badge">{tpl.badge}</span>
              </button>
            );
          })}
        </div>

        <div
          id={panelId}
          className="kda-starter-detail"
          role="tabpanel"
          aria-labelledby={tabElId(activeStarter.id)}
        >
          <div className="kda-starter-copy">
            <div className="kda-starter-meta">
              <span className="kda-pill-emerald">{activeStarter.badge}</span>
              <span className="kda-pill-cyan">Zero-Drift Playground Parity</span>
            </div>

            <h3 className="kda-starter-title">
              <code>--template {activeStarter.name}</code> ·{' '}
              {activeStarter.category}
            </h3>
            <p className="kda-starter-desc">{activeStarter.summary}</p>

            <ul className="kda-starter-list">
              {activeStarter.highlights.map((line) => (
                <li key={line}>
                  <span className="kda-check-mark" aria-hidden="true">
                    ✓
                  </span>
                  <span>{line}</span>
                </li>
              ))}
            </ul>

            <div className="kda-starter-cmd-bar">
              <div className="kda-starter-cmd-left">
                <span className="kda-install-prompt" aria-hidden="true">
                  $
                </span>
                <code className="kda-install-cmd">{activeStarter.command}</code>
              </div>
              <button
                type="button"
                className={`kda-copy-btn${cmdCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void cmdCopy.copy(activeStarter.command)}
                aria-label={`Copy ${activeStarter.name} scaffold command`}
              >
                {cmdCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div className="kda-surface-links">
              <Link href="/getting-started/templates" className="kda-inline-link">
                Explore all 7 starters
                <span aria-hidden="true">→</span>
              </Link>
              <a
                href={withBase('/playground/')}
                target="_blank"
                rel="noopener noreferrer"
                className="kda-inline-link"
              >
                Try in Playground
                <span aria-hidden="true">↗</span>
              </a>
              <Link
                href="/tutorials/build-a-todo-dapp"
                className="kda-inline-link"
              >
                Follow Todo Tutorial
                <span aria-hidden="true">→</span>
              </Link>
            </div>
          </div>

          <div className="kda-terminal">
            <div className="kda-terminal-bar">
              <div className="kda-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="kda-terminal-file">
                {activeStarter.contractFile}
              </span>
              <span className="kda-terminal-lang">pact</span>
            </div>
            <div className="kda-terminal-body kda-terminal-body-compact">
              <CodeView code={activeStarter.snippet} language="pact" />
            </div>
            <div className="kda-terminal-footer">
              <div className="kda-terminal-out kda-terminal-out-pass">
                ✓ includes {activeStarter.contractFile} · pact/{starterStem}
                .repl · tests/{starterStem}.test.ts
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
