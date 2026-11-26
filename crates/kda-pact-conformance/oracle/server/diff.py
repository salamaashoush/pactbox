import json, sys
def norm(d):
    d = dict(d); d["headers"] = {k.lower(): v for k, v in d["headers"].items()}; return d
ref=[norm(json.loads(l)) for l in open(sys.argv[1])]
ours=[norm(json.loads(l)) for l in open(sys.argv[2])]
n=0
for a,b in zip(ref,ours):
    if a!=b:
        n+=1
        diffs=[k for k in ("status","headers","body") if a[k]!=b[k]]
        print("==", a["step"], diffs, "| ref:", json.dumps(a["body"])[:150], "| ours:", json.dumps(b["body"])[:150])
print(n, "differ of", len(ref), "; lengths", len(ref), len(ours))
