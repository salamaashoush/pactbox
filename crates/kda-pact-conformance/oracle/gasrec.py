"""Record table-model milligas for expressions through the REPL.

Cases are separated by '----'. A case may have setup forms, then a line ';;;',
then the measured forms. Prints one JSON line per case: {setup, code, milligas,
error}."""
import json
import os
import subprocess
import sys
import tempfile

PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))

for case in open(sys.argv[1]).read().split("\n----\n"):
    case = case.strip("\n")
    setup, code = case.split("\n;;;\n") if "\n;;;\n" in case else ("", case)
    src = '(env-data {"a": 1, "ks": ["k1"]})\n' + (setup + "\n" if setup else "") + '(env-gasmodel "table")\n(env-gaslimit 100000000000)\n(env-set-milligas 0)\n' + \
        code + '\n(env-milligas)\n'
    with tempfile.NamedTemporaryFile("w", suffix=".repl") as f:
        f.write(src)
        f.flush()
        p = subprocess.run([PACT, "-t", f.name], capture_output=True, text=True)
    lines = [l for l in p.stdout.splitlines() if ":Trace: " in l]
    last = lines[-1].split(":Trace: ", 1)[1] if lines else None
    err = None
    mg = None
    if p.returncode != 0:
        err = p.stderr.strip().splitlines()[0] if p.stderr.strip() else "?"
    else:
        mg = int(last)
    print(json.dumps({"setup": setup, "code": code, "milligas": mg, "error": err}))
