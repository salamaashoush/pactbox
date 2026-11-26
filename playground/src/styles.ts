/**
 * The workbench frame: arc has no full-height editor layout, so the page's
 * rows (a bar, then panels that fill the rest of the viewport) are drawn
 * here, from the theme's tokens.
 */

import { css, globalCss } from "@barqjs/css";

globalCss`
  html,
  body,
  #app {
    height: 100%;
    margin: 0;
  }
`;

export const shell = css`
  display: grid;
  grid-template-rows: auto minmax(0, 1fr);
  height: 100dvh;
  overflow: hidden;
  background: var(--background);
  color: var(--foreground);
`;

export const topBar = css`
  padding: calc(var(--spacing) * 2) calc(var(--spacing) * 4);
  border-bottom: 1px solid var(--border);
`;

export const main = css`
  min-height: 0;
  min-width: 0;
`;

export const editorPanel = css`
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  min-width: 0;
  overflow: hidden;
`;
