#!/usr/bin/env python3
"""Generate and run Pact 4 verify REPL scripts for each @model module in 0/latest."""
import os, re, subprocess, sys, json
from concurrent.futures import ThreadPoolExecutor

LATEST = os.path.join(os.environ.get("PACT_CORPUS", "../kadena-refs/pact-corpus"), "0", "latest")
FIX = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "kda-pact-verify", "tests", "fixtures")
PACT = os.environ["PACT4_ORACLE"]
OUT = os.path.dirname(os.path.abspath(__file__))
ENV = dict(os.environ, PATH="/opt/homebrew/bin:" + os.environ["PATH"])

HDR = re.compile(r"\((module|interface)\s+([^\s()]+)")


MODULES = os.path.join(os.path.dirname(LATEST), "modules")
PATHS = {}


def info(fname):
    stem = fname[:-5]
    ns = stem.split(".", 1)[0] if "." in stem else None
    src = open(PATHS.get(fname, os.path.join(LATEST, fname)), errors="replace").read()
    m = HDR.search(src)
    return ns, (m.group(2) if m else None), src


files = sorted(f for f in os.listdir(LATEST) if f.endswith(".pact") and os.path.getsize(os.path.join(LATEST, f)) > 0)
by_name = {}
meta = {}
for f in files:
    ns, name, src = info(f)
    meta[f] = (ns, name, src)
    if name:
        full = f"{ns}.{name}" if ns else name
        by_name.setdefault(full, []).append(f)

# A dependency whose 0/latest file is empty falls back to the newest non-empty version in 0/modules.
fallback = {}
for f in sorted(os.listdir(MODULES), key=lambda x: int(x[:-5].rsplit("-", 1)[1]) if x[:-5].rsplit("-", 1)[1].isdigit() else 0):
    p = os.path.join(MODULES, f)
    if not f.endswith(".pact") or os.path.getsize(p) == 0 or f in meta:
        continue
    PATHS[f] = p
    ns, name, src = info(f)
    if name:
        full = f"{ns}.{name}" if ns else name
        if full not in by_name:
            fallback[full] = f
            meta[f] = (ns, name, src)
for full, f in fallback.items():
    by_name[full] = [f]
FALLBACK_USED = set(fallback.values())

targets = [f for f in files if "@model" in meta[f][2]]

KS_RE = re.compile(r"(?:enforce-keyset|keyset-ref-guard|define-keyset)\s*['\"]([^\s)\"]+)")
MOD_GOV = re.compile(r"\(module\s+[^\s()]+\s+['\"]([^\s)\"]+)")


def keysets(ns, src):
    out = []
    for k in KS_RE.findall(src) + MOD_GOV.findall(src):
        if ns and k.startswith(ns + ".") and k not in out:
            out.append(k)
    return out


def script(target, deps, verify):
    lines = [
        '(env-data {"ks": {"keys": ["admin"], "pred": "keys-all"}, "varias-admin-keyset": {"keys": ["admin"], "pred": "keys-all"}, "varias-operations-keyset": {"keys": ["admin"], "pred": "keys-all"}, "erc-address": "0x0000000000000000000000000000000000000000"})',
        '(env-keys ["admin"])',
        "(begin-tx)",
        f'(load "{LATEST}/{target}")' if target == "fungible-v2-140742.pact" else f'(load "{FIX}/fungible-v2.pact")',
        f'(load "{FIX}/fungible-xchain-v1.pact")',
        f'(load "{FIX}/coin-v5.pact")',
    ]
    seq = deps + ([] if target == "fungible-v2-140742.pact" else [target])
    # root-namespace files must load before any (namespace ...) is set
    seq = [f for f in seq if meta[f][0] is None] + [f for f in seq if meta[f][0] is not None]
    defined = set()
    for f in seq:
        ns, name, src = meta[f]
        if ns:
            if ns not in defined:
                lines.append(f"(define-namespace '{ns} (read-keyset \"ks\") (read-keyset \"ks\"))")
                defined.add(ns)
            lines.append(f"(namespace '{ns})")
            for k in keysets(ns, src):
                if k in defined:
                    continue
                defined.add(k)
                lines.append(f'(define-keyset "{k}" (read-keyset "ks"))')
        lines.append(f'(load "{PATHS.get(f, os.path.join(LATEST, f))}")')
    lines.append("(commit-tx)")
    if verify:
        ns, name, _ = meta[target]
        full = f"{ns}.{name}" if ns else name
        lines.append(f'(verify "{full}")')
    return "\n".join(lines) + "\n"


def run(path, timeout):
    try:
        p = subprocess.run([PACT, path], capture_output=True, text=True, errors="replace", timeout=timeout, env=ENV)
        return p.returncode, p.stdout + p.stderr, False
    except subprocess.TimeoutExpired as e:
        o = (e.stdout or b"")
        o = o.decode(errors="replace") if isinstance(o, bytes) else o
        return None, o, True


MISSING = [
    re.compile(r"[Ii]nterface not defined:\s*\"?([\w.\-]+)"),
    re.compile(r"[Mm]odule ([\w.\-]+) not found"),
    re.compile(r"[Mm]odule not found:?\s*\"?([\w.\-]+)"),
    re.compile(r"[Ii]nterface not found:?\s*\"?([\w.\-]+)"),
    re.compile(r"[Cc]annot resolve\s+\"?([\w.\-]+)"),
    re.compile(r"[Nn]o such module:?\s*\"?([\w.\-]+)"),
    re.compile(r"[Mm]odule or interface not found:?\s*\"?([\w.\-]+)"),
    re.compile(r"Unknown module:?\s*\"?([\w.\-]+)"),
]


def first_error(out):
    for l in out.splitlines():
        if ":Error:" in l or l.startswith("Error"):
            return l
    return None


def resolve(target, cur_ns, missing):
    cands = [missing]
    if "." not in missing:
        if cur_ns:
            cands.insert(0, f"{cur_ns}.{missing}")
    for c in cands:
        if c in by_name:
            return by_name[c][0]
    # allow trailing qualifier like ns.mod.member
    parts = missing.split(".")
    for i in range(len(parts) - 1, 0, -1):
        c = ".".join(parts[:i])
        if c in by_name:
            return by_name[c][0]
        if cur_ns and f"{cur_ns}.{c}" in by_name:
            return by_name[f"{cur_ns}.{c}"][0]
    return None


def process(target):
    base = os.path.join(OUT, "runs", target)
    deps = []
    log = []
    for _ in range(12):
        sp = base + ".load.repl"
        open(sp, "w").write(script(target, deps, False))
        rc, out, to = run(sp, 120)
        err = first_error(out) if not to else None
        if to or not err:
            break
        log.append(err)
        mname = None
        for rx in MISSING:
            m = rx.search(err)
            if m:
                mname = m.group(1).rstrip('".,')
                break
        if not mname:
            break
        # find which file the error is in, to pick the namespace for unqualified names
        efile = os.path.basename(err.split(":", 1)[0])
        ens = meta[efile][0] if efile in meta else meta[target][0]
        dep = resolve(target, ens, mname)
        if not dep or dep == target:
            break
        if dep in deps:
            if efile in deps and deps.index(dep) > deps.index(efile):
                deps.remove(dep)
            else:
                break
        deps.insert(deps.index(efile) if efile in deps else len(deps), dep)
    sp = base + ".repl"
    open(sp, "w").write(script(target, deps, True))
    rc, out, to = run(sp, 120)
    open(base + ".out", "w").write(out)
    return {"file": target, "deps": deps, "dep_log": log, "rc": rc, "timeout": to}


if __name__ == "__main__":
    os.makedirs(os.path.join(OUT, "runs"), exist_ok=True)
    sel = sys.argv[1:] or targets
    with ThreadPoolExecutor(4) as ex:
        res = list(ex.map(process, sel))
    json.dump(res, open(os.path.join(OUT, "runs.json"), "w"), indent=1)
    for r in res:
        print(r["file"], r["deps"], "TIMEOUT" if r["timeout"] else r["rc"], r["dep_log"][-1:] )
