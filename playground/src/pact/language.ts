import { LanguageSupport, StreamLanguage, type StreamParser, type StringStream } from "@codemirror/language";
import { registerLanguage } from "@barqjs/arc/code";

const SPECIAL_FORMS = new Set([
  "module",
  "interface",
  "defun",
  "defcap",
  "defconst",
  "defschema",
  "deftable",
  "defpact",
  "defproperty",
  "step",
  "step-with-rollback",
  "let",
  "let*",
  "lambda",
  "if",
  "cond",
  "and",
  "or",
  "use",
  "implements",
  "bless",
  "with-capability",
  "try",
  "enforce",
  "enforce-one",
  "namespace",
  "load",
]);

const CONSTANTS = new Set(["true", "false"]);

const DELIMITERS = "()[]{},";
const NUMBER = /^-?\d+(\.\d+)?/;
const WORD = /^[^\s()[\]{},";'`:]+/;

interface State {
  inString: boolean;
  /** The previous token was `(`, so a word here is applied. */
  head: boolean;
}

/** Pact's tokens for highlighting before the language server answers. */
const parser: StreamParser<State> = {
  name: "pact",
  startState: () => ({ inString: false, head: false }),
  token(stream: StringStream, state: State) {
    if (state.inString) {
      return string(stream, state);
    }
    if (stream.eatSpace()) return null;
    const head = state.head;
    state.head = false;
    const next = stream.peek() ?? "";
    if (next === ";") {
      stream.skipToEnd();
      return "comment";
    }
    if (next === '"') {
      stream.next();
      state.inString = true;
      return string(stream, state);
    }
    if (DELIMITERS.includes(next)) {
      stream.next();
      state.head = next === "(";
      return "bracket";
    }
    if (next === "'") {
      stream.next();
      stream.match(WORD);
      return "atom";
    }
    if (next === ":") {
      stream.next();
      stream.match(/^=/) || stream.match(WORD);
      return "typeName";
    }
    if (stream.match(NUMBER)) return "number";
    if (next === "@") {
      stream.match(WORD);
      return "meta";
    }
    if (stream.match(WORD)) {
      const word = stream.current();
      if (CONSTANTS.has(word)) return "atom";
      if (head && SPECIAL_FORMS.has(word)) return "keyword";
      return head ? "variableName.function" : "variableName";
    }
    stream.next();
    return null;
  },
  languageData: {
    commentTokens: { line: ";" },
    closeBrackets: { brackets: ["(", "[", "{", '"'] },
  },
};

function string(stream: StringStream, state: State): string {
  while (!stream.eol()) {
    const ch = stream.next();
    if (ch === "\\") {
      stream.next();
    } else if (ch === '"') {
      state.inString = false;
      break;
    }
  }
  return "string";
}

export const pactLanguage = StreamLanguage.define(parser);

registerLanguage("pact", async () => new LanguageSupport(pactLanguage), ["repl"]);
