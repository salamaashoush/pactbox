#!/usr/bin/env python3
"""Record the reference's transcendental results.

Usage: gen_trans.py <pact binary> <out file> [seed] [per-function count]
Writes one case per line: fn<TAB>arg...<TAB>result, result being the REPL's
rendering or `error` for the Infinity/NaN error.
"""
import random
import subprocess
import sys
from decimal import Decimal, getcontext

getcontext().prec = 400

pact, out_path = sys.argv[1], sys.argv[2]
seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
per = int(sys.argv[4]) if len(sys.argv) > 4 else 2000
rng = random.Random(seed)


def lit_int(n):
    return str(n)


def lit_dec(digits, places):
    """A decimal literal for the integer `digits` scaled by 10^-places."""
    neg = digits < 0
    s = str(abs(digits)).rjust(places + 1, "0")
    whole, frac = s[: len(s) - places], s[len(s) - places:]
    if places == 0:
        frac = "0"
    return ("-" if neg else "") + whole + "." + frac


def rand_dec(lo_mag, hi_mag, max_places=20, signed=True):
    """A random decimal with magnitude roughly 10^[lo_mag, hi_mag)."""
    places = rng.randint(0, max_places)
    mag = rng.uniform(lo_mag, hi_mag)
    total_digits = max(1, int(mag) + places)
    digits = rng.randint(1, 10 ** total_digits)
    if signed and rng.random() < 0.5:
        digits = -digits
    return lit_dec(digits, min(places, 255))


def tiny_dec(max_places=250):
    places = rng.randint(1, max_places)
    sig = rng.randint(1, 10 ** rng.randint(1, min(20, places)))
    return lit_dec(sig, places)


def near_one():
    places = rng.randint(5, 40)
    delta = rng.randint(1, 10 ** rng.randint(1, min(6, places - 1)))
    base = 10 ** places
    return lit_dec(base + (delta if rng.random() < 0.5 else -delta), places)


def any_positive():
    r = rng.random()
    if r < 0.2:
        return tiny_dec()
    if r < 0.35:
        return near_one()
    if r < 0.5:
        return lit_int(rng.randint(1, 10 ** rng.randint(1, 400)))
    if r < 0.6:
        return lit_dec(rng.randint(1, 10 ** rng.randint(1, 300)), rng.randint(0, 30))
    if r < 0.7:
        return lit_dec(2 ** rng.randint(0, 200) * rng.choice([1, 3, 5]), 0)
    return rand_dec(-3, 6, signed=False)


cases = []

# exp
exp_edges = ["0", "1", "-1", "0.0", "709.0", "710.0", "-745.0", "-746.0", "1000",
             "-1000", "10000", "-10000", "100000", "-100000", "-1000000000",
             "1000000000", "0.5", "-0.5",
             "2.302585092994045684017991454684364207601101488628772976033327900967572609677352480235997205089598298341967784042286"]
for x in exp_edges:
    cases.append(("exp", [x]))
for _ in range(per):
    r = rng.random()
    if r < 0.15:
        x = tiny_dec(60)
        if rng.random() < 0.5:
            x = "-" + x
    elif r < 0.3:
        x = lit_int(rng.randint(-2000, 2000))
    elif r < 0.4:
        x = rand_dec(2, 4, max_places=10)
    else:
        x = rand_dec(-2, 2.5)
    cases.append(("exp", [x]))

# ln
ln_edges = ["1", "1.0", "2", "10", "0.1", "0.5", "100",
            "0." + "0" * 254 + "1", "1" + "0" * 400, "1.00000000000000000000000000001",
            "0.99999999999999999999999999999"]
for x in ln_edges:
    cases.append(("ln", [x]))
for _ in range(per):
    cases.append(("ln", [any_positive()]))

# sqrt
sqrt_edges = ["0", "0.0", "1", "4", "2", "0.25", "0.01", "1" + "0" * 400,
              "0." + "0" * 254 + "1", str((2 ** 27 - 1) ** 2), str((2 ** 53 + 1) ** 2),
              str(2 ** 106), "18014398509481985", "9007199254740993"]
for x in sqrt_edges:
    cases.append(("sqrt", [x]))
for _ in range(per):
    r = rng.random()
    if r < 0.15:
        n = rng.randint(1, 2 ** rng.randint(1, 120))
        x = lit_int(n * n)
    elif r < 0.25:
        n = rng.randint(1, 10 ** rng.randint(1, 30))
        x = lit_dec(n * n, 2 * rng.randint(0, 20))
    else:
        x = any_positive()
    cases.append(("sqrt", [x]))

# log (base, x)
log_edges = [("2", "8"), ("2", "9"), ("10", "1000"), ("10", "1000.0"), ("0", "8"),
             ("0.0", "8.0"), ("2.0", "1.0"), ("0.5", "8.0"), ("3", "81"), ("3", "243.0"),
             ("10.0", "0.001"), ("1.5", "2.25"), ("2", "1" + "0" * 300)]
for b, x in log_edges:
    cases.append(("log", [b, x]))
for _ in range(per):
    r = rng.random()
    if r < 0.2:
        b = lit_int(rng.choice([2, 3, 5, 7, 10, 16, 100, rng.randint(2, 10 ** 6)]))
        x = lit_int(rng.randint(1, 10 ** rng.randint(1, 60)))
        if rng.random() < 0.3:
            x = lit_int(int(b) ** rng.randint(0, 60))
    else:
        b = any_positive()
        x = any_positive()
    if b in ("1", "1.0") or Decimal(b) == 1:
        b = "2.5"
    cases.append(("log", [b, x]))

# pow (base, exponent); at least one decimal operand
pow_edges = [("2.0", "10"), ("2", "0.5"), ("10.0", "400.0"), ("1.1", "2"), ("4.0", "0.5"),
             ("0.0", "0.0"), ("0.0", "2.5"), ("-8.0", "0.5"), ("-8.0", "3.0"), ("-2.0", "-3.0"),
             ("-0.5", "1001.0"), ("10.0", "-300.0"), ("10.0", "-250.0"), ("2.0", "-1074.0"),
             ("2.0", "1024.0"), ("1.0", "100000000.0"), ("134217727.0", "2"),
             ("94906267.0", "2"), (str(2 ** 27 + 1) + ".0", "2"), ("0.5", "0.5"),
             ("1.0000001", "100000000.0"), ("-1.0", "1000000000000000000001.0"),
             ("2.0", "100000000000.0"), ("0.5", "100000000000.0"), ("9.0", "0.5"), ("27.0", "0.3333333333333333")]
for b, e in pow_edges:
    cases.append(("pow", [b, e]))
for _ in range(per):
    r = rng.random()
    if r < 0.2:
        b = rand_dec(-1, 3)
        e = lit_int(rng.randint(-60, 60))
    elif r < 0.3:
        b = lit_int(rng.randint(-1000, 1000))
        e = rand_dec(-1, 1.5, max_places=6)
    elif r < 0.4:
        n = rng.randint(1, 2 ** 26)
        b = lit_dec(n * n, 0)
        e = "0.5"
    elif r < 0.5:
        b = rand_dec(-1, 2, signed=False)
        e = rand_dec(1, 3, max_places=4)
    elif r < 0.6:
        b = any_positive()
        e = rand_dec(-1, 1, max_places=8)
    else:
        b = rand_dec(-2, 2.5, signed=rng.random() < 0.2)
        e = rand_dec(-1, 1.3)
    if "." not in b and "." not in e:
        e = e + ".0"
    if Decimal(b) == 0 and Decimal(e) < 0:
        b = "1.5"
    cases.append(("pow", [b, e]))

pact_name = {"exp": "exp", "ln": "ln", "sqrt": "sqrt", "log": "log", "pow": "^"}
script = "".join(f"({pact_name[f]} {' '.join(args)})\n" for f, args in cases)
proc = subprocess.run([pact], input=script, capture_output=True, text=True, check=True)
chunks = proc.stdout.split("pact> ")[1:]
if chunks and chunks[-1].startswith("goodbye"):
    chunks = chunks[:-1]
assert len(chunks) == len(cases), (len(chunks), len(cases))

with open(out_path, "w") as out:
    for (f, args), chunk in zip(cases, chunks):
        first = chunk.split("\n", 1)[0]
        if "Floating point error: Floating operation resulted in Infinity or NaN" in first:
            result = "error"
        elif "error" in first.lower() or "exception" in first.lower():
            raise SystemExit(f"unexpected error for {f} {args}: {first}")
        else:
            result = first
        out.write("\t".join([f, *args, result]) + "\n")
print(len(cases), "cases")
