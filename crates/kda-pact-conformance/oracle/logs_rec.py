"""Record /local then /send results (with logs) for a scenario file: steps separated by '----'."""
import json, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
os.environ.setdefault("PACT_SERVER", "http://localhost:18096")
import oracle
oracle.URL = os.environ["PACT_SERVER"] + "/api/v1"

text = open(sys.argv[1]).read()
for step in text.split("\n----\n"):
    lines = step.strip("\n").split("\n")
    data, keys, send_only = {}, None, False
    while lines and lines[0].startswith("#"):
        l = lines.pop(0)
        if l.startswith("#data "): data = json.loads(l[6:])
        elif l.startswith("#keys "): keys = json.loads(l[6:])
        elif l == "#send": send_only = True
    code = "\n".join(lines)
    def cmd():
        return oracle.signed(code, data, keys) if keys else oracle.command(code, data, [])
    sig = [{"pubKey": oracle.KEYS[k["key"]][0], "caps": k.get("caps", [])} for k in (keys or [])]
    if not send_only or os.environ.get("BOTH"):
        c, h = cmd()
        r = oracle.post("/local", c)
        print(json.dumps({"mode": "local", "code": code, "hash": h, "data": data, "signers": sig,
            "result": r["result"], "events": r.get("events"), "logs": r.get("logs"), "txId": r.get("txId")}))
        if not send_only: continue
    c, h = cmd()
    oracle.post("/send", {"cmds": [c]})
    r = oracle.post("/listen", {"listen": h})
    print(json.dumps({"mode": "send", "code": code, "hash": h, "data": data, "signers": sig,
        "result": r["result"], "events": r.get("events"), "logs": r.get("logs"), "txId": r.get("txId")}))
