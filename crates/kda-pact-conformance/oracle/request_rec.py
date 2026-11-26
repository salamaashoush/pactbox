"""Record `pact -a` and `pact -u` output for request YAML files.

Usage: python3 -I request_rec.py <request.yaml>...
A file named `u*.yaml` is formatted unsigned into `<name>.out.yaml`; one
named `e*.yaml` must fail `pact -a`, and its error message (the text after
`pact: `, without GHC's `user error (...)` wrapper and call stacks) goes to
`<name>.err`; any other goes into `<name>.send.json` (`pact -a`) and
`<name>.local.json` (`pact -a -l`). Recorded `.out.yaml` files are skipped,
so a glob may match them. Each runs in the file's directory, so `codeFile`
and `dataFile` resolve as the reference resolves them.
"""
import os
import subprocess
import sys

PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))


def run(args, cwd):
    return subprocess.run([os.path.abspath(PACT)] + args, cwd=cwd, capture_output=True, check=False)


def record(args, cwd, out):
    done = run(args, cwd)
    if done.returncode != 0:
        sys.exit(f"{' '.join(args)}: exit {done.returncode}\n{done.stderr.decode()}")
    with open(os.path.join(cwd, out), "wb") as f:
        f.write(done.stdout)


def error_message(stderr):
    text = stderr.decode()
    if not text.startswith("pact: "):
        sys.exit(f"unexpected stderr:\n{text}")
    text = text.removeprefix("pact: ")
    if text.startswith("user error ("):
        return text.removeprefix("user error (").split(")\nHasCallStack backtrace:")[0]
    return text.split("\nCallStack (from HasCallStack):")[0]


def record_error(args, cwd, out):
    done = run(args, cwd)
    if done.returncode != 1 or done.stdout:
        sys.exit(f"{' '.join(args)}: expected a failure, got exit {done.returncode}")
    with open(os.path.join(cwd, out), "w") as f:
        f.write(error_message(done.stderr))


for path in sys.argv[1:]:
    if path.endswith(".out.yaml"):
        continue
    cwd, name = os.path.split(os.path.abspath(path))
    stem = name.removesuffix(".yaml")
    if stem.startswith("u"):
        record(["-u", name], cwd, f"{stem}.out.yaml")
    elif stem.startswith("e"):
        record_error(["-a", name], cwd, f"{stem}.err")
    else:
        record(["-a", name], cwd, f"{stem}.send.json")
        record(["-a", name, "-l"], cwd, f"{stem}.local.json")
