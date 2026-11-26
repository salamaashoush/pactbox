#!/usr/bin/env python3
"""Record the reference's integer bitwise results.

Usage: gen_bits.py <pact binary> <out file> [seed] [per-op count]
Writes one case per line: op<TAB>arg...<TAB>result.
"""
import random
import subprocess
import sys

pact, out_path = sys.argv[1], sys.argv[2]
seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
per = int(sys.argv[4]) if len(sys.argv) > 4 else 1000
rng = random.Random(seed)
I64_MIN, I64_MAX = -(2 ** 63), 2 ** 63 - 1


def integer():
    r = rng.random()
    if r < 0.3:
        n = rng.randint(-300, 300)
    elif r < 0.5:
        n = rng.randint(I64_MIN, I64_MAX)
    elif r < 0.6:
        n = rng.choice([I64_MIN, I64_MAX, I64_MIN - 1, I64_MAX + 1, 0, -1, 2 ** 64, -(2 ** 64), 2 ** 64 - 1])
        n += rng.choice([0, 0, 1, -1])
    else:
        n = rng.randint(0, 2 ** rng.randint(1, 400))
        if rng.random() < 0.5:
            n = -n
    return n


def count():
    r = rng.random()
    if r < 0.5:
        return rng.randint(-200, 200)
    if r < 0.7:
        return rng.randint(-3000, 3000)
    if r < 0.8:
        return rng.choice([I64_MIN, I64_MIN + 1, -(2 ** 64), 2 ** 64, -64, 64, -63, 63])
    # Counts that wrap modulo 2^64 into a small shift.
    return rng.choice([1, -1, 2, -2, 3]) * 2 ** 64 * rng.randint(1, 3) + rng.randint(-500, 500)


cases = []
edges = [("shift", [1, 18446744073709551617]), ("shift", [3, -18446744073709551615]),
         ("shift", [-5, I64_MIN]), ("shift", [5, I64_MIN]), ("shift", [2 ** 63, I64_MIN]),
         ("shift", [-(2 ** 63), I64_MIN]), ("shift", [-(2 ** 63) - 1, I64_MIN]),
         ("shift", [10 ** 30, I64_MIN]), ("shift", [-(10 ** 30), I64_MIN]),
         ("shift", [1, 63]), ("shift", [-1, 63]), ("shift", [1, 64]), ("shift", [-1, -1]),
         ("shift", [8, -2]), ("shift", [5, -1000]), ("&", [-1, 255]), ("~", [0]), ("~", [5])]
cases.extend(edges)
for _ in range(per):
    for op in ("&", "|", "xor"):
        cases.append((op, [integer(), integer()]))
    cases.append(("~", [integer()]))
    for _ in range(2):
        cases.append(("shift", [integer(), count()]))

script = "".join(f"({op} {' '.join(map(str, args))})\n" for op, args in cases)
proc = subprocess.run([pact], input=script, capture_output=True, text=True, check=True)
chunks = proc.stdout.split("pact> ")[1:]
if chunks and chunks[-1].startswith("goodbye"):
    chunks = chunks[:-1]
assert len(chunks) == len(cases), (len(chunks), len(cases))
with open(out_path, "w") as out:
    for (op, args), chunk in zip(cases, chunks):
        first = chunk.split("\n", 1)[0]
        int(first)
        out.write("\t".join([op, *map(str, args), first]) + "\n")
print(len(cases), "cases")
