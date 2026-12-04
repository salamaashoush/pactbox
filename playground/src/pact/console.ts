/**
 * The REPL input as the language server reads it: a script of its own,
 * outside the workspace's root, so what it holds half-typed never lands in
 * the Problems panel.
 */
export const CONSOLE_URI = "file:///console/input.repl";

/** What closes as it is opened in the REPL. */
export const PACT_PAIRS: Readonly<Record<string, string>> = {
  "(": ")",
  "[": "]",
  "{": "}",
  '"': '"',
};

/** The REPL's first suggestions, before anything has run. */
export const PACT_STARTERS: readonly string[] = [
  "(map (+ 1) [1 2 3])",
  '(format "Hello, {}!" ["Pact 5"])',
  "(env-chain-data)",
  ":describe coin",
  ":doc with-read",
];

/**
 * Whether Enter runs the input: brackets closed, strings ended. `;` starts a
 * comment to the end of the line, and a single quote is a symbol's start
 * (`'alice`), never a string.
 */
export function isPactComplete(text: string): boolean {
  const stack: string[] = [];
  let inString = false;
  let inComment = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (inComment) {
      if (ch === "\n") inComment = false;
      continue;
    }
    if (inString) {
      if (ch === "\\") i++;
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === ";") inComment = true;
    else if (ch === '"') inString = true;
    else if (ch === "(") stack.push(")");
    else if (ch === "[") stack.push("]");
    else if (ch === "{") stack.push("}");
    else if (ch === ")" || ch === "]" || ch === "}") {
      if (stack.at(-1) === ch) stack.pop();
      else return true;
    }
  }
  return !inString && stack.length === 0;
}
