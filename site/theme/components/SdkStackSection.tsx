import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { SDK_STACK_TABS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const SDK_TAB_IDS = SDK_STACK_TABS.map((t) => t.id);

const WALLET_PRESETS = [
  { name: 'kadena', accent: '#10b981' },
  { name: 'midnight', accent: '#38bdf8' },
  { name: 'emerald', accent: '#059669' },
  { name: 'violet', accent: '#8b5cf6' },
  { name: 'default', accent: '#2563eb' },
  { name: 'minimal', accent: '#64748b' },
];

const WALLET_ADAPTERS = [
  { name: 'Ecko', pkg: '@pact-toolbox/wallet-ecko', kind: 'Extension' },
  {
    name: 'Chainweaver',
    pkg: '@pact-toolbox/wallet-chainweaver',
    kind: 'Desktop / Web',
  },
  {
    name: 'WalletConnect',
    pkg: '@pact-toolbox/wallet-walletconnect',
    kind: 'QR / Mobile',
  },
  { name: 'Magic', pkg: '@pact-toolbox/wallet-magic', kind: 'Embedded' },
  {
    name: 'Dev Wallet',
    pkg: '@pact-toolbox/wallet-dev',
    kind: 'Ed25519 + SLH-DSA',
  },
];

export function SdkStackSection() {
  const [activeTabId, setActiveTabId] = useState(SDK_STACK_TABS[0]!.id);
  const codeCopy = useCopyToClipboard();

  const activeTab =
    SDK_STACK_TABS.find((t) => t.id === activeTabId) ?? SDK_STACK_TABS[0]!;

  const tabElId = (id: string) => `kda-sdk-tab-${id}`;
  const panelId = 'kda-sdk-panel';

  const selectTab = (id: string) => {
    setActiveTabId(id);
    codeCopy.reset();
  };

  return (
    <section className="kda-section kda-section-alt" id="sdk-stack">
      <div className="kda-container">
        <div className="kda-section-header">
          <span className="kda-eyebrow">@pact-toolbox/* Layered Stack</span>
          <h2 className="kda-section-title">
            From 297 KB Wasm runtime to Shadow DOM wallets and 5 bundlers.
          </h2>
          <p className="kda-section-desc">
            Every TypeScript package is generated from one Rust bindings core —
            bringing typed contract descriptors, reactive React hooks, 6-theme
            Shadow DOM wallet modals, and hot-redeploy bundler plugins for Vite,
            Rsbuild, Next.js, Rspack, and webpack.
          </p>
        </div>

        <div className="kda-sdk-split">
          {/* Left: Interactive Terminal across all 5 SDK layers */}
          <div className="kda-terminal">
            <div className="kda-terminal-bar">
              <div className="kda-terminal-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </div>

              <div
                className="kda-terminal-tabs"
                role="tablist"
                aria-label="SDK stack layers"
              >
                {SDK_STACK_TABS.map((tab) => {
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
                      className={`kda-terminal-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => selectTab(tab.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          SDK_TAB_IDS,
                          activeTab.id,
                          selectTab,
                          tabElId,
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
                aria-label="Copy SDK code snippet"
              >
                {codeCopy.copied ? 'Copied' : 'Copy'}
              </button>
            </div>

            <div
              id={panelId}
              className="kda-tabpanel-flex"
              role="tabpanel"
              aria-labelledby={tabElId(activeTab.id)}
            >
              <div className="kda-terminal-subbar">
                <span className="kda-terminal-file">{activeTab.filename}</span>
                <span className="kda-terminal-lang">{activeTab.badge}</span>
              </div>

              <div className="kda-sdk-summary">{activeTab.summary}</div>

              <div className="kda-terminal-body kda-terminal-body-compact">
                <CodeView code={activeTab.code} language={activeTab.language} />
              </div>

              <div className="kda-sdk-footer">
                <span>{activeTab.footerNote}</span>
                <Link href={activeTab.docHref} className="kda-sdk-link">
                  {activeTab.docLabel} <span aria-hidden="true">→</span>
                </Link>
              </div>
            </div>
          </div>

          {/* Right: Shadow DOM Wallet & Bundler Matrix Card */}
          <aside className="kda-sdk-card">
            <div className="kda-sdk-card-head">
              <span className="kda-eyebrow">Zero-CSS-Leak UI &amp; Adapters</span>
              <h3 className="kda-sdk-card-title">
                Shadow DOM <code>@pact-toolbox/wallet-ui</code>
              </h3>
              <p className="kda-sdk-card-desc">
                Isolated styles never collide with your app CSS. Supports both
                Ed25519 (<code>k:</code>) and post-quantum SLH-DSA (
                <code>q:</code>) accounts out of the box.
              </p>
            </div>

            <div className="kda-theme-chips" aria-label="6 built-in wallet UI themes">
              {WALLET_PRESETS.map((preset) => (
                <span key={preset.name} className="kda-theme-chip">
                  <span
                    className="kda-theme-swatch"
                    style={{ backgroundColor: preset.accent }}
                    aria-hidden="true"
                  />
                  {preset.name}
                </span>
              ))}
            </div>

            <div className="kda-adapter-list">
              {WALLET_ADAPTERS.map((adapter) => (
                <div key={adapter.name} className="kda-adapter-row">
                  <div>
                    <div className="kda-adapter-name">{adapter.name}</div>
                    <code className="kda-adapter-pkg">{adapter.pkg}</code>
                  </div>
                  <span className="kda-adapter-kind">{adapter.kind}</span>
                </div>
              ))}
            </div>

            <div className="kda-bundler-strip">
              <span className="kda-bundler-label">Bundlers &amp; Test Runners</span>
              <div className="kda-bundler-pills">
                <span>Vite</span>
                <span>Rsbuild (pluginPactToolbox)</span>
                <span>Next.js</span>
                <span>Rspack</span>
                <span>webpack</span>
                <span>Vitest</span>
                <span>Rstest</span>
              </div>
            </div>
          </aside>
        </div>

        <div className="kda-arch-footer">
          <Link href="/sdk/overview" className="kda-inline-link">
            Full SDK Package Matrix
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/sdk/bundlers" className="kda-inline-link">
            Unplugin Bundler Integrations
            <span aria-hidden="true">→</span>
          </Link>
          <Link href="/sdk/testing-sdk" className="kda-inline-link">
            Vitest &amp; Rstest Fixtures
            <span aria-hidden="true">→</span>
          </Link>
        </div>
      </div>
    </section>
  );
}
