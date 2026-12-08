#!/usr/bin/env node
/**
 * Source-anchored documentation integrity and drift checker for PactBox.
 *
 * Verifies:
 *  1. Every sidebar route resolves to an existing doc file and no orphan docs exist.
 *  2. Every internal markdown link and `#anchor` resolves.
 *  3. All 30 `pact` CLI subcommands from `crates/pactbox-cli/src/lib.rs` appear in `site/docs/reference/cli.md`.
 *  4. All 7 starter templates from `crates/pactbox-project/src/scaffold.rs` are documented in `site/docs/getting-started/templates.md`.
 *  5. All 199 builtin docs in `crates/pactbox-repl/docs/` are present in `site/docs/reference/pact-builtins/`.
 *  6. Root `README.md` and every npm package under `packages/` has a `README.md`.
 *  7. Banned stale/inaccurate API references do not creep into docs or READMEs.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..', '..');
const DOCS_DIR = path.join(REPO_ROOT, 'site/docs');
const CONFIG_PATH = path.join(REPO_ROOT, 'site/rspress.config.ts');

const errors = [];
const warnings = [];

function walk(dir, ext = ['.md', '.mdx']) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === 'public' || entry.name === 'node_modules') continue;
      out.push(...walk(full, ext));
    } else if (ext.some((e) => entry.name.endsWith(e))) {
      out.push(full);
    }
  }
  return out;
}

function slugify(text) {
  return text
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .toLowerCase()
    .replace(/[^\w\s-]/g, '')
    .replace(/\s/g, '-');
}

function extractAnchors(content) {
  const anchors = new Set();
  const counts = new Map();
  let inFence = false;
  for (const line of content.split('\n')) {
    if (line.trimStart().startsWith('```')) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    const m = line.match(/^#{1,6}\s+(.+)$/);
    if (!m) continue;
    const base = slugify(m[1].trim());
    if (!base) continue;
    const count = counts.get(base) ?? 0;
    counts.set(base, count + 1);
    anchors.add(count === 0 ? base : `${base}-${count}`);
  }
  return anchors;
}

function routeFromFile(filePath) {
  const rel = path.relative(DOCS_DIR, filePath).replace(/\\/g, '/');
  const noExt = rel.replace(/\.(mdx?|MDX?)$/, '');
  if (noExt === 'index') return '/';
  if (noExt.endsWith('/index')) return `/${noExt.slice(0, -'/index'.length)}/`;
  return `/${noExt}`;
}

function resolveRouteToFile(route) {
  const clean = route.replace(/\/$/, '');
  if (clean === '') {
    for (const ext of ['index.mdx', 'index.md']) {
      const p = path.join(DOCS_DIR, ext);
      if (fs.existsSync(p)) return p;
    }
    return null;
  }
  const rel = clean.replace(/^\//, '');
  const candidates = [
    path.join(DOCS_DIR, `${rel}.md`),
    path.join(DOCS_DIR, `${rel}.mdx`),
    path.join(DOCS_DIR, rel, 'index.md'),
    path.join(DOCS_DIR, rel, 'index.mdx'),
  ];
  return candidates.find((c) => fs.existsSync(c)) ?? null;
}

// 1. Check all doc files & sidebar coverage
const docFiles = walk(DOCS_DIR);
const fileAnchors = new Map();
const routeSet = new Set();

for (const f of docFiles) {
  const content = fs.readFileSync(f, 'utf8');
  fileAnchors.set(f, extractAnchors(content));
  routeSet.add(routeFromFile(f));
}

const configText = fs.readFileSync(CONFIG_PATH, 'utf8');
const configLinks = new Set();
for (const m of configText.matchAll(/link:\s*['"`]([^'"`]+)['"`]/g)) {
  const link = m[1];
  if (
    link.startsWith('http://') ||
    link.startsWith('https://') ||
    link.includes('playground/')
  ) {
    continue;
  }
  configLinks.add(link);
  if (!resolveRouteToFile(link)) {
    errors.push(`Config link "${link}" in site/rspress.config.ts does not resolve to any doc file.`);
  }
}

for (const f of docFiles) {
  const r = routeFromFile(f);
  if (r === '/') continue;
  const alt = r.endsWith('/') ? r.slice(0, -1) : `${r}/`;
  if (!configLinks.has(r) && !configLinks.has(alt)) {
    warnings.push(`Doc file "${path.relative(REPO_ROOT, f)}" (route "${r}") is not referenced in sidebar/nav.`);
  }
}

// 2. Check internal links across all doc files
for (const f of docFiles) {
  const content = fs.readFileSync(f, 'utf8');
  let inFence = false;
  const lines = content.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (line.trimStart().startsWith('```')) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;

    // Strip inline code before scanning links
    const stripped = line.replace(/`[^`]*`/g, '');
    for (const m of stripped.matchAll(/!?\[[^\]]*\]\(([^)]+)\)/g)) {
      const rawHref = m[1].trim().split(/\s+/)[0];
      if (
        !rawHref ||
        rawHref.startsWith('http://') ||
        rawHref.startsWith('https://') ||
        rawHref.startsWith('mailto:') ||
        rawHref.startsWith('data:') ||
        rawHref === '/playground/' ||
        rawHref.endsWith('/playground/')
      ) {
        continue;
      }

      if (rawHref.startsWith('#')) {
        const anchor = rawHref.slice(1);
        if (!fileAnchors.get(f)?.has(anchor)) {
          errors.push(`${path.relative(REPO_ROOT, f)}:${i + 1}: broken same-page anchor "#${anchor}"`);
        }
        continue;
      }

      const [routePart, anchor] = rawHref.split('#');
      // Public static asset?
      if (/\.(svg|png|jpg|jpeg|webp|ico|txt|json)$/i.test(routePart)) {
        const assetPath = path.join(DOCS_DIR, 'public', routePart.replace(/^\//, ''));
        if (!fs.existsSync(assetPath)) {
          errors.push(`${path.relative(REPO_ROOT, f)}:${i + 1}: missing public asset "${routePart}"`);
        }
        continue;
      }

      const resolvedRoute = routePart.startsWith('/')
        ? routePart
        : '/' + path.posix.normalize(path.posix.join(path.posix.dirname(routeFromFile(f)), routePart));
      const targetFile = resolveRouteToFile(resolvedRoute);
      if (!targetFile) {
        errors.push(`${path.relative(REPO_ROOT, f)}:${i + 1}: broken internal link "${rawHref}"`);
      } else if (anchor && !fileAnchors.get(targetFile)?.has(anchor)) {
        errors.push(
          `${path.relative(REPO_ROOT, f)}:${i + 1}: broken anchor "#${anchor}" on target "${path.relative(REPO_ROOT, targetFile)}"`,
        );
      }
    }
  }
}

// 3. Verify all 30 `pact` CLI subcommands appear in `site/docs/reference/cli.md`
const EXPECTED_CLI_SUBCOMMANDS = [
  'repl', 'run', 'test', 'check', 'fmt', 'verify', 'builtins', 'doc',
  'keygen', 'new', 'dev', 'devnet', 'codegen', 'build', 'zk', 'deploy',
  'add', 'remove', 'update', 'vendor', 'send', 'local', 'poll',
  'account', 'key', 'sign', 'combine-sigs', 'request', 'lsp', 'server',
];
const cliDocPath = path.join(DOCS_DIR, 'reference/cli.md');
if (fs.existsSync(cliDocPath)) {
  const cliText = fs.readFileSync(cliDocPath, 'utf8');
  for (const cmd of EXPECTED_CLI_SUBCOMMANDS) {
    if (!new RegExp(`\\bpact\\s+${cmd}\\b|\\\`${cmd}\\\``).test(cliText)) {
      errors.push(`CLI subcommand "${cmd}" missing from site/docs/reference/cli.md`);
    }
  }
  const EXPECTED_PACTUP_SUBCOMMANDS = [
    'init', 'install', 'update', 'show', 'use', 'default', 'alias', 'unalias',
    'ls', 'ls-remote', 'current', 'which', 'exec', 'env', 'uninstall', 'self', 'completions',
  ];
  for (const cmd of EXPECTED_PACTUP_SUBCOMMANDS) {
    if (!new RegExp(`\\bpactup\\s+${cmd}\\b|\\\`${cmd}\\\``).test(cliText)) {
      errors.push(`pactup subcommand "${cmd}" missing from site/docs/reference/cli.md`);
    }
  }
} else {
  errors.push('Missing site/docs/reference/cli.md');
}

// 3b. Verify one-shot installers in scripts/ stay byte-identical to site/docs/public/
for (const scriptName of ['install.sh', 'install.ps1']) {
  const srcPath = path.join(REPO_ROOT, 'scripts', scriptName);
  const pubPath = path.join(DOCS_DIR, 'public', scriptName);
  if (!fs.existsSync(srcPath)) {
    errors.push(`Missing scripts/${scriptName}`);
  } else if (!fs.existsSync(pubPath)) {
    errors.push(`Missing site/docs/public/${scriptName}`);
  } else if (!fs.readFileSync(srcPath).equals(fs.readFileSync(pubPath))) {
    errors.push(`site/docs/public/${scriptName} drifted from scripts/${scriptName}`);
  }
}

// 4. Verify all 7 starter templates appear in `site/docs/getting-started/templates.md`
const EXPECTED_TEMPLATES = ['todo', 'token', 'nft', 'escrow', 'crowdfund', 'multisig', 'amm'];
const templatesDocPath = path.join(DOCS_DIR, 'getting-started/templates.md');
if (fs.existsSync(templatesDocPath)) {
  const tplText = fs.readFileSync(templatesDocPath, 'utf8');
  for (const tpl of EXPECTED_TEMPLATES) {
    if (!new RegExp(`\\b${tpl}\\b`, 'i').test(tplText)) {
      errors.push(`Starter template "${tpl}" missing from site/docs/getting-started/templates.md`);
    }
  }
} else {
  errors.push('Missing site/docs/getting-started/templates.md');
}

// 5. Verify generated Pact 5 Builtins Reference covers all 199 files from crates/pactbox-repl/docs/
const sourceBuiltinFiles = walk(path.join(REPO_ROOT, 'crates/pactbox-repl/docs'), ['.md']);
const generatedBuiltinsDir = path.join(DOCS_DIR, 'reference/pact-builtins');
if (fs.existsSync(generatedBuiltinsDir)) {
  const generatedAll = walk(generatedBuiltinsDir, ['.md'])
    .map((f) => fs.readFileSync(f, 'utf8'))
    .join('\n');
  let missingBuiltins = 0;
  for (const src of sourceBuiltinFiles) {
    const raw = fs.readFileSync(src, 'utf8');
    const heading = raw.match(/^##\s+(.+)$/m)?.[1]?.trim();
    if (heading && !generatedAll.includes(`## ${heading}`)) {
      errors.push(`Generated builtins reference missing heading "## ${heading}" from ${path.relative(REPO_ROOT, src)}`);
      missingBuiltins++;
    }
  }
  if (missingBuiltins === 0) {
    console.log(`  Verified all ${sourceBuiltinFiles.length} Pact 5 builtin & REPL extension docs.`);
  }
} else {
  errors.push('Missing generated directory site/docs/reference/pact-builtins/');
}

// 6. Verify root README.md and all 16 npm package READMEs exist
const rootReadme = path.join(REPO_ROOT, 'README.md');
if (!fs.existsSync(rootReadme)) {
  errors.push('Missing root README.md');
}

const NPM_PACKAGE_DIRS = [
  'runtime', 'toolchain', 'react', 'wallet', 'wallet-ecko',
  'wallet-chainweaver', 'wallet-walletconnect', 'wallet-magic',
  'wallet-dev', 'dev-wallet', 'wallet-ui', 'unplugin',
  'test', 'vitest', 'rstest', 'create-pactbox-app',
];
for (const dir of NPM_PACKAGE_DIRS) {
  const p = path.join(REPO_ROOT, 'packages', dir, 'README.md');
  if (!fs.existsSync(p)) {
    errors.push(`Missing packages/${dir}/README.md`);
  }
}

// 7. Check for banned stale/inaccurate API references
const BANNED_PATTERNS = [
  { re: /@pactbox\/unplugin\/(esbuild|rollup)\b/, reason: 'esbuild/rollup unplugin entrypoints do not exist' },
  { re: /\bkda-pact-/, reason: 'retired crate prefix; use pactbox-*' },
  { re: /\bkda-chainweb-/, reason: 'retired crate prefix; use pactbox-chainweb-*' },
  { re: /\bpactbox-wasm\b/, reason: 'retired crate name; use pactbox-runtime-wasm or pactbox-toolchain-wasm' },
  { re: /@pact-toolbox\//, reason: 'retired npm scope; use @pactbox/*' },
  { re: /import\s*\{[^}]*\bpactbox\b[^}]*\}\s*from\s*['"]@pactbox\/unplugin\/rsbuild['"]/, reason: 'rsbuild entrypoint exports pluginPactbox, not pactbox' },
];

const filesToScan = [
  ...docFiles,
  ...(fs.existsSync(rootReadme) ? [rootReadme] : []),
  ...NPM_PACKAGE_DIRS.map((d) => path.join(REPO_ROOT, 'packages', d, 'README.md')).filter((p) => fs.existsSync(p)),
];

for (const f of filesToScan) {
  const content = fs.readFileSync(f, 'utf8');
  for (const { re, reason } of BANNED_PATTERNS) {
    if (re.test(content)) {
      errors.push(`${path.relative(REPO_ROOT, f)}: banned stale reference (${reason})`);
    }
  }
}

if (warnings.length > 0) {
  console.warn(`Warnings (${warnings.length}):`);
  for (const w of warnings) console.warn(`  - ${w}`);
}

if (errors.length > 0) {
  console.error(`\nDocs check FAILED with ${errors.length} error(s):`);
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}

console.log(`Docs check PASSED (${docFiles.length} doc files, ${NPM_PACKAGE_DIRS.length} package READMEs, root README.md).`);
