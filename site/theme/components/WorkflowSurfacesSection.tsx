import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { WORKFLOW_SURFACES } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const SURFACE_IDS = WORKFLOW_SURFACES.map((s) => s.id);

export function WorkflowSurfacesSection() {
  const [activeId, setActiveId] = useState(WORKFLOW_SURFACES[0]!.id);
  const codeCopy = useCopyToClipboard();

  const activeSurface =
    WORKFLOW_SURFACES.find((s) => s.id === activeId) ?? WORKFLOW_SURFACES[0]!;

  const tabElId = (id: string) => `kda-surface-tab-${id}`;
  const panelId = 'kda-surface-panel';

  const selectSurface = (id: string) => {
    setActiveId(id);
    codeCopy.reset();
  };

  return (
    <section className="kda-section" id="workflows">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">Four Unified Surfaces</span>
          <h2 className="kda-section-title">
            Every layer of Kadena, compiled from one workspace.
          </h2>
          <p className="kda-section-desc">
            The same Rust compiler, VM, and crypto engine powers the{' '}
            <code>pact</code> CLI, TypeScript &amp; React SDKs, browser
            Playground, and production Chainweb + Revolution EVM nodes.
          </p>
        </div>

        <div
          className="kda-surface-selectors"
          role="tablist"
          aria-label="kadena-rs platform surfaces"
        >
          {WORKFLOW_SURFACES.map((item) => {
            const isActive = item.id === activeSurface.id;
            return (
              <button
                key={item.id}
                id={tabElId(item.id)}
                type="button"
                role="tab"
                aria-selected={isActive}
                aria-controls={panelId}
                tabIndex={isActive ? 0 : -1}
                className={`kda-surface-card${isActive ? ' is-active' : ''}`}
                onClick={() => selectSurface(item.id)}
                onKeyDown={(e) =>
                  handleTabListKeyDown(
                    e,
                    SURFACE_IDS,
                    activeSurface.id,
                    selectSurface,
                    tabElId,
                  )
                }
              >
                <span className="kda-surface-eyebrow">{item.eyebrow}</span>
                <span className="kda-surface-title">{item.title}</span>
                <span className="kda-surface-tagline">{item.tagline}</span>
              </button>
            );
          })}
        </div>

        <div
          id={panelId}
          className="kda-surface-drawer"
          role="tabpanel"
          aria-labelledby={tabElId(activeSurface.id)}
        >
          <div className="kda-surface-info">
            <div>
              <span className="kda-eyebrow">{activeSurface.eyebrow}</span>
              <h3 className="kda-surface-drawer-title">
                {activeSurface.drawerTitle}
              </h3>
              <p className="kda-surface-drawer-desc">
                {activeSurface.description}
              </p>
            </div>

            <div className="kda-highlight-grid">
              {activeSurface.highlights.map((item) => (
                <div key={item.title} className="kda-highlight-card">
                  <div className="kda-highlight-head">
                    <span className="kda-highlight-dot" aria-hidden="true" />
                    <span className="kda-highlight-title">{item.title}</span>
                  </div>
                  <p className="kda-highlight-detail">{item.detail}</p>
                </div>
              ))}
            </div>

            <div className="kda-surface-cli">
              <span className="kda-terminal-prompt" aria-hidden="true">
                $
              </span>
              <code>{activeSurface.cliCommand}</code>
            </div>

            <div className="kda-surface-links">
              {activeSurface.links.map((link) => (
                <Link
                  key={link.href}
                  href={link.href}
                  className="kda-inline-link"
                >
                  {link.label}
                  <span aria-hidden="true">→</span>
                </Link>
              ))}
            </div>
          </div>

          <div className="kda-surface-code">
            <div className="kda-terminal-bar">
              <div className="kda-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>
              <span className="kda-terminal-file">
                {activeSurface.filename}
              </span>
              <button
                type="button"
                className={`kda-copy-btn kda-copy-btn-dark${codeCopy.copied ? ' is-copied' : ''}`}
                onClick={() => void codeCopy.copy(activeSurface.code)}
                aria-label="Copy surface snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>
            <div className="kda-terminal-subbar">
              <span className="kda-terminal-file">{activeSurface.title}</span>
              <span className="kda-terminal-lang">
                {activeSurface.language}
              </span>
            </div>
            <div className="kda-code-scroll">
              <CodeView
                code={activeSurface.code}
                language={activeSurface.language}
              />
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
