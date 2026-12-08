"""Record multi-transaction scenarios through /send: each scenario's steps run
in order against the server's persistent database. A step '#cont <step>
<rollback> <ref>' continues the defpact started by step number <ref>."""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oracle  # noqa: E402


def main():
    text = open(sys.argv[1]).read()
    for si, scen in enumerate(text.split("\n====\n")):
        hashes = []
        for step in scen.strip("\n").split("\n----\n"):
            lines = step.strip("\n").split("\n")
            if lines[0].startswith("#cont "):
                _, st, rb, ref = lines[0].split()
                pid = hashes[int(ref)]
                cont = {"pactId": pid, "step": int(st), "rollback": rb == "true", "data": {}, "proof": None}
                h, r = oracle.run("", {}, True, [], cont)
                out = {"scenario": si, "cont": {"pactId": pid, "step": int(st), "rollback": rb == "true"}}
            else:
                code = "\n".join(lines)
                h, r = oracle.run(code, {}, True, [])
                out = {"scenario": si, "code": code}
            hashes.append(h)
            out.update({"hash": h, "data": {}, "signers": [], "result": r.get("result"),
                        "events": r.get("events"), "continuation": r.get("continuation")})
            print(json.dumps(out))


main()
