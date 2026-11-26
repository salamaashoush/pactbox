"""Seed a Pact SQLite database with Pact 4 module rows: seed_legacy.py <db> <json>..."""
import sqlite3, sys, json
db = sqlite3.connect(sys.argv[1])
for t in ["SYS:KeySets", "SYS:Modules", "SYS:Pacts", "SYS:Namespaces", "SYS:ModuleSources"]:
    db.execute(f'CREATE TABLE IF NOT EXISTS "{t}"  (rowkey TEXT,    txid UNSIGNED BIGINT NOT NULL,   rowdata BLOB NOT NULL,   UNIQUE (txid, rowkey))')
    db.execute(f'CREATE INDEX IF NOT EXISTS "{t}_ix" ON "{t}" (txid DESC)')
for path in sys.argv[2:]:
    raw = open(path, "rb").read()
    m = json.loads(raw)["module"]["name"]
    key = (m["namespace"] + "." if m["namespace"] else "") + m["name"]
    db.execute('INSERT INTO "SYS:Modules" (rowkey, txid, rowdata) VALUES (?, 0, ?)', (key, raw))
db.commit()
