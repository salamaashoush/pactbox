"""Record `pact -a` and `pact -u` output for request YAML files.

Usage: python3 -I request_rec.py <request.yaml>...
A file named `u*.yaml` is formatted unsigned into `<name>.out.yaml`; any
other into `<name>.send.json` (`pact -a`) and `<name>.local.json`
(`pact -a -l`); recorded `.out.yaml` files are skipped, so a glob may
match them. Each runs in the file's directory, so `codeFile` and
`dataFile` resolve as the reference resolves them.
"""
import os
import subprocess
import sys

PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))


def record(args, cwd, out):
    run = subprocess.run([os.path.abspath(PACT)] + args, cwd=cwd, capture_output=True, check=False)
    if run.returncode != 0:
        sys.exit(f"{' '.join(args)}: exit {run.returncode}\n{run.stderr.decode()}")
    with open(os.path.join(cwd, out), "wb") as f:
        f.write(run.stdout)


for path in sys.argv[1:]:
    if path.endswith(".out.yaml"):
        continue
    cwd, name = os.path.split(os.path.abspath(path))
    stem = name.removesuffix(".yaml")
    if stem.startswith("u"):
        record(["-u", name], cwd, f"{stem}.out.yaml")
    else:
        record(["-a", name], cwd, f"{stem}.send.json")
        record(["-a", name, "-l"], cwd, f"{stem}.local.json")
