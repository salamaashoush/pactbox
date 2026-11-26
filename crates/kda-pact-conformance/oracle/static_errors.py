#!/usr/bin/env python3
"""Record the reference REPL's error block for each case of its
StaticErrorTests suite.

Usage: static_errors.py <pact binary> <StaticErrorTests.hs> <out file>

Each case runs as `NNN-<label>.repl` (its index in the driver, three
digits), after `(env-enable-repl-natives true)` as the driver enables
them. Writes `=== NNN <label>` and then everything the binary printed but
the line break before its closing `Load failed` line. The cases are read the way
`tests/static_errors.rs` reads them, so the two must agree.
"""
import os
import re
import subprocess
import sys
import tempfile

pact, driver, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
src = open(driver).read()


def dedent(body):
    lines = body.split("\n")
    while lines and lines[0].strip() == "":
        lines.pop(0)
    while lines and lines[-1].strip() == "":
        lines.pop()
    ind = min((len(l) - len(l.lstrip(" ")) for l in lines if l.strip()), default=0)
    return "\n".join(l[ind:] for l in lines)


binds = {}
for m in re.finditer(r'let (\w+) = \[text\|(.*?)\|\] in', src, re.S):
    binds[m.group(1)] = dedent(m.group(2))
for m in re.finditer(r'let (\w+) = T\.replicate (\d+) "(.*?)" in', src):
    binds[m.group(1)] = m.group(3) * int(m.group(2))

case_re = re.compile(
    r'\(\s*"([^"]+)",\s*is\w+Error _\w+,\s*(?:\[text\|(.*?)\|\]|"((?:[^"\\]|\\.)*)")\)', re.S
)
cases = []
for m in case_re.finditer(src):
    if m.group(2) is not None:
        body = re.sub(r'\$\{?(\w+)\}?', lambda v: binds[v.group(1)], dedent(m.group(2)))
    else:
        body = m.group(3).replace('\\"', '"')
    cases.append((m.group(1), body))

with tempfile.TemporaryDirectory() as d, open(out_path, "w") as out:
    for i, (label, body) in enumerate(cases):
        name = "%03d-%s.repl" % (i, label)
        with open(os.path.join(d, name), "w") as f:
            f.write("(env-enable-repl-natives true)\n" + body + "\n")
        p = subprocess.run([pact, name], cwd=d, capture_output=True, text=True)
        text = p.stdout + p.stderr
        if text.endswith("\nLoad failed\n"):
            text = text[: -len("\nLoad failed\n")]
        out.write("=== %03d %s\n%s" % (i, label, text))
