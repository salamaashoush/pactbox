import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import {
  EDITOR_TARGETS,
  PLAYGROUND_SHOWCASE_VIEWS,
  type PlaygroundShowcaseView,
} from '../data/landingData';
import { handleTabListKeyDown } from './useTabListKeys';

const VIEW_IDS = PLAYGROUND_SHOWCASE_VIEWS.map((v) => v.id);

export function PlaygroundEditorsSection() {
  const [activeViewId, setActiveViewId] =
    useState<PlaygroundShowcaseView['id']>('preview');

  const activeView =
    PLAYGROUND_SHOWCASE_VIEWS.find((v) => v.id === activeViewId) ??
    PLAYGROUND_SHOWCASE_VIEWS[0]!;

  const tabElId = (id: PlaygroundShowcaseView['id']) => `kda-pg-view-tab-${id}`;
  const panelId = 'kda-pg-view-panel';

  return (
    <section
      className="kda-section kda-section-alt"
      id="playground-and-editors"
    >
      <div className="kda-container">
        <div className="kda-pg-header-row">
          <div className="kda-section-header kda-pg-header-copy">
            <span className="kda-eyebrow">Browser IDE &amp; Native Editors</span>
            <h2 className="kda-section-title">
              Zero-install Browser Playground
              <br />
              and native editor tooling.
            </h2>
            <p className="kda-section-desc">
              Edit, typecheck, deploy across 10 chains, and preview live React
              dApps in WebAssembly — or code locally with <code>pact lsp</code>{' '}
              and <code>tree-sitter-pact</code>.
            </p>
          </div>

          <div
            className="kda-pg-switcher"
            role="tablist"
            aria-label="Browser Playground views"
          >
            {PLAYGROUND_SHOWCASE_VIEWS.map((view) => {
              const isActive = view.id === activeView.id;
              return (
                <button
                  key={view.id}
                  id={tabElId(view.id)}
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  aria-controls={panelId}
                  tabIndex={isActive ? 0 : -1}
                  className={`kda-pg-switch-pill${isActive ? ' is-active' : ''}`}
                  onClick={() => setActiveViewId(view.id)}
                  onKeyDown={(e) =>
                    handleTabListKeyDown(
                      e,
                      VIEW_IDS,
                      activeView.id,
                      setActiveViewId,
                      tabElId,
                    )
                  }
                >
                  {view.label}
                </button>
              );
            })}
          </div>
        </div>

        <figure
          id={panelId}
          role="tabpanel"
          aria-labelledby={tabElId(activeView.id)}
          className="kda-pg-showcase"
        >
          <div className="kda-showcase-bar">
            <div className="kda-terminal-dots" aria-hidden="true">
              <span />
              <span />
              <span />
            </div>
            <span className="kda-showcase-url">{activeView.windowTitle}</span>
            <span className="kda-showcase-pill">{activeView.statusBadge}</span>
          </div>

          <div className="kda-pg-showcase-media">
            <img
              src={withBase(activeView.lightImage)}
              alt={activeView.alt}
              className="kda-showcase-img kda-pg-screenshot kda-img-light"
              loading="lazy"
            />
            <img
              src={withBase(activeView.darkImage)}
              alt={activeView.alt}
              className="kda-showcase-img kda-pg-screenshot kda-img-dark"
              loading="lazy"
            />
          </div>

          <figcaption className="kda-pg-showcase-caption">
            <span className="kda-pg-caption-text">{activeView.caption}</span>
            <div className="kda-pg-caption-actions">
              <a
                href={withBase('/playground/')}
                target="_blank"
                rel="noopener noreferrer"
                className="kda-pg-launch-btn"
              >
                Launch Playground <span aria-hidden="true">↗</span>
              </a>
              <Link href="/sdk/playground" className="kda-pg-guide-link">
                Playground Guide <span aria-hidden="true">→</span>
              </Link>
            </div>
          </figcaption>
        </figure>

        <div className="kda-pg-editors-strip">
          {EDITOR_TARGETS.map((editor) => (
            <article key={editor.id} className="kda-editor-card">
              <div className="kda-editor-card-top">
                <h3 className="kda-editor-title">{editor.name}</h3>
                <span className="kda-editor-badge">{editor.badge}</span>
              </div>
              <p className="kda-editor-desc">{editor.description}</p>
              <Link href={editor.href} className="kda-inline-link kda-editor-link">
                {editor.linkLabel}
                <span aria-hidden="true">→</span>
              </Link>
            </article>
          ))}
        </div>
      </div>
    </section>
  );
}
