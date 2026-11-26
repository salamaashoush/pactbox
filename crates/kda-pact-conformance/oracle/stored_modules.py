"""Deploy Pact files through /send and print each as stored in SYS:Modules.

Usage: python3 -I stored_modules.py <sqlite db> <file.pact>... ; the server
(`pact -s` with a `persistDir`, see server.yaml) must write the given db.
Each file is one transaction with data {"ks": ["k1"]}, deploying the module
named by its file stem. Prints one JSON line per file: its code, command
hash, data, module, result, and the stored row as hex.
"""
import json
import os
import sqlite3
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oracle  # noqa: E402

DATA = {"ks": ["k1"]}


def main():
    db, files = sys.argv[1], sys.argv[2:]
    for path in files:
        code = open(path).read()
        h, r = oracle.run(code, DATA, send=True)
        module = os.path.splitext(os.path.basename(path))[0]
        row = sqlite3.connect(db).execute(
            'SELECT hex(rowdata) FROM "SYS:Modules" WHERE rowkey = ? ORDER BY txid DESC LIMIT 1', (module,)
        ).fetchone()
        result = r.get("result", {})
        print(json.dumps({"code": code, "hash": h, "data": DATA, "module": module,
                          "result": result.get("data", result), "stored": row[0] if row else None}))


if __name__ == "__main__":
    main()
