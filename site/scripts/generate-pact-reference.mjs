#!/usr/bin/env node
/**
 * Generates the Pact 5 Builtins & REPL Reference under
 * `site/docs/reference/pact-builtins/` directly from the canonical markdown
 * pages in `crates/kda-pact-repl/docs/` (the same source embedded by the
 * REPL, LSP hover/completions, `pact doc`, and bindings).
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..', '..');
const SOURCE_BUILTINS = path.join(REPO_ROOT, 'crates/kda-pact-repl/docs/builtins');
const SOURCE_EXTENSIONS = path.join(REPO_ROOT, 'crates/kda-pact-repl/docs/extensions/Repl');
const OUT_DIR = path.join(REPO_ROOT, 'site/docs/reference/pact-builtins');

// Mirrors `crates/kda-pact-repl/src/docs.rs::native_of`
const OPERATOR_MAP = {
  neq: '!=',
  'bitwise-and': '&',
  mult: '*',
  add: '+',
  sub: '-',
  div: '/',
  lt: '<',
  leq: '<=',
  eq: '=',
  gt: '>',
  geq: '>=',
  pow: '^',
  'and-q': 'and?',
  'not-q': 'not?',
  'or-q': 'or?',
  'bitwise-or': '|',
  'bitwise-reverse': '~',
};

// Rewrite upstream Pact doc links to local kadena-rs docs routes.
const LINK_REWRITES = new Map([
  ['/pact-5/general/define-namespace', '/reference/pact-builtins/general#define-namespace'],
  ['/pact-5/repl/env-verifiers', '/reference/pact-builtins/repl#env-verifiers'],
  ['/pact-5/repl/env-sigs', '/reference/pact-builtins/repl#env-sigs'],
  ['/pact-5/time/time-functions#time-formats', '/reference/pact-builtins/time'],
  ['/guides/contracts/howto-deploy-contracts', '/pact-guide/deployment'],
  ['/smart-contracts/accounts', '/pact-guide/language-and-capabilities'],
  ['/api/data-models', '/reference/pact-builtins/'],
]);

const CATEGORIES = [
  {
    dir: 'General',
    slug: 'general',
    title: 'General Builtins',
    description:
      'Core Pact 5 functions for lists, strings, objects, math, hashing, Base64, namespaces, defpacts, modules, and principals.',
  },
  {
    dir: 'Database',
    slug: 'database',
    title: 'Database Builtins',
    description:
      'Table creation, typed reads and writes, key enumeration, transactional history queries, and SQL-free table selection.',
  },
  {
    dir: 'Operators',
    slug: 'operators',
    title: 'Operators',
    description:
      'Arithmetic, comparison, boolean, bitwise, and predicate-combining operators (`+`, `-`, `*`, `/`, `and?`, `or?`, `not?`, etc.).',
  },
  {
    dir: 'Capabilities',
    slug: 'capabilities',
    title: 'Capabilities',
    description:
      'Capability acquisition, enforcement, composition, event emission, and managed capability guards.',
  },
  {
    dir: 'Guards',
    slug: 'guards',
    title: 'Guards',
    description:
      'Keyset, capability, module, user, and principal guard creation, inspection, and enforcement.',
  },
  {
    dir: 'Keysets',
    slug: 'keysets',
    title: 'Keysets',
    description:
      'Defining, reading, enforcing, and evaluating threshold keyset predicates (`keys-all`, `keys-any`, `keys-2`).',
  },
  {
    dir: 'Time',
    slug: 'time',
    title: 'Time Builtins',
    description:
      'UTC timestamp parsing, formatting, arithmetic (`add-time`, `diff-time`), and duration helpers (`days`, `hours`, `minutes`).',
  },
  {
    dir: 'Commitments',
    slug: 'commitments',
    title: 'Commitments & Cryptography',
    description:
      'Cryptographic hashing (`hash`, `hash-keccak256`, `hash-poseidon`) and commitment primitives.',
  },
  {
    dir: 'SPV',
    slug: 'spv',
    title: 'SPV Builtins',
    description:
      'Cross-chain Simple Payment Verification (`verify-spv`) for bridging state across Chainweb chains.',
  },
  {
    dir: 'ZK',
    slug: 'zk',
    title: 'ZK & Pairing Builtins',
    description:
      'BN254 elliptic curve operations (`point-add`, `scalar-mult`, `pairing-check`) powering on-chain Groth16 verification.',
  },
  {
    dir: 'Repl',
    slug: 'repl',
    title: 'REPL Builtins',
    description:
      'Standard Pact 5 REPL functions for transaction framing, signer simulation, gas inspection, assertions, and environment control.',
  },
];

/**
 * Escapes raw JSX-like `<tag>` and `{expr}` outside fenced code blocks and
 * inline backticks so Rspress's MDX compiler parses every upstream doc cleanly.
 */
function sanitizeForMdx(markdown) {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  let inFence = false;
  const out = [];

  for (let line of lines) {
    const trimmed = line.trimStart();
    if (trimmed.startsWith('```')) {
      if (!inFence) {
        // Normalize legacy `lisp` fences in upstream docs to `pact` so Shiki
        // highlights every builtin example with the repository's Pact 5 grammar.
        const fenceLang = trimmed.slice(3).trim();
        if (fenceLang === 'lisp') {
          line = line.replace(/^(\s*)```lisp\b/, '$1```pact');
        }
      }
      inFence = !inFence;
      out.push(line);
      continue;
    }

    if (inFence) {
      out.push(line);
      continue;
    }

    // Rewrite upstream relative links
    line = line.replace(/\]\(([^)]+)\)/g, (full, href) => {
      const replacement = LINK_REWRITES.get(href);
      return replacement ? `](${replacement})` : full;
    });

    // Split by inline code spans (`...`) and escape `<` / `{` / `}` only outside code spans
    const parts = line.split(/(`+[^`]*`+)/g);
    for (let i = 0; i < parts.length; i += 2) {
      parts[i] = parts[i]
        .replace(/<(?=[A-Za-z_!?/])/g, '&lt;')
        .replace(/\{/g, '&#123;')
        .replace(/\}/g, '&#125;');
    }
    out.push(parts.join(''));
  }

  // Defensively close any unclosed fenced code block in upstream reference docs
  // (e.g., `Repl/env-events.md`) so one entry cannot swallow subsequent sections.
  if (inFence) {
    out.push('```');
  }

  return out.join('\n').trim();
}

function extractSummary(markdown) {
  const lines = markdown.replace(/\r\n/g, '\n').split('\n');
  for (const raw of lines) {
    const line = raw.trim();
    if (!line || line.startsWith('#') || line.startsWith('|') || line.startsWith('```')) {
      continue;
    }
    // Strip markdown links and collapse whitespace
    const clean = line
      .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
      .replace(/\|/g, '\\|')
      .trim();
    return clean.length > 140 ? `${clean.slice(0, 137)}...` : clean;
  }
  return '';
}

function slugifyHeading(heading) {
  return heading
    .replace(/`([^`]+)`/g, '$1')
    .toLowerCase()
    .replace(/[^\w\s-]/g, '')
    .replace(/\s/g, '-');
}

function readEntries(dirPath) {
  const files = fs
    .readdirSync(dirPath)
    .filter((f) => f.endsWith('.md'))
    .sort((a, b) => a.localeCompare(b));

  return files.map((file) => {
    const stem = file.slice(0, -3);
    const displayName = OPERATOR_MAP[stem] ?? stem;
    const raw = fs.readFileSync(path.join(dirPath, file), 'utf8');
    const firstHeadingMatch = raw.match(/^##\s+(.+)$/m);
    const headingText = firstHeadingMatch ? firstHeadingMatch[1].trim() : displayName;
    const anchor = slugifyHeading(headingText);
    const summary = extractSummary(raw);
    const body = sanitizeForMdx(raw);
    return { stem, displayName, headingText, anchor, summary, body, file };
  });
}

function buildCategoryPage({ title, description, sourceRel, entries }) {
  const header = [
    '---',
    `title: ${JSON.stringify(title)}`,
    `description: ${JSON.stringify(description)}`,
    '---',
    '',
    `<!-- Auto-generated from ${sourceRel} by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->`,
    '',
    `# ${title}`,
    '',
    `${description} Generated directly from \`${sourceRel}\` — the exact documentation embedded in \`pact repl\`, \`pact doc\`, and the Pact 5 language server.`,
    '',
    `> **${entries.length} documented functions** in this category. Run \`pact doc <name>\` in your terminal or hover any symbol in your editor to inspect the same reference inline.`,
    '',
    '| Function | Summary |',
    '| --- | --- |',
    ...entries.map((e) => {
      const safeDisplay = e.displayName.replace(/\|/g, '\\|');
      const label =
        e.displayName === e.stem
          ? `\`${safeDisplay}\``
          : `\`${safeDisplay}\` (\`${e.stem}\`)`;
      const safeSummary = sanitizeForMdx(e.summary);
      return `| [${label}](#${e.anchor}) | ${safeSummary} |`;
    }),
    '',
    '---',
    '',
  ].join('\n');

  const sections = entries.map((e) => `${e.body}\n`).join('\n---\n\n');
  return `${header}${sections}`;
}

function main() {
  fs.mkdirSync(OUT_DIR, { recursive: true });

  const categorySummaries = [];
  let totalCount = 0;

  for (const cat of CATEGORIES) {
    const dirPath = path.join(SOURCE_BUILTINS, cat.dir);
    const entries = readEntries(dirPath);
    totalCount += entries.length;

    const md = buildCategoryPage({
      title: cat.title,
      description: cat.description,
      sourceRel: `crates/kda-pact-repl/docs/builtins/${cat.dir}/`,
      entries,
    });
    fs.writeFileSync(path.join(OUT_DIR, `${cat.slug}.md`), md, 'utf8');
    categorySummaries.push({ ...cat, count: entries.length, entries });
  }

  // Extensions (kadena-rs REPL extensions for multi-chain, ZK, Midnight, formal verify)
  const extEntries = readEntries(SOURCE_EXTENSIONS);
  totalCount += extEntries.length;
  const extMeta = {
    slug: 'repl-extensions',
    title: 'REPL Extensions (kadena-rs)',
    description:
      'kadena-rs REPL builtins for multi-chain SPV simulation, formal verification (`verify`), target switching (`env-target`), ZK witness/audit helpers, and contract deployment.',
  };
  const extMd = buildCategoryPage({
    ...extMeta,
    sourceRel: 'crates/kda-pact-repl/docs/extensions/Repl/',
    entries: extEntries,
  });
  fs.writeFileSync(path.join(OUT_DIR, `${extMeta.slug}.md`), extMd, 'utf8');
  categorySummaries.push({ ...extMeta, count: extEntries.length, entries: extEntries });

  // Index overview page
  const indexMd = [
    '---',
    'title: "Pact 5 Builtins & REPL Reference"',
    `description: "Complete reference of all ${totalCount} Pact 5 builtin functions and kadena-rs REPL extensions, auto-generated from the compiler and LSP documentation source."`,
    '---',
    '',
    '<!-- Auto-generated by site/scripts/generate-pact-reference.mjs. Do not edit by hand. -->',
    '',
    '# Pact 5 Builtins & REPL Reference',
    '',
    `Every builtin documented across these **12 categories (${totalCount} pages total)** is generated directly from \`crates/kda-pact-repl/docs/\` — the single source of truth embedded in \`pact repl\`, \`pact doc <name>\`, \`pact lsp\` hover/completion hints, and \`@pact-toolbox/toolchain\`.`,
    '',
    ':::tip Query from your terminal or REPL',
    'Run `pact doc map` or `pact builtins` from the CLI, or type a bare builtin name inside `pact repl` (for example `pact> map`) to view the exact same documentation locally.',
    ':::',
    '',
    '## Categories',
    '',
    '| Category | Functions | Focus |',
    '| --- | ---: | --- |',
    ...categorySummaries.map(
      (c) => `| [${c.title}](/reference/pact-builtins/${c.slug}) | ${c.count} | ${c.description} |`,
    ),
    '',
    '## Operator Aliases & Shared Pages',
    '',
    'In `crates/kda-pact-repl/src/docs.rs`, symbolic operators map to word-based file stems (`+` -> `add`, `!=` -> `neq`, `and?` -> `and-q`), and a few closely related builtins share a single reference page:',
    '',
    '- `begin-named-tx` shares [`begin-tx`](/reference/pact-builtins/repl#begin-tx)',
    '- `continue-pact-with-rollback`, `continue-pact-rollback-yield`, and `continue-pact-rollback-yield-object` share [`continue-pact`](/reference/pact-builtins/repl#continue-pact)',
    '- `enforce-pact-version-range` shares [`enforce-pact-version`](/reference/pact-builtins/general#enforce-pact-version)',
    '- `env-set-gas` shares [`env-gas`](/reference/pact-builtins/repl#env-gas)',
    '- `expect-failure-match` shares [`expect-failure`](/reference/pact-builtins/repl#expect-failure)',
    '- `keys` appears in both [Database](/reference/pact-builtins/database#keys) (table keys) and [Keysets](/reference/pact-builtins/keysets#keys) (keyset helpers)',
    '',
  ].join('\n');

  fs.writeFileSync(path.join(OUT_DIR, 'index.md'), indexMd, 'utf8');
  console.log(
    `Generated Pact 5 Builtins Reference: ${totalCount} entries across ${categorySummaries.length} categories in site/docs/reference/pact-builtins/`,
  );
}

main();
