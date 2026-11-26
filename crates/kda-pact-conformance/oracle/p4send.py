"""Send each program of a file ('----' separated) to a Pact 4 server's /send and print the results."""
import json, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oracle
oracle.URL = os.environ["PACT_SERVER"] + "/api/v1"
for prog in open(sys.argv[1]).read().split("\n----\n"):
    c, h = oracle.command(prog.strip("\n"), {}, [])
    oracle.post("/send", {"cmds": [c]})
    r = oracle.post("/listen", {"listen": h})
    print(json.dumps(r["result"])[:300])
