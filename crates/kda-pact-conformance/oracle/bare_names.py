#!/usr/bin/env python3
"""Record what the reference prints for a script that names a native alone.

Usage: bare_names.py <pact binary> <pact-5 docs/builtins> <out file>

Every native with a documentation page (`builtinDocs`, keyed by
`normalizedNameToBuiltin` of the page's file name), the natives that share
another's page, the page names that are not natives, special forms and
keywords, and a few names in context, each run as `case.repl` (or
`case.pact`). Writes `=== <case>` and then everything the binary printed
but the line break before a closing `Load failed` line, as
`tests/bare_names.rs` reads it.
"""
import os
import subprocess
import sys
import tempfile

pact, docs, out_path = sys.argv[1], sys.argv[2], sys.argv[3]

OPERATORS = {
    "neq": "!=", "bitwise-and": "&", "mult": "*", "add": "+", "sub": "-",
    "div": "/", "lt": "<", "leq": "<=", "eq": "=", "gt": ">", "geq": ">=",
    "pow": "^", "and-q": "and?", "not-q": "not?", "or-q": "or?",
    "bitwise-or": "|", "bitwise-reverse": "~",
}

stems = set()
for category in os.listdir(docs):
    for page in os.listdir(os.path.join(docs, category)):
        if page.endswith(".md"):
            stems.add(page[:-3])
names = {OPERATORS.get(s, s) for s in stems}
names |= {s for s in stems if s in OPERATORS}
names |= {
    "begin-named-tx", "continue-pact-rollback-yield", "continue-pact-rollback-yield-object",
    "continue-pact-with-rollback", "enforce-pact-version-range", "env-set-gas",
    "expect-failure-match", "pure", "error", "suspend", "let", "let*", "lambda",
    "defun", "module", "step", "nosuch", "coin.transfer",
}
cases = [(n, "case.repl", n) for n in sorted(names)]
cases += [
    ("two names", "case.repl", "keys-2 keys-all"),
    ("repl native in a .pact file", "case.pact", "expect"),
    ("a used module's member", "case.repl",
     "(module m g (defcap g () true) (defun keys-2 () 1))\n(use m)\nkeys-2"),
]

with tempfile.TemporaryDirectory() as tmp, open(out_path, "w") as out:
    for label, file, source in cases:
        path = os.path.join(tmp, file)
        with open(path, "w") as f:
            f.write(source + "\n")
        p = subprocess.run([pact, file], cwd=tmp, capture_output=True, text=True)
        printed = p.stdout + p.stderr
        if printed.endswith("\nLoad failed\n"):
            printed = printed[: -len("Load failed\n")]
        out.write(f"=== {label}\n{printed}")
