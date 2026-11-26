import hashlib, base64, json, sys
def b64(b): return base64.urlsafe_b64encode(b).rstrip(b"=").decode()
def cmd(code, nonce="n1", data=None, signers=None, cont=None, meta=None):
    payload = {"cont": cont} if cont else {"exec": {"data": data if data is not None else {}, "code": code}}
    c = json.dumps({"networkId": None, "payload": payload, "signers": signers or [],
        "meta": meta or {"creationTime": 0, "ttl": 0, "gasLimit": 0, "chainId": "", "gasPrice": 0, "sender": ""},
        "nonce": nonce})
    return {"hash": b64(hashlib.blake2b(c.encode(), digest_size=32).digest()), "sigs": [], "cmd": c}
if __name__ == "__main__":
    print(json.dumps(cmd(sys.argv[1], sys.argv[2] if len(sys.argv) > 2 else "n1")))
