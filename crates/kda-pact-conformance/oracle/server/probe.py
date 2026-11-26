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

# routing, methods, content types
step("version", "GET", "/version", headers={})
step("version-head", "HEAD", "/version", headers={})
step("version-slash", "GET", "/version/", headers={})
step("version-post", "POST", "/version", headers={})
step("version-accept-json", "GET", "/version", headers={"Accept": "application/json"})
step("version-accept-any", "GET", "/version", headers={"Accept": "text/*"})
step("unknown", "GET", "/nope", headers={})
step("unknown-api", "POST", "/api/v1/nope", "{}")
step("api-root", "GET", "/api/v1", headers={})
step("local-get", "GET", "/api/v1/local", headers={})
step("local-put", "PUT", "/api/v1/local", "{}")
step("local-no-ct", "POST", "/api/v1/local", "{}", headers={})
step("local-text", "POST", "/api/v1/local", "{}", headers={"Content-Type": "text/plain"})
step("local-ct-utf8", "POST", "/api/v1/local", "{}", headers={"Content-Type": "application/json; charset=utf-8"})
step("local-ct-utf8b", "POST", "/api/v1/local", "{}", headers={"Content-Type": "application/json;charset=utf-8"})
step("local-ct-latin", "POST", "/api/v1/local", "{}", headers={"Content-Type": "application/json;charset=latin1"})
step("local-ct-upper", "POST", "/api/v1/local", "{}", headers={"Content-Type": "APPLICATION/JSON"})
step("local-ct-junk", "POST", "/api/v1/local", "{}", headers={"Content-Type": "garbage"})
step("local-accept-text", "POST", "/api/v1/local", "{}", headers={"Content-Type": "application/json", "Accept": "text/plain"})
step("local-ct-bad-accept-ok", "POST", "/api/v1/local", "{}", headers={"Content-Type": "text/plain", "Accept": "text/plain"})
step("local-get-ct", "GET", "/api/v1/local", "{}", headers={"Content-Type": "text/plain"})
# body decoding
for i, b in enumerate(["", "{", "{}", "[]", "1", "null", '{"cmd":1}', "{} x", '{"hash":"x","sigs":[],"cmd":"c"}',
                       '{"hash":"%s","sigs":[{"sig":1}],"cmd":"c"}' % ZERO, '{"hash":"%s","sigs":[],"cmd":"c"} ' % ZERO, "  {  ", '{"a":}', '{"a" 1}', '[1,]', '"\\x"', '"abc', 'tru', '01', '1.e5', '-', '{"a":1,}', 'é']):
    step(f"local-body-{i}", "POST", "/api/v1/local", b)
for i, b in enumerate(["{}", '{"cmds":[]}', '{"cmds":{}}', '{"cmds":[1]}']):
    step(f"send-body-{i}", "POST", "/api/v1/send", b)
for i, b in enumerate(["{}", '{"requestKeys":[]}', '{"requestKeys":["x"]}', '{"requestKeys":"x"}']):
    step(f"poll-body-{i}", "POST", "/api/v1/poll", b)
for i, b in enumerate(["{}", '{"listen":1}', '{"listen":"!!"}']):
    step(f"listen-body-{i}", "POST", "/api/v1/listen", b)

# verification failures, recorded as results
local("bad-hash", cmd("(+ 1 2)", hash_=ZERO))
local("bad-payload", cmd(raw="{"))
local("bad-payload-2", cmd(raw="{}"))
local("syntax", cmd("(+ 1"))
local("sig-count", cmd("1", signers=[{"pubKey": K1}]))
local("bad-sig", cmd("1", signers=[{"pubKey": K1}], sigs=[{"sig": "00" * 64}]))
listen("listen-bad-hash", cmd("(+ 1 2)", hash_=ZERO))

# execution
a = cmd("(+ 1 2)", "a")
local("local-ok", a)
local("local-again", a)
send("send-after-local", a)
listen("listen-local", a)
local("empty-code", cmd("", "e"))
local("comment-only", cmd(";; hi", "e2"))
local("fail", cmd('(enforce false "boom")', "f"))
local("data", cmd('[(read-msg "k") (read-msg) (tx-hash) (chain-data)]', "d", data={"k": [1, 2.5, "s"]}))
mod = """(module m g (defcap g () true)
  (defschema s v:integer)
  (deftable t:{s})
  (defcap EV (x:integer) @event true)
  (defun bump () (with-read t "k" {"v" := v} (update t "k" {"v": (+ v 1)}) (+ v 1)))
  (defun ev (x:integer) (emit-event (EV x)) x)
  (defun boom () (enforce false "inner"))
  (defpact p (x:integer)
    (step (yield {"a": x}))
    (step-with-rollback (resume {"a" := a} (+ a 1)) "rb")
    (step "done"))
  (defpact xp () (step (yield {"z": 1} "1")) (step (resume {"z" := z} z))))
(create-table t)
(insert t "k" {"v": 0})"""
local("local-module", cmd(mod, "m0"))
deploy = cmd(mod, "m1")
send("deploy", deploy)
listen("deploy-listen", deploy)
b1, b2, b3 = cmd("(m.bump)", "b1"), cmd("(m.bump)", "b2"), cmd("(m.ev 7)", "ev")
send("batch", b1, b2, b3)
poll("poll", b1, b2, b3, deploy)
poll("poll-reorder", b3, deploy, b1, b2)
poll("poll-dup", b1, b1)
poll("poll-unknown", b1, ZERO)
send("dup-send", b1)
local("bump-after-dup", cmd("(m.bump)", "b4"))
b5 = cmd("(m.bump)", "b5")
send("batch-dup", b5, b2)
listen("batch-dup-first", b5)
local("bump-after-batch-dup", cmd("(m.bump)", "b6"))
local("inner-fail", cmd("(m.boom)", "if"))
local("inner-fail-ml", cmd("1\n\n(m.boom)", "if2"))
local("local-ev", cmd("(m.ev 3)", "lev"))
local("local-module-call-err", cmd("(m.nope)", "nope"))
p0 = cmd("(m.p 5)", "p0")
send("pact-start", p0)
listen("pact-start-listen", p0)
pid = p0["hash"]
c1 = cmd(nonce="c1", cont={"pactId": pid, "step": 1, "rollback": False, "data": {}, "proof": None})
send("pact-cont", c1)
listen("pact-cont-listen", c1)
c1b = cmd(nonce="c1b", cont={"pactId": pid, "step": 1, "rollback": False, "data": {}, "proof": None})
local("pact-cont-again", c1b)
c2 = cmd(nonce="c2", cont={"pactId": pid, "step": 2, "rollback": False, "data": {}, "proof": None})
local("pact-last-local", c2)
send("pact-last", c2)
listen("pact-last-listen", c2)
local("pact-done", cmd(nonce="c3", cont={"pactId": pid, "step": 2, "rollback": False, "data": {}, "proof": None}))
local("pact-unknown", cmd(nonce="c4", cont={"pactId": ZERO, "step": 1, "rollback": False, "data": {}, "proof": None}))
q0 = cmd("(m.p 1)", "q0")
send("pact2-start", q0)
local("pact2-rollback", cmd(nonce="q1", cont={"pactId": q0["hash"], "step": 0, "rollback": True, "data": {}, "proof": None}))
local("pact2-rollback-1", cmd(nonce="q2", cont={"pactId": q0["hash"], "step": 1, "rollback": True, "data": {}, "proof": None}))
x0 = cmd("(m.xp)", "x0")
local("xpact-local", x0)
local("keyset", cmd('(define-keyset "ks" (read-keyset "ks"))', "ks", data={"ks": {"keys": [K1], "pred": "keys-all"}}))
local("ns", cmd('(define-namespace "free" (sig-keyset) (sig-keyset))', "ns", signers=[]))
local("decimal", cmd("[1.0 1.5 (/ 1.0 3.0) 100000000000000000000 (time \"2020-01-01T00:00:00Z\")]", "dec"))
local("signer-caps", cmd('(+ 1 1)', "sc", signers=[{"pubKey": K1, "clist": [{"name": "m.EV", "args": [1]}]}], sigs=[{"sig": "00" * 64}]))

# CORS
step("cors-preflight", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "content-type"})
step("cors-preflight-unknown-path", "OPTIONS", "/nope", headers={"Origin": "http://x", "Access-Control-Request-Method": "GET"})
step("cors-preflight-no-method", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x"})
step("cors-preflight-put", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "PUT"})
step("cors-preflight-lower", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "post"})
step("cors-preflight-hdrs", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": " Authorization ,ACCEPT,x-y;z"})
step("cors-preflight-hdrs-bad", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "X-Foo, accept"})
step("cors-preflight-hdrs-empty", "OPTIONS", "/api/v1/local", headers={"Origin": "http://x", "Access-Control-Request-Method": "GET", "Access-Control-Request-Headers": ""})
step("cors-no-origin-options", "OPTIONS", "/api/v1/local", headers={})
step("cors-get", "GET", "/version", headers={"Origin": "http://x"})
step("cors-404", "GET", "/nope", headers={"Origin": "http://x"})
step("cors-post", "POST", "/api/v1/local", a, headers={"Origin": "http://x", "Content-Type": "application/json"})
step("cors-post-400", "POST", "/api/v1/local", "{", headers={"Origin": "http://x", "Content-Type": "application/json"})
step("cors-websocket", "GET", "/version", headers={"Origin": "http://x", "Upgrade": "websocket"})

# late additions
UNKNOWN = b64(hashlib.blake2b(b"unknown", digest_size=32).digest())
poll("poll-truly-unknown", b1, UNKNOWN)
listen("listen-truly-unknown", UNKNOWN)
step("local-trailing-junk", "POST", "/api/v1/local", json.dumps(cmd("(+ 5 5)", "tj")) + " x")
step("local-trailing-junk-2", "POST", "/api/v1/local", json.dumps(cmd("(+ 5 6)", "tj2")) + "}")
step("local-bad-utf8", "POST", "/api/v1/local", b'{"cmd":"\xff"}')
step("local-bad-utf8-top", "POST", "/api/v1/local", b'\xff')
for i, acc in enumerate(["", "*/*", "application/*", "application/json;q=0", "application/json;q=0, */*", "*/*;q=0.5", "text/html, application/json",
                         "application/json;charset=utf-8", "application/json;charset=latin1", "garbage", "application/json;q=0.0001", "*/json",
                         "application/json; charset=UTF-8", "*/*;foo=bar", "application/json;q=1.000;ext=1", "application/json;", "APPLICATION/JSON"]):
    step(f"accept-{i}", "POST", "/api/v1/poll", {"requestKeys": [b1["hash"]]}, headers={"Content-Type": "application/json", "Accept": acc})
for i, acc in enumerate(["text/plain", "text/plain;charset=utf-8", "text/plain;charset=latin1", "text/*;q=0", "text/plain; charset=UTF-8"]):
    step(f"version-accept-{i}", "GET", "/version", headers={"Accept": acc})
for i, ct in enumerate(["application/json;", "application/json; charset", "application/json ;charset=x", "*/*", "application/*", " application/json", "application/json;a=b;c=d", "application/jsonx"]):
    step(f"ct-{i}", "POST", "/api/v1/poll", {"requestKeys": [b1["hash"]]}, headers={"Content-Type": ct})
step("path-encoded", "GET", "/vers%69on", headers={})
step("path-double-slash", "GET", "//version", headers={})
step("path-two-slash-end", "GET", "/version//", headers={})
step("path-query", "GET", "/version?x=1", headers={})
step("path-api-slash", "POST", "/api/v1/poll/", {"requestKeys": [b1["hash"]]})
step("head-local", "HEAD", "/api/v1/local", headers={})
cc = cmd(nonce="pr", cont={"pactId": pid, "step": 1, "rollback": False, "data": {}, "proof": "abc"})
local("cont-proof", cc)
v = cmd("(+ 1 1)", "vf", data=None)
local("verifiers", cmd(raw=json.dumps({"networkId": None, "payload": {"exec": {"data": {}, "code": "1"}}, "signers": [],
    "verifiers": [{"name": "v", "proof": 1, "clist": []}],
    "meta": {"creationTime": 0, "ttl": 0, "gasLimit": 0, "chainId": "", "gasPrice": 0, "sender": ""}, "nonce": "vf"})))
