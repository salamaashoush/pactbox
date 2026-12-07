import { withBase } from '@rspress/core/runtime';
import { Link } from '@rspress/core/theme';
import { useState } from 'react';
import { SDK_STACK_TABS } from '../data/landingData';
import { CodeView } from './CodeView';
import { useCopyToClipboard } from './useCopyToClipboard';
import { handleTabListKeyDown } from './useTabListKeys';

const SDK_TAB_IDS = SDK_STACK_TABS.map((t) => t.id);

type WalletViewId = 'connect' | 'dev';

interface WalletUiView {
  readonly id: WalletViewId;
  readonly label: string;
  readonly lightImage: string;
  readonly darkImage: string;
  readonly alt: string;
  readonly caption: string;
}

const WALLET_UI_VIEWS: readonly WalletUiView[] = [
  {
    id: 'connect',
    label: 'Connect Modal',
    lightImage: '/screenshots/wallet-connect-light.png',
    darkImage: '/screenshots/wallet-connect-dark.png',
    alt: 'Shadow DOM Connect Modal from @pact-toolbox/wallet-ui showing Playground Dev Wallet, eckoWALLET, and Chainweaver',
    caption: 'Zero-CSS-leak ConnectDialog with automatic EIP-6963 discovery.',
  },
  {
    id: 'dev',
    label: 'Dev Wallet',
    lightImage: '/screenshots/wallet-dev-light.png',
    darkImage: '/screenshots/wallet-dev-dark.png',
    alt: 'Shadow DOM Dev Wallet panel from @pact-toolbox/wallet-ui/dev showing pre-funded accounts, balances, and signing history',
    caption: 'Isolated Web Worker keystore with Ed25519 & SLH-DSA signing.',
  },
];

const WALLET_VIEW_IDS: readonly WalletViewId[] = WALLET_UI_VIEWS.map(
  (v) => v.id,
);

const DEV_WALLET_HIGHLIGHTS = [
  {
    title: 'Worker-Isolated Argon2id',
    detail: 'Keys unlock inside a dedicated Web Worker; lock() clears memory.',
  },
  {
    title: 'Ed25519 (k:) & SLH-DSA (q:)',
    detail: 'Sign classical and NIST FIPS 205 post-quantum accounts natively.',
  },
  {
    title: 'Rust mainnet01 Gate',
    detail: 'Mainnet signing is unconditionally refused inside Rust WASM.',
  },
];

const WALLET_ADAPTER_NAMES = [
  'eckoWALLET',
  'Chainweaver',
  'WalletConnect',
  'Magic',
  'Dev Wallet',
];

const BUNDLER_NAMES = ['Vite', 'Rsbuild', 'Next.js', 'Rspack', 'webpack'];

export function SdkStackSection() {
  const [activeTabId, setActiveTabId] = useState(SDK_STACK_TABS[0]!.id);
  const [walletViewId, setWalletViewId] = useState<WalletViewId>('connect');
  const codeCopy = useCopyToClipboard();

  const activeTab =
    SDK_STACK_TABS.find((t) => t.id === activeTabId) ?? SDK_STACK_TABS[0]!;
  const activeWalletView =
    WALLET_UI_VIEWS.find((v) => v.id === walletViewId) ?? WALLET_UI_VIEWS[0]!;

  const tabElId = (id: string) => `kda-sdk-tab-${id}`;
  const panelId = 'kda-sdk-panel';
  const walletTabElId = (id: WalletViewId) => `kda-wallet-ui-tab-${id}`;
  const walletPanelId = 'kda-wallet-ui-panel';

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

          {/* Right: Interactive Shadow DOM Wallet UI Visual Showcase */}
          <aside className="kda-wallet-showcase">
            <div className="kda-wallet-bar">
              <div className="kda-wallet-chrome">
                <span className="kda-wallet-pkg">
                  @pact-toolbox/wallet-ui · Shadow DOM
                </span>
                <span className="kda-wallet-eip-pill">EIP-6963</span>
              </div>

              <div
                className="kda-wallet-tabs"
                role="tablist"
                aria-label="Shadow DOM Wallet UI previews"
              >
                {WALLET_UI_VIEWS.map((view) => {
                  const isActive = view.id === activeWalletView.id;
                  return (
                    <button
                      key={view.id}
                      id={walletTabElId(view.id)}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      aria-controls={walletPanelId}
                      tabIndex={isActive ? 0 : -1}
                      className={`kda-wallet-tab${isActive ? ' is-active' : ''}`}
                      onClick={() => setWalletViewId(view.id)}
                      onKeyDown={(e) =>
                        handleTabListKeyDown(
                          e,
                          WALLET_VIEW_IDS,
                          activeWalletView.id,
                          setWalletViewId,
                          walletTabElId,
                        )
                      }
                    >
                      {view.label}
                    </button>
                  );
                })}
              </div>
            </div>

            <div
              id={walletPanelId}
              role="tabpanel"
              aria-labelledby={walletTabElId(activeWalletView.id)}
              className={`kda-wallet-stage${activeWalletView.id === 'dev' ? ' is-dev' : ''}`}
            >
              {activeWalletView.id === 'connect' ? (
                <div className="kda-wallet-frame kda-wallet-frame-connect">
                  <img
                    src={withBase(activeWalletView.lightImage)}
                    alt={activeWalletView.alt}
                    className="kda-wallet-img kda-img-light"
                    loading="lazy"
                  />
                  <img
                    src={withBase(activeWalletView.darkImage)}
                    alt={activeWalletView.alt}
                    className="kda-wallet-img kda-img-dark"
                    loading="lazy"
                  />
                </div>
              ) : (
                <div className="kda-wallet-dev-layout">
                  <div className="kda-wallet-frame kda-wallet-frame-dev">
                    <img
                      src={withBase(activeWalletView.lightImage)}
                      alt={activeWalletView.alt}
                      className="kda-wallet-img-dev kda-img-light"
                      loading="lazy"
                    />
                    <img
                      src={withBase(activeWalletView.darkImage)}
                      alt={activeWalletView.alt}
                      className="kda-wallet-img-dev kda-img-dark"
                      loading="lazy"
                    />
                  </div>
                  <div className="kda-wallet-dev-specs">
                    {DEV_WALLET_HIGHLIGHTS.map((item) => (
                      <div key={item.title} className="kda-wallet-spec-card">
                        <div className="kda-wallet-spec-title">
                          <span className="kda-highlight-dot" aria-hidden="true" />
                          <span>{item.title}</span>
                        </div>
                        <p className="kda-wallet-spec-detail">{item.detail}</p>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              <div className="kda-wallet-stage-caption">
                <span>{activeWalletView.caption}</span>
                <Link href="/sdk/wallets" className="kda-inline-link">
                  Wallet Docs <span aria-hidden="true">→</span>
                </Link>
              </div>
            </div>

            <div className="kda-wallet-footer">
              <div className="kda-wallet-cap-row">
                <span className="kda-wallet-cap-label">5 Adapters</span>
                <div className="kda-wallet-cap-pills">
                  {WALLET_ADAPTER_NAMES.map((name) => (
                    <span key={name} className="kda-wallet-cap-pill">
                      {name}
                    </span>
                  ))}
                  <span className="kda-wallet-cap-pill is-accent">
                    6 theme presets
                  </span>
                </div>
              </div>

              <div className="kda-wallet-cap-row">
                <span className="kda-wallet-cap-label">5 Bundlers</span>
                <div className="kda-wallet-cap-pills">
                  {BUNDLER_NAMES.map((name) => (
                    <span key={name} className="kda-wallet-cap-pill">
                      {name}
                    </span>
                  ))}
                </div>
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
