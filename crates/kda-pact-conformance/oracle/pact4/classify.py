#!/usr/bin/env python3
import json, os, re, sys
from collections import Counter, defaultdict
from compare import kind

OUT = os.path.dirname(os.path.abspath(__file__))
LATEST = os.path.join(os.environ.get("PACT_CORPUS", "../kadena-refs/pact-corpus"), "0", "latest")
DEF = re.compile(r"^\s*\((defun|defcap|defpact|defschema|deftable|defconst)\s+([^\s():]+)")
AT = re.compile(r"\(at (/[^:]+):(\d+):(\d+)\)")
INFN = re.compile(r" in [\w.\-]+\.([^\s.]+)$")

d = json.load(open(os.path.join(OUT, "compare.json")))


def ranges(f):
    out = []
    for i, l in enumerate(open(os.path.join(LATEST, f), errors="replace").read().splitlines(), 1):
        m = DEF.match(l)
        if m:
            out.append((i, m.group(2)))
    return out


def fn_at(rs, line):
    name = None
    for start, n in rs:
        if start <= line:
            name = n
        else:
            break
    return name


def fn_of(f, rs, key, msg, ours):
    m = INFN.search(msg)
    if m and kind(msg) in ("invalid", "vacuous", "smt-timeout"):
        return m.group(1)
    m = AT.search(msg)
    if m and os.path.basename(m.group(1)) == f:
        ln = int(m.group(2)) - (1 if ours and "." in f[:-5] else 0)
        return fn_at(rs, ln)
    if key[0] == f:
        return fn_at(rs, key[1])
    return None


ABORT = re.compile(r"^(Unable to unify field type|Cannot unify|Unable to solve overloaded function|Unable to resolve type|Invalid field in schema object|Scope checking errors|encountered unexpected non-literal for constant|could not parse)")
INVARIANT_ABORT = {"free.dummy-token-5905689.pact"}
TRANSL = ("p4-format", "p4-construct", "other")
cat = Counter()
ex = defaultdict(list)
rows = []


def add(c, f, item):
    cat[c] += 1
    ex[c].append((f, item))
    rows.append((c, f, item))


for f, r in d.items():
    if r["ours_missing"] or r["status"] != "ok":
        continue
    rs = ranges(f)
    p4_fn = defaultdict(list)  # fn -> p4 failure messages
    # Pact 4 getFunChecks/constant extraction throw ModuleCheckFailure / ModuleParseFailure on the
    # first typechecker, scope, constant or property-parse failure: no function is verified at all.
    module_level = [m for k, ms in r["p4_only"] + [(a, b) for a, b, _ in r["agree"]] for m in ms if ABORT.search(m)]
    # verifyFunctionInvariants runs analysis for every function when a table has invariants and turns
    # an analysis failure into ModuleCheckFailure, aborting the module (dummy-token: token-table invariant).
    if f in INVARIANT_ABORT:
        module_level = [m for k, ms in r["p4_only"] for m in ms][:1]
    allp4 = [(k, m) for k, ms in r["p4_only"] for m in ms] + [(k, m) for k, ms, _ in r["agree"] for m in ms]
    allours = [(k, m) for k, ms in r["ours_only"] for m in ms] + [(k, m) for k, _, ms in r["agree"] for m in ms]
    for k, m in allp4:
        p4_fn[fn_of(f, rs, k, m, False)].append(m)
    ours_fn = defaultdict(list)
    for k, m in allours:
        ours_fn[fn_of(f, rs, k, m, True)].append(m)
    shims = sorted({re.sub(r"^Unsupported operation: ([^:]+):.*", r"\1", m) for k, m in r["p4_warn"] if "substituting" in m})

    for k, ms in r["ours_only"]:
        m = ms[0]
        fn = fn_of(f, rs, k, m, True)
        kd = kind(m)
        p4m = p4_fn.get(fn, [])
        p4t = [x for x in p4m if kind(x) in TRANSL]
        item = dict(key=k, fn=fn, ours=m[:160], p4=(p4t or p4m or module_level or ["-"])[0][:160], shims=shims)
        if module_level:
            add("P4 module-level abort (" + module_level[0][:45] + ")", f, item)
        elif "is not loaded" in m:
            add("ours: dependency not loaded by our harness", f, item)
        elif p4t:
            add(f"P4 translation failure in same function [{p4t[0][:50]}]; ours {kd}", f, item)
        elif kd == "unsupported":
            add(f"ours Unsupported, P4 verifies function: {re.sub(r' [(]at .*', '', m)[13:60]}", f, item)
        elif kd == "invalid" and p4m:
            add(f"ours invalid, P4 other failure in fn: {kind(p4m[0])}", f, item)
        elif kd == "invalid":
            add("ours invalid, P4 passes function" + (" (P4 shims: " + ",".join(shims) + ")" if shims else ""), f, item)
        elif kd == "vacuous":
            add("ours vacuous, P4 not", f, item)
        else:
            add(f"ours-only {kd}", f, item)

    for k, ms in r["p4_only"]:
        m = ms[0]
        fn = fn_of(f, rs, k, m, False)
        kd = kind(m)
        om = ours_fn.get(fn, [])
        item = dict(key=k, fn=fn, p4=m[:160], ours=(om or ["-"])[0][:160])
        if module_level:
            add(f"P4-only module abort: {re.sub(r'[(:].*', '', m)[:50]}; ours in fn: {'/'.join(sorted({kind(x) for x in om})) or 'none'}", f, item)
        elif kd in TRANSL:
            okd = sorted({kind(x) for x in om}) or ["none"]
            add(f"P4-only translation failure [{re.sub(r'[(:].*', '', m)[:50]}]; ours in fn: {'/'.join(okd)}", f, item)
        else:
            add(f"P4-only {kd}; ours in fn: {'/'.join(sorted({kind(x) for x in om})) or 'none'}", f, item)

    for k, a, b in r["agree"]:
        ka, kb = sorted({kind(x) for x in a}), sorted({kind(x) for x in b})
        add("AGREE same kind" if ka == kb else f"AGREE diff kind p4={ka} ours={kb}", f, dict(key=k, p4=a[0][:160], ours=b[0][:160]))

with open(os.path.join(OUT, "classified.txt"), "w") as o:
    for c, n in sorted(cat.items(), key=lambda x: -x[1]):
        o.write(f"\n## {n}  {c}\n")
        for f, it in ex[c]:
            o.write(f"   {f} {json.dumps(it)}\n")
for c, n in sorted(cat.items(), key=lambda x: -x[1]):
    mods = len({f for f, _ in ex[c]})
    print(f"{n:4d} ({mods} mods)  {c}")
