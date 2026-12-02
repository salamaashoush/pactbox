import { arcThemeCss } from "@barqjs/arc/theme";

const ARC_TOKENS = arcThemeCss({ base: "neutral", accent: "emerald" });

export const EXPLORER_CSS = `
${ARC_TOKENS}

:root {
  --exp-bg: var(--arc-bg, #090b0f);
  --exp-surface: var(--arc-surface, #11151c);
  --exp-surface-2: var(--arc-surface-2, #171c26);
  --exp-surface-hover: #1d2431;
  --exp-border: var(--arc-border, rgba(255, 255, 255, 0.08));
  --exp-border-strong: rgba(255, 255, 255, 0.16);
  --exp-text: var(--arc-fg, #f1f5f9);
  --exp-text-muted: var(--arc-fg-muted, #94a3b8);
  --exp-text-dim: #64748b;
  --exp-accent: #10b981;
  --exp-accent-strong: #34d399;
  --exp-accent-soft: rgba(16, 185, 129, 0.12);
  --exp-accent-border: rgba(16, 185, 129, 0.32);
  --exp-danger: #f43f5e;
  --exp-danger-soft: rgba(244, 63, 94, 0.12);
  --exp-warn: #f59e0b;
  --exp-warn-soft: rgba(245, 158, 11, 0.14);
  --exp-info: #38bdf8;
  --exp-info-soft: rgba(56, 189, 248, 0.12);
  --exp-radius: 10px;
  --exp-radius-sm: 6px;
  --exp-font: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  --exp-mono: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}

:root[data-theme="light"] {
  --exp-bg: #f6f8fa;
  --exp-surface: #ffffff;
  --exp-surface-2: #f1f5f9;
  --exp-surface-hover: #e8eef5;
  --exp-border: rgba(15, 23, 42, 0.09);
  --exp-border-strong: rgba(15, 23, 42, 0.18);
  --exp-text: #0f172a;
  --exp-text-muted: #475569;
  --exp-text-dim: #64748b;
  --exp-accent: #059669;
  --exp-accent-strong: #047857;
  --exp-accent-soft: rgba(5, 150, 105, 0.1);
  --exp-accent-border: rgba(5, 150, 105, 0.3);
  --exp-danger: #e11d48;
  --exp-danger-soft: rgba(225, 29, 72, 0.1);
  --exp-warn: #d97706;
  --exp-warn-soft: rgba(217, 119, 6, 0.12);
  --exp-info: #0284c7;
  --exp-info-soft: rgba(2, 132, 199, 0.1);
}

*, *::before, *::after { box-sizing: border-box; }

html, body {
  margin: 0;
  padding: 0;
  background: var(--exp-bg);
  color: var(--exp-text);
  font-family: var(--exp-font);
  font-size: 14px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
  min-height: 100vh;
}

a {
  color: inherit;
  text-decoration: none;
}

button, input, select {
  font: inherit;
  color: inherit;
}

.exp-shell {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
}

/* Sticky Top Header */
.exp-header {
  position: sticky;
  top: 0;
  z-index: 40;
  background: color-mix(in srgb, var(--exp-surface) 88%, transparent);
  backdrop-filter: blur(12px);
  border-bottom: 1px solid var(--exp-border);
}

.exp-header-inner {
  max-width: 1320px;
  margin: 0 auto;
  padding: 10px 18px;
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: nowrap;
}

@media (max-width: 1080px) {
  .exp-header-inner {
    flex-wrap: wrap;
  }
}

.exp-brand {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  font-weight: 650;
  font-size: 15px;
  letter-spacing: -0.02em;
  white-space: nowrap;
  cursor: pointer;
}

.exp-brand-mark {
  width: 28px;
  height: 28px;
  border-radius: 8px;
  background: linear-gradient(135deg, #10b981 0%, #059669 100%);
  color: #fff;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-weight: 800;
  font-size: 15px;
  box-shadow: 0 2px 10px rgba(16, 185, 129, 0.35);
}

.exp-net-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 9px;
  border-radius: 999px;
  font-size: 11.5px;
  font-weight: 600;
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border: 1px solid var(--exp-accent-border);
  white-space: nowrap;
}

.exp-pulse {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--exp-accent);
  box-shadow: 0 0 0 0 rgba(16, 185, 129, 0.6);
  animation: exp-pulse 2s infinite;
}

@keyframes exp-pulse {
  0% { box-shadow: 0 0 0 0 rgba(16, 185, 129, 0.55); }
  70% { box-shadow: 0 0 0 6px rgba(16, 185, 129, 0); }
  100% { box-shadow: 0 0 0 0 rgba(16, 185, 129, 0); }
}

.exp-search-form {
  flex: 1 1 200px;
  min-width: 160px;
  max-width: 390px;
  position: relative;
  display: flex;
  align-items: center;
}

.exp-search-icon {
  position: absolute;
  left: 11px;
  color: var(--exp-text-dim);
  pointer-events: none;
  display: inline-flex;
}

.exp-search-input {
  width: 100%;
  height: 36px;
  padding: 0 64px 0 34px;
  border-radius: 8px;
  border: 1px solid var(--exp-border);
  background: var(--exp-bg);
  color: var(--exp-text);
  font-size: 13px;
  outline: none;
  transition: border-color 140ms, box-shadow 140ms;
}

.exp-search-input:focus {
  border-color: var(--exp-accent);
  box-shadow: 0 0 0 3px var(--exp-accent-soft);
}

.exp-search-input::placeholder {
  color: var(--exp-text-dim);
}

.exp-search-kbd {
  position: absolute;
  right: 8px;
  padding: 2px 6px;
  font-size: 11px;
  font-family: var(--exp-mono);
  color: var(--exp-text-dim);
  border: 1px solid var(--exp-border);
  border-radius: 4px;
  background: var(--exp-surface);
  pointer-events: none;
}

.exp-nav {
  display: flex;
  align-items: center;
  gap: 4px;
}

.exp-nav-link {
  padding: 6px 11px;
  border-radius: 7px;
  font-size: 13px;
  font-weight: 500;
  color: var(--exp-text-muted);
  cursor: pointer;
  border: 1px solid transparent;
  background: transparent;
  transition: background 120ms, color 120ms;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-nav-link:hover {
  background: var(--exp-surface-2);
  color: var(--exp-text);
}

.exp-nav-link.active {
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border-color: var(--exp-accent-border);
}

.exp-header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
}

.exp-icon-btn {
  height: 34px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color 120ms, color 120ms, background 120ms;
}

.exp-icon-btn:hover {
  color: var(--exp-text);
  border-color: var(--exp-border-strong);
  background: var(--exp-surface-hover);
}

.exp-icon-btn.live {
  color: var(--exp-accent-strong);
  border-color: var(--exp-accent-border);
  background: var(--exp-accent-soft);
}

/* Main Content */
.exp-main {
  flex: 1;
  width: 100%;
  max-width: 1320px;
  margin: 0 auto;
  padding: 24px 20px 48px;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.exp-page-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
}

.exp-title {
  margin: 0;
  font-size: 20px;
  font-weight: 650;
  letter-spacing: -0.02em;
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.exp-subtitle {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--exp-text-muted);
}

/* Cards & Grids */
.exp-card {
  background: var(--exp-surface);
  border: 1px solid var(--exp-border);
  border-radius: var(--exp-radius);
  overflow: hidden;
}

.exp-card-head {
  padding: 13px 16px;
  border-bottom: 1px solid var(--exp-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.exp-card-title {
  margin: 0;
  font-size: 13.5px;
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.exp-card-body {
  padding: 16px;
}

.exp-kpi-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 14px;
}

.exp-kpi {
  background: var(--exp-surface);
  border: 1px solid var(--exp-border);
  border-radius: var(--exp-radius);
  padding: 16px 18px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.exp-kpi-label {
  font-size: 12px;
  font-weight: 500;
  color: var(--exp-text-muted);
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.exp-kpi-value {
  font-size: 24px;
  font-weight: 700;
  letter-spacing: -0.02em;
  font-variant-numeric: tabular-nums;
}

.exp-kpi-sub {
  font-size: 12px;
  color: var(--exp-text-dim);
}

.exp-split {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}

@media (max-width: 960px) {
  .exp-split { grid-template-columns: 1fr; }
}

/* Chainweb Chain Grid */
.exp-chain-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
  gap: 8px;
  padding: 14px 16px;
}

.exp-chain-tile {
  padding: 9px 10px;
  border-radius: 8px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  display: flex;
  flex-direction: column;
  gap: 4px;
  cursor: pointer;
  text-align: left;
  transition: border-color 120ms, background 120ms, transform 120ms;
}

.exp-chain-tile:hover {
  border-color: var(--exp-accent-border);
  background: var(--exp-surface-hover);
  transform: translateY(-1px);
}

.exp-chain-tile-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  font-weight: 650;
}

.exp-chain-tile-meta {
  font-size: 11px;
  color: var(--exp-text-muted);
  font-variant-numeric: tabular-nums;
  display: flex;
  justify-content: space-between;
}

/* Tables */
.exp-table-wrap {
  width: 100%;
  overflow-x: auto;
}

.exp-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}

.exp-table th {
  text-align: left;
  padding: 10px 14px;
  font-size: 11.5px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--exp-text-dim);
  border-bottom: 1px solid var(--exp-border);
  white-space: nowrap;
}

.exp-table td {
  padding: 11px 14px;
  border-bottom: 1px solid var(--exp-border);
  vertical-align: middle;
  font-variant-numeric: tabular-nums;
}

.exp-table tbody tr:last-child td {
  border-bottom: none;
}

.exp-table tbody tr:hover {
  background: color-mix(in srgb, var(--exp-surface-2) 65%, transparent);
}

/* Badges & Links */
.exp-mono {
  font-family: var(--exp-mono);
  font-size: 12.5px;
}

.exp-link {
  color: var(--exp-accent-strong);
  cursor: pointer;
  transition: opacity 120ms;
}

.exp-link:hover {
  text-decoration: underline;
}

.exp-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 11.5px;
  font-weight: 600;
  white-space: nowrap;
}

.exp-badge.success {
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border: 1px solid var(--exp-accent-border);
}

.exp-badge.failure {
  background: var(--exp-danger-soft);
  color: var(--exp-danger);
  border: 1px solid rgba(244, 63, 94, 0.3);
}

.exp-badge.pending {
  background: var(--exp-warn-soft);
  color: var(--exp-warn);
  border: 1px solid rgba(245, 158, 11, 0.3);
}

.exp-badge.neutral {
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
  border: 1px solid var(--exp-border);
}

.exp-badge.info {
  background: var(--exp-info-soft);
  color: var(--exp-info);
  border: 1px solid rgba(56, 189, 248, 0.3);
}

.exp-chain-pill {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 34px;
  padding: 2px 7px;
  border-radius: 6px;
  font-family: var(--exp-mono);
  font-size: 11.5px;
  font-weight: 600;
  background: var(--exp-surface-2);
  border: 1px solid var(--exp-border);
  color: var(--exp-text);
  white-space: nowrap;
}

.exp-copy-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border-radius: 5px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--exp-text-dim);
  cursor: pointer;
  vertical-align: middle;
  transition: color 120ms, background 120ms, border-color 120ms;
}

.exp-copy-btn:hover {
  color: var(--exp-text);
  background: var(--exp-surface-2);
  border-color: var(--exp-border);
}

.exp-copy-btn.copied {
  color: var(--exp-accent-strong);
}

/* Detail KV list */
.exp-kv {
  display: grid;
  grid-template-columns: 180px minmax(0, 1fr);
  row-gap: 12px;
  column-gap: 16px;
  align-items: start;
}

@media (max-width: 680px) {
  .exp-kv { grid-template-columns: 1fr; row-gap: 4px; }
}

.exp-kv-key {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--exp-text-muted);
}

.exp-kv-val {
  min-width: 0;
  word-break: break-all;
}

/* Code & JSON blocks */
.exp-code {
  margin: 0;
  padding: 14px 16px;
  border-radius: 8px;
  background: var(--exp-bg);
  border: 1px solid var(--exp-border);
  font-family: var(--exp-mono);
  font-size: 12.5px;
  line-height: 1.55;
  overflow-x: auto;
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 440px;
}

.exp-code.error {
  border-color: rgba(244, 63, 94, 0.35);
  background: color-mix(in srgb, var(--exp-danger-soft) 50%, var(--exp-bg));
  color: var(--exp-danger);
}

/* Filter bar */
.exp-filters {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.exp-input, .exp-select {
  height: 34px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-bg);
  color: var(--exp-text);
  font-size: 13px;
  outline: none;
}

.exp-input:focus, .exp-select:focus {
  border-color: var(--exp-accent);
}

.exp-btn {
  height: 34px;
  padding: 0 13px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  color: var(--exp-text);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  transition: background 120ms, border-color 120ms;
}

.exp-btn:hover:not(:disabled) {
  background: var(--exp-surface-hover);
  border-color: var(--exp-border-strong);
}

.exp-btn.primary {
  background: var(--exp-accent);
  border-color: var(--exp-accent);
  color: #fff;
}

.exp-btn.primary:hover:not(:disabled) {
  background: var(--exp-accent-strong);
}

.exp-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

/* Tabs */
.exp-tabs {
  display: flex;
  align-items: center;
  gap: 4px;
  border-bottom: 1px solid var(--exp-border);
  padding: 0 16px;
}

.exp-tab {
  padding: 11px 14px;
  font-size: 13px;
  font-weight: 500;
  color: var(--exp-text-muted);
  background: transparent;
  border: none;
  border-bottom: 2px solid transparent;
  cursor: pointer;
  margin-bottom: -1px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-tab:hover { color: var(--exp-text); }

.exp-tab.active {
  color: var(--exp-accent-strong);
  border-bottom-color: var(--exp-accent);
}

.exp-tab-count {
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 11px;
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
}

.exp-empty {
  padding: 36px 20px;
  text-align: center;
  color: var(--exp-text-muted);
  font-size: 13.5px;
}

.exp-banner {
  padding: 14px 16px;
  border-radius: var(--exp-radius);
  border: 1px solid var(--exp-border);
  background: var(--exp-surface);
  display: flex;
  align-items: flex-start;
  gap: 12px;
}

.exp-banner.warn {
  border-color: rgba(245, 158, 11, 0.35);
  background: var(--exp-warn-soft);
}

.exp-banner.error {
  border-color: rgba(244, 63, 94, 0.35);
  background: var(--exp-danger-soft);
}

.exp-footer {
  border-top: 1px solid var(--exp-border);
  padding: 14px 20px;
  color: var(--exp-text-dim);
  font-size: 12px;
}

.exp-footer-inner {
  max-width: 1320px;
  margin: 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.exp-code-preview {
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  display: inline-block;
  vertical-align: bottom;
  color: var(--exp-text-muted);
}

.exp-inline {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-stack {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.exp-pager {
  padding: 12px 16px;
  border-top: 1px solid var(--exp-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
`;
