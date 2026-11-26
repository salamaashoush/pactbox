import * as path from 'path';

/** What an lcov report records for one source file, lines counted from 1. */
export interface FileCoverage {
  lines: Map<number, number>;
  functions: Map<string, { line: number; count: number }>;
  branches: Map<string, { line: number; taken: number }>;
}

function record(files: Map<string, FileCoverage>, file: string): FileCoverage {
  let found = files.get(file);
  if (!found) {
    found = { lines: new Map(), functions: new Map(), branches: new Map() };
    files.set(file, found);
  }
  return found;
}

function count(text: string): number {
  return text === '-' ? 0 : Number(text);
}

/**
 * Adds an lcov report's counts into `files`, keyed by absolute path, so the
 * reports of several runs sum. Relative `SF:` paths resolve against `base`.
 */
export function addLcov(text: string, base: string, files: Map<string, FileCoverage> = new Map()): Map<string, FileCoverage> {
  let current: FileCoverage | undefined;
  for (const raw of text.split(/\r?\n/)) {
    const colon = raw.indexOf(':');
    const tag = colon < 0 ? raw.trim() : raw.slice(0, colon);
    const fields = colon < 0 ? [] : raw.slice(colon + 1).split(',');
    switch (tag) {
      case 'SF':
        current = record(files, path.resolve(base, raw.slice(colon + 1)));
        break;
      case 'DA':
        if (current) {
          const line = Number(fields[0]);
          current.lines.set(line, (current.lines.get(line) ?? 0) + count(fields[1]));
        }
        break;
      case 'FN':
        if (current) {
          const name = fields.slice(1).join(',');
          const known = current.functions.get(name);
          current.functions.set(name, { line: Number(fields[0]), count: known?.count ?? 0 });
        }
        break;
      case 'FNDA':
        if (current) {
          const name = fields.slice(1).join(',');
          const known = current.functions.get(name) ?? { line: 0, count: 0 };
          current.functions.set(name, { line: known.line, count: known.count + count(fields[0]) });
        }
        break;
      case 'BRDA':
        if (current) {
          const key = fields.slice(0, 3).join(',');
          const known = current.branches.get(key);
          current.branches.set(key, { line: Number(fields[0]), taken: (known?.taken ?? 0) + count(fields[3]) });
        }
        break;
      case 'end_of_record':
        current = undefined;
        break;
    }
  }
  return files;
}
