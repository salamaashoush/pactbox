#!/usr/bin/env python3
"""Record what `pact FILE` prints for the scripts below the top level of
the reference's `pact-tests/pact-tests`, which its own suite never runs.

Usage: nested_scripts.py <pact binary> <pact-tests/pact-tests dir> <out dir>

The reference's static type checker rejects most of these modules, so each
`(typecheck "...")` form is first removed, in a scratch copy of the tree,
exactly as the conformance test removes it when it reads the files. Each
script then runs from its own directory; its stdout and stderr are written
to `<out dir>/<path with / as __>.stdout` and `.stderr`.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile

TYPECHECK = re.compile(r'\(typecheck "[^"]*"\)')

pact, tests, out = sys.argv[1], sys.argv[2], sys.argv[3]
os.makedirs(out, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    tree = os.path.join(tmp, "pact-tests")
    shutil.copytree(tests, tree)
    for root, _, files in os.walk(tree):
        for f in files:
            if f.endswith(".repl"):
                p = os.path.join(root, f)
                with open(p, encoding="utf-8") as h:
                    text = h.read()
                with open(p, "w", encoding="utf-8") as h:
                    h.write(TYPECHECK.sub("", text))
    scripts = sorted(
        os.path.relpath(os.path.join(root, f), tree)
        for root, _, files in os.walk(tree)
        for f in files
        if f.endswith(".repl") and root != tree
    )
    for rel in scripts:
        d, name = os.path.split(os.path.join(tree, rel))
        r = subprocess.run([pact, name], cwd=d, capture_output=True, timeout=600)
        key = os.path.join(out, rel.replace(os.sep, "__"))
        with open(key + ".stdout", "wb") as h:
            h.write(r.stdout)
        with open(key + ".stderr", "wb") as h:
            h.write(r.stderr)
        print(rel, r.returncode)
