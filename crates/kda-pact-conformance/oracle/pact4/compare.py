#!/usr/bin/env python3
import os, re, json, sys
from collections import defaultdict, Counter

OUT = os.path.dirname(os.path.abspath(__file__))
REPORTS = os.path.join(os.path.dirname(OUT), "reports")
LINE = re.compile(r"^(/[^:]*|):(\d*):?(\d*):?(OutputFailure|OutputWarning|OutputTrace|Error):\s?(.*)$")
INNER = re.compile(r"^(/[^:]+):(\d+):(\d+):\s*(.*)$")


def kind(msg):
    for pat, k in [
        ("Invalidating model found", "invalid"),
        ("Vacuous property", "vacuous"),
        ("Unsupported:", "unsupported"),
        ("could not parse", "parse"),
        ("SMT solver timeout", "smt-timeout"),
        ("timeout", "smt-timeout"),
        ("We can only analyze calls to `format`", "p4-format"),
        ("Analysis doesn't support", "p4-construct"),
        ("Unsupported operation", "unsupported-op"),
    ]:
        if pat in msg:
            return k
    return "other"


def parse(text, shift_file=None):
    fails, warns, errs = [], [], []
    for l in text.splitlines():
        m = LINE.match(l)
        if not m:
            continue
        path, ln, col, typ, msg = m.groups()
        if not path:
            im = INNER.match(msg)
            if im:
                path, ln, col, msg = im.groups()
        b = os.path.basename(path)
        # corpus.rs prepends "(namespace 'ns)\n" to namespaced module sources
        key = (b, int(ln or 0) - (1 if b == shift_file else 0), int(col or 0))
        rec = (key, msg.strip())
        {"OutputFailure": fails, "OutputWarning": warns, "Error": errs}.get(typ, []).append(rec)
    return fails, warns, errs


def main():
    runs = {r["file"]: r for r in json.load(open(os.path.join(OUT, "runs.json")))}
    result = {}
    for f, r in sorted(runs.items()):
        p4 = open(os.path.join(OUT, "runs", f + ".out"), errors="replace").read()
        rp = os.path.join(REPORTS, f + ".txt")
        ours = open(rp, errors="replace").read() if os.path.exists(rp) else None
        pf, pw, pe = parse(p4)
        status = "ok"
        if r["timeout"]:
            status = "timeout"
        elif pe or "Load failed" in p4:
            status = "load-error"
        rec = {"status": status, "p4_errors": [e[1] for e in pe][:1] + [f"{e[0]}" for e in pe][:1],
               "deps": r["deps"], "ours_missing": ours is None}
        if ours is not None:
            of, ow, oe = parse(ours, f if "." in f[:-5] else None)
            pk = defaultdict(list)
            ok = defaultdict(list)
            for k, m in pf:
                pk[k].append(m)
            for k, m in of:
                ok[k].append(m)
            rec["agree"] = [(k, pk[k], ok[k]) for k in sorted(set(pk) & set(ok))]
            rec["p4_only"] = [(k, pk[k]) for k in sorted(set(pk) - set(ok))]
            rec["ours_only"] = [(k, ok[k]) for k in sorted(set(ok) - set(pk))]
            rec["p4_warn"] = pw
            rec["ours_warn"] = ow
            rec["ours_errors"] = oe
            rec["ours_verdict"] = [l for l in ours.splitlines() if l.startswith("Verification of")]
        result[f] = rec
    json.dump(result, open(os.path.join(OUT, "compare.json"), "w"), indent=1, default=list)

    # human-readable dump
    with open(os.path.join(OUT, "compare.txt"), "w") as o:
        for f, rec in result.items():
            o.write(f"=== {f} [{rec['status']}] deps={rec['deps']}\n")
            if rec["status"] != "ok":
                o.write(f"  P4 ERROR: {rec['p4_errors']}\n")
            if rec["ours_missing"]:
                o.write("  OURS: report missing\n")
                continue
            o.write(f"  ours verdict: {rec['ours_verdict']}\n")
            for k, a, b in rec["agree"]:
                ka, kb = sorted({kind(x) for x in a}), sorted({kind(x) for x in b})
                tag = "same-kind" if ka == kb else "DIFF-kind"
                o.write(f"  AGREE {k} {tag} p4={ka} ours={kb}\n")
                if ka != kb:
                    o.write(f"     p4: {a[0][:200]}\n     ours: {b[0][:200]}\n")
            for k, a in rec["p4_only"]:
                o.write(f"  P4ONLY {k} {kind(a[0])}: {a[0][:200]}\n")
            for k, b in rec["ours_only"]:
                o.write(f"  OURSONLY {k} {kind(b[0])}: {b[0][:200]}\n")
            for k, m in rec["p4_warn"]:
                if "Direct execution" not in m:
                    o.write(f"  P4WARN {k}: {m[:200]}\n")
            for k, m in rec["ours_warn"]:
                if "Direct execution" not in m:
                    o.write(f"  OURSWARN {k}: {m[:200]}\n")
            for k, m in rec["ours_errors"]:
                o.write(f"  OURSERR {k}: {m[:200]}\n")

    st = Counter(r["status"] for r in result.values())
    cmp = [r for r in result.values() if not r["ours_missing"]]
    print("modules", len(result), dict(st), "with our report", len(cmp))
    print("agree", sum(len(r["agree"]) for r in cmp), "p4_only", sum(len(r["p4_only"]) for r in cmp),
          "ours_only", sum(len(r["ours_only"]) for r in cmp))
    print("agree diff-kind", sum(1 for r in cmp for k, a, b in r["agree"]
                                 if sorted({kind(x) for x in a}) != sorted({kind(x) for x in b})))


if __name__ == "__main__":
    main()
