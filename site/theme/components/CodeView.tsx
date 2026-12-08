import type { CodeLanguage } from '../data/landingData';

interface Token {
  type:
    | 'plain'
    | 'comment'
    | 'string'
    | 'keyword'
    | 'type'
    | 'number'
    | 'attr'
    | 'fn'
    | 'key'
    | 'paren';
  value: string;
}

const PACT_KEYWORDS = new Set([
  'module',
  'interface',
  'namespace',
  'defcap',
  'defun',
  'defpact',
  'defschema',
  'deftable',
  'defconst',
  'definit',
  'with-capability',
  'with-read',
  'with-default-read',
  'install-capability',
  'require-capability',
  'compose-capability',
  'emit-event',
  'enforce',
  'enforce-one',
  'enforce-guard',
  'enforce-keyset',
  'step',
  'step-with-rollback',
  'yield',
  'resume',
  'let',
  'let*',
  'if',
  'cond',
  'implements',
  'use',
  'property',
  'invariant',
  'forall',
  'column-written',
  'row-enforced',
  'true',
  'false',
  'and',
  'or',
  'not',
]);

const PACT_BUILTINS = new Set([
  'zk.witness',
  'zk.disclose',
  'hash-poseidon',
  'hash',
  'read',
  'insert',
  'update',
  'write',
  'at',
  'bind',
  'format',
  'create-principal',
  'create-capability-guard',
  'create-table',
  'read-keyset',
  'coin.transfer',
  'marmalade-v2.ledger.mint',
]);

const PACT_TYPES = new Set([
  'string',
  'decimal',
  'integer',
  'bool',
  'guard',
  'time',
  'object',
  'list',
  'keyset',
  'module',
]);

const TS_KEYWORDS = new Set([
  'as',
  'async',
  'await',
  'const',
  'default',
  'else',
  'export',
  'false',
  'for',
  'from',
  'function',
  'if',
  'import',
  'in',
  'let',
  'new',
  'null',
  'of',
  'return',
  'true',
  'try',
  'type',
  'typeof',
  'undefined',
  'void',
  'while',
]);

const BASH_KEYWORDS = new Set([
  'pact',
  'pactup',
  'pactbox-chainweb-node',
  'pactbox-chainweb-miner',
  'pactbox-chainweb-indexer',
  'cargo',
  'npx',
  'npm',
  'bun',
  'curl',
]);

function tokenizePactLine(line: string): Token[] {
  const tokens: Token[] = [];
  const regex =
    /(;.*$|"(?:\\.|[^"\\])*"|@[a-zA-Z0-9_-]+|:[a-zA-Z][a-zA-Z0-9_-]*(?:\{[a-zA-Z0-9_.-]+\})?|'[a-zA-Z0-9_-]+|[()[\]{}]|-?\b\d+(?:\.\d+)?\b|[a-zA-Z_][a-zA-Z0-9_.*?!-]*)/g;
  let lastIndex = 0;
  let match = regex.exec(line);

  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push({
        type: 'plain',
        value: line.slice(lastIndex, match.index),
      });
    }
    const val = match[0];
    if (val.startsWith(';')) {
      tokens.push({ type: 'comment', value: val });
    } else if (val.startsWith('"')) {
      tokens.push({ type: 'string', value: val });
    } else if (val.startsWith('@')) {
      tokens.push({ type: 'attr', value: val });
    } else if (val.startsWith(':')) {
      const inner = val.slice(1).split('{')[0] ?? '';
      tokens.push({
        type: PACT_TYPES.has(inner) ? 'type' : 'type',
        value: val,
      });
    } else if (val.startsWith("'")) {
      tokens.push({ type: 'key', value: val });
    } else if (/^[()[\]{}]$/.test(val)) {
      tokens.push({ type: 'paren', value: val });
    } else if (/^-?\d/.test(val)) {
      tokens.push({ type: 'number', value: val });
    } else if (PACT_KEYWORDS.has(val)) {
      tokens.push({ type: 'keyword', value: val });
    } else if (PACT_BUILTINS.has(val) || val.startsWith('zk.')) {
      tokens.push({ type: 'fn', value: val });
    } else if (/^[A-Z][A-Z0-9_-]{2,}$/.test(val)) {
      tokens.push({ type: 'type', value: val });
    } else {
      tokens.push({ type: 'plain', value: val });
    }
    lastIndex = regex.lastIndex;
    match = regex.exec(line);
  }

  if (lastIndex < line.length) {
    tokens.push({ type: 'plain', value: line.slice(lastIndex) });
  }
  return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
}

function tokenizeLine(line: string, language: CodeLanguage): Token[] {
  if (language === 'pact') {
    return tokenizePactLine(line);
  }

  if (language === 'toml') {
    const trimmed = line.trimStart();
    if (trimmed.startsWith('#')) {
      return [{ type: 'comment', value: line }];
    }
    if (trimmed.startsWith('[')) {
      return [{ type: 'attr', value: line }];
    }
    const eqIdx = line.indexOf('=');
    if (eqIdx > 0) {
      const left = line.slice(0, eqIdx);
      const right = line.slice(eqIdx + 1);
      const tokens: Token[] = [
        { type: 'key', value: left },
        { type: 'plain', value: '=' },
      ];
      // Highlight inline tables, arrays, strings, numbers, booleans in TOML values
      const valRegex =
        /("[^"]*"|'[^']*'|\b(?:true|false)\b|\b\d+(?:\.\d+)?\b|\b[a-zA-Z0-9_-]+(?=\s*=))/g;
      let last = 0;
      let m = valRegex.exec(right);
      while (m !== null) {
        if (m.index > last) {
          tokens.push({ type: 'plain', value: right.slice(last, m.index) });
        }
        const v = m[0];
        if (v.startsWith('"') || v.startsWith("'")) {
          tokens.push({ type: 'string', value: v });
        } else if (v === 'true' || v === 'false') {
          tokens.push({ type: 'keyword', value: v });
        } else if (/^\d/.test(v)) {
          tokens.push({ type: 'number', value: v });
        } else {
          tokens.push({ type: 'key', value: v });
        }
        last = valRegex.lastIndex;
        m = valRegex.exec(right);
      }
      if (last < right.length) {
        tokens.push({ type: 'plain', value: right.slice(last) });
      }
      return tokens;
    }
    return [{ type: 'plain', value: line }];
  }

  if (language === 'json') {
    const tokens: Token[] = [];
    const regex = /("[^"]*")(\s*:)?|\b(true|false|null)\b|\b\d+(?:\.\d+)?\b/g;
    let lastIndex = 0;
    let match = regex.exec(line);
    while (match !== null) {
      if (match.index > lastIndex) {
        tokens.push({
          type: 'plain',
          value: line.slice(lastIndex, match.index),
        });
      }
      if (match[1] && match[2]) {
        tokens.push({ type: 'key', value: match[1] });
        tokens.push({ type: 'plain', value: match[2] });
      } else if (match[1]) {
        tokens.push({ type: 'string', value: match[1] });
      } else if (match[3]) {
        tokens.push({ type: 'keyword', value: match[3] });
      } else {
        tokens.push({ type: 'number', value: match[0] });
      }
      lastIndex = regex.lastIndex;
      match = regex.exec(line);
    }
    if (lastIndex < line.length) {
      tokens.push({ type: 'plain', value: line.slice(lastIndex) });
    }
    return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
  }

  if (language === 'bash') {
    const trimmed = line.trimStart();
    if (trimmed.startsWith('#')) {
      return [{ type: 'comment', value: line }];
    }
    const tokens: Token[] = [];
    const regex =
      /(#.*$|"[^"]*"|'[^']*'|--?[a-zA-Z0-9-]+|\$[A-Z0-9_]+|\b[A-Z][A-Z0-9_]+(?==)|\b[a-z][a-zA-Z0-9_-]*\b)/g;
    let lastIndex = 0;
    let match = regex.exec(line);
    while (match !== null) {
      if (match.index > lastIndex) {
        tokens.push({
          type: 'plain',
          value: line.slice(lastIndex, match.index),
        });
      }
      const val = match[0];
      if (val.startsWith('#')) {
        tokens.push({ type: 'comment', value: val });
      } else if (val.startsWith('"') || val.startsWith("'")) {
        tokens.push({ type: 'string', value: val });
      } else if (val.startsWith('-')) {
        tokens.push({ type: 'attr', value: val });
      } else if (val.startsWith('$') || /^[A-Z][A-Z0-9_]+$/.test(val)) {
        tokens.push({ type: 'type', value: val });
      } else if (BASH_KEYWORDS.has(val)) {
        tokens.push({ type: 'keyword', value: val });
      } else {
        tokens.push({ type: 'plain', value: val });
      }
      lastIndex = regex.lastIndex;
      match = regex.exec(line);
    }
    if (lastIndex < line.length) {
      tokens.push({ type: 'plain', value: line.slice(lastIndex) });
    }
    return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
  }

  // TypeScript / TSX tokenizer
  const tokens: Token[] = [];
  const regex =
    /(\/\/.*$|"[^"]*"|'[^']*'|`[^`]*`|\b\d+(?:\.\d+)?\b|<\/?[A-Z][A-Za-z0-9]*|\b[A-Z][A-Za-z0-9_]*\b|\b[a-z_][a-zA-Z0-9_]*(?=\s*\()|\b[a-z_][a-zA-Z0-9_]*\b)/g;
  let lastIndex = 0;
  let match = regex.exec(line);
  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push({
        type: 'plain',
        value: line.slice(lastIndex, match.index),
      });
    }
    const val = match[0];
    if (val.startsWith('//')) {
      tokens.push({ type: 'comment', value: val });
    } else if (
      val.startsWith('"') ||
      val.startsWith("'") ||
      val.startsWith('`')
    ) {
      tokens.push({ type: 'string', value: val });
    } else if (/^\d/.test(val)) {
      tokens.push({ type: 'number', value: val });
    } else if (val.startsWith('<')) {
      tokens.push({ type: 'type', value: val });
    } else if (TS_KEYWORDS.has(val)) {
      tokens.push({ type: 'keyword', value: val });
    } else if (/^[A-Z]/.test(val)) {
      tokens.push({ type: 'type', value: val });
    } else if (line[regex.lastIndex] === '(') {
      tokens.push({ type: 'fn', value: val });
    } else {
      tokens.push({ type: 'plain', value: val });
    }
    lastIndex = regex.lastIndex;
    match = regex.exec(line);
  }
  if (lastIndex < line.length) {
    tokens.push({ type: 'plain', value: line.slice(lastIndex) });
  }
  return tokens.length > 0 ? tokens : [{ type: 'plain', value: '' }];
}

interface CodeLineEntry {
  number: number;
  tokens: Array<Token & { offset: number }>;
}

function buildLines(code: string, language: CodeLanguage): CodeLineEntry[] {
  const rawLines = code.split('\n');
  const result: CodeLineEntry[] = [];
  for (let i = 0; i < rawLines.length; i++) {
    const rawTokens = tokenizeLine(rawLines[i]!, language);
    let offset = 0;
    const tokens = rawTokens.map((tok) => {
      const entry = { ...tok, offset };
      offset += tok.value.length || 1;
      return entry;
    });
    result.push({ number: i + 1, tokens });
  }
  return result;
}

interface CodeViewProps {
  code: string;
  language: CodeLanguage;
  showLineNumbers?: boolean;
}

export function CodeView({
  code,
  language,
  showLineNumbers = true,
}: CodeViewProps) {
  const lines = buildLines(code, language);

  return (
    <pre className="kda-codeview" data-lang={language}>
      <code>
        {lines.map((line) => (
          <span key={line.number} className="kda-code-line">
            {showLineNumbers && (
              <span className="kda-code-ln" aria-hidden="true">
                {line.number}
              </span>
            )}
            <span className="kda-code-content">
              {line.tokens.map((tok) =>
                tok.type === 'plain' ? (
                  <span key={tok.offset}>{tok.value}</span>
                ) : (
                  <span key={tok.offset} className={`kda-tok-${tok.type}`}>
                    {tok.value}
                  </span>
                ),
              )}
            </span>
          </span>
        ))}
      </code>
    </pre>
  );
}
