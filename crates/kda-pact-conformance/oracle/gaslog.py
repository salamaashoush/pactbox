"""Record the REPL's gas log (`env-gaslog`) under the table model.

Cases are separated by '----'. A case may have setup forms, then a line ';;;',
then the measured forms. The script the REPL runs is the data line, the setup,
the gas line, the measured forms and the trailer, each starting on its own
line, so a replay can blank the REPL-only lines and keep every position.
Prints one JSON line per case: {setup, code, log, error}, where each log
entry is [args, start line, start column, end line, end column, milligas].
"""
import json
import os
import re
import subprocess
import sys
import tempfile

PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))
DATA = '(env-data {"a": 1, "ks": ["k1"]})'
GAS = '(env-gasmodel "table")(env-gaslimit 100000000000)(env-gaslog)'
TRAILER = '(map (print) (env-gaslog))'
ENTRY = re.compile(r'^(.*) \S+:(\d+):(\d+)-(\d+):(\d+): (\d+)mG$')

for case in open(sys.argv[1]).read().split("\n----\n"):
    case = case.strip("\n")
    setup, code = case.split("\n;;;\n") if "\n;;;\n" in case else ("", case)
    src = "\n".join([DATA, setup, GAS, code, TRAILER]) + "\n"
    with tempfile.NamedTemporaryFile("w", suffix=".repl") as f:
        f.write(src)
        f.flush()
        p = subprocess.run([PACT, "-t", f.name], capture_output=True, text=True)
    log, err = [], None
    if p.returncode != 0:
        err = p.stderr.strip().splitlines()[0] if p.stderr.strip() else "?"
    else:
        for line in p.stdout.splitlines():
            if ":Print: " not in line:
                continue
            text = line.split(":Print: ", 1)[1][1:-1]
            m = ENTRY.match(text)
            if m:
                log.append([m.group(1)] + [int(m.group(i)) for i in range(2, 7)])
    print(json.dumps({"setup": setup, "code": code, "log": log, "error": err}))
