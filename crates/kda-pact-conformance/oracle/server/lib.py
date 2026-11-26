"""Drive a pact server with a fixed request sequence; print one JSON line per step."""
import base64, hashlib, http.client, json, sys

HOST, PORT = sys.argv[1], int(sys.argv[2])
J = {"Content-Type": "application/json"}
K1 = ("9d6547f0b490ffd6e8d32414d7e2f54a7c1ea11e3090d01b1a6b827630589a1f")

def b64(b): return base64.urlsafe_b64encode(b).rstrip(b"=").decode()

def cmd(code=None, nonce="n1", data=None, signers=None, cont=None, sigs=None, raw=None, hash_=None):
    if raw is None:
        payload = {"cont": cont} if cont else {"exec": {"data": data if data is not None else {}, "code": code}}
        raw = json.dumps({"networkId": None, "payload": payload, "signers": signers or [],
            "meta": {"creationTime": 0, "ttl": 0, "gasLimit": 0, "chainId": "", "gasPrice": 0, "sender": ""},
            "nonce": nonce})
    h = hash_ or b64(hashlib.blake2b(raw.encode(), digest_size=32).digest())
    return {"hash": h, "sigs": sigs or [], "cmd": raw}

def req(method, path, body=None, headers=None):
    c = http.client.HTTPConnection(HOST, PORT, timeout=10)
    if isinstance(body, (dict, list)):
        body = json.dumps(body)
    c.request(method, path, body=body.encode() if isinstance(body, str) else body, headers=headers or {})
    r = c.getresponse()
    data = r.read().decode()
    hs = {k: v for k, v in r.getheaders() if k.lower().startswith("access-control") or k.lower() in ("content-type", "vary")}
    c.close()
    return {"status": r.status, "headers": hs, "body": data}

steps = []
def step(name, method, path, body=None, headers=J):
    out = req(method, path, body, headers)
    print(json.dumps({"step": name, **out}), flush=True)
    return out

def local(name, c): return step(name, "POST", "/api/v1/local", c)
def send(name, *cs): return step(name, "POST", "/api/v1/send", {"cmds": list(cs)})
def listen(name, c): return step(name, "POST", "/api/v1/listen", {"listen": c["hash"] if isinstance(c, dict) else c})
def poll(name, *cs): return step(name, "POST", "/api/v1/poll", {"requestKeys": [c["hash"] if isinstance(c, dict) else c for c in cs]})

ZERO = "A" * 43
