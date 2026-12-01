"""Send Pact code to the reference server's /local or /send endpoint and print results.

Usage: python3 -I oracle.py <file-with-programs> ; programs separated by lines '----'.
Each program may start with a line '#data {...}' giving message data and '#send' to use /send.
Prints one JSON line per program: {"hash":..., "result":..., "events":..., "continuation":...}.
"""
import base64
import hashlib
import json
import sys
import time
import urllib.request
import subprocess
import os
import tempfile

PACT = os.environ.get("PACT_ORACLE", os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../../kadena-refs/bin/pact-5.4.1/pact"))
KEYS = {}


def load_preset_keys():
    raw = os.environ.get("PACT_ORACLE_KEYS")
    if not raw:
        return {}
    parsed = json.loads(raw)
    return {name: (pair[0], pair[1]) for name, pair in parsed.items()}


def generate_keypair():
    out = subprocess.run([PACT, "-g"], capture_output=True, text=True, check=True).stdout
    pub = sec = None
    for line in out.splitlines():
        if line.startswith("public:"):
            pub = line.split(":", 1)[1].strip()
        elif line.startswith("secret:"):
            sec = line.split(":", 1)[1].strip()
    if not pub or not sec:
        raise RuntimeError(f"failed to parse keypair from `{PACT} -g` output")
    return pub, sec


def get_key(name):
    if not KEYS:
        KEYS.update(load_preset_keys())
    if name not in KEYS:
        KEYS[name] = generate_keypair()
    return KEYS[name]


def signed(code, data, keys):
    counter[0] += 1
    req = {"code": code, "data": data, "nonce": str(counter[0]),
           "keyPairs": [{"public": get_key(k["key"])[0], "secret": get_key(k["key"])[1], "caps": k.get("caps", [])} for k in keys]}
    with tempfile.NamedTemporaryFile("w", suffix=".yaml") as f:
        json.dump(req, f)
        f.flush()
        out = subprocess.run([PACT, "-a", f.name, "-l"], capture_output=True, text=True, check=True).stdout
    c = json.loads(out)
    return c, c["hash"]

URL = os.environ.get("PACT_SERVER", "http://localhost:18081") + "/api/v1"
counter = [int(time.time() * 1000)]


def b64(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def command(code, data, signers, cont=None):
    counter[0] += 1
    payload = {"cont": cont} if cont else {"exec": {"data": data, "code": code}}
    cmd = json.dumps({
        "networkId": None,
        "payload": payload,
        "signers": signers,
        "meta": {"creationTime": 0, "ttl": 0, "gasLimit": 0, "chainId": "", "gasPrice": 0, "sender": ""},
        "nonce": str(counter[0]),
    })
    h = b64(hashlib.blake2b(cmd.encode(), digest_size=32).digest())
    return {"hash": h, "sigs": [], "cmd": cmd}, h


def post(path, body):
    req = urllib.request.Request(URL + path, data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req) as r:
        return json.loads(r.read())


def run(code, data=None, send=False, signers=None, cont=None, keys=None):
    if keys:
        c, h = signed(code, data if data is not None else {}, keys)
    else:
        c, h = command(code, data if data is not None else {}, signers or [], cont)
    if send:
        post("/send", {"cmds": [c]})
        r = post("/listen", {"listen": h})
    else:
        r = post("/local", c)
    return h, r


def main():
    text = open(sys.argv[1]).read()
    send_all = "--send" in sys.argv
    default_data = {}
    if "--data" in sys.argv:
        default_data = json.loads(sys.argv[sys.argv.index("--data") + 1])
    for prog in text.split("\n----\n"):
        lines = prog.strip("\n").split("\n")
        data = default_data
        send = send_all
        signers = []
        keys = None
        while lines and lines[0].startswith("#"):
            l = lines.pop(0)
            if l.startswith("#data "):
                data = json.loads(l[6:])
            elif l == "#send":
                send = True
            elif l.startswith("#signers "):
                signers = json.loads(l[9:])
            elif l.startswith("#keys "):
                keys = json.loads(l[6:])
        code = "\n".join(lines)
        h, r = run(code, data, send, signers, None, keys)
        sig = [{"pubKey": get_key(k["key"])[0], "caps": k.get("caps", [])} for k in (keys or [])]
        out = {"code": code, "hash": h, "data": data, "signers": sig, "result": r.get("result"), "events": r.get("events"), "continuation": r.get("continuation")}
        print(json.dumps(out))


if __name__ == "__main__":
    main()
