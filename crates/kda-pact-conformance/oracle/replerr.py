"""Record the REPL's error text (first line, location stripped) per case."""
import json, os, subprocess, sys, tempfile
PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))
for case in open(sys.argv[1]).read().split("\n----\n"):
    case = case.strip("\n")
    with tempfile.NamedTemporaryFile("w", suffix=".repl") as f:
        f.write('(env-data {"ks": ["k1"], "a": 1})\n' + case + "\n")
        f.flush()
        p = subprocess.run([PACT, f.name], capture_output=True, text=True)
    line = p.stderr.splitlines()[0] if p.stderr else ""
    msg = line.split(": ", 1)[1] if ": " in line else line
    print(json.dumps({"code": case, "repl": msg}))
