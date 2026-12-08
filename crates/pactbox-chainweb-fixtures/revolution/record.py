#!/usr/bin/env python3
"""Records the pinned Chainweb Revolution reference for PactBox's tests.

Brings up chainweb-node evm/main bad4d1ae (and kadena-reth efd0465 for the
EVM chains) in Docker, mines it through its own mining API, records what it
serves into crates/pactbox-chainweb-fixtures/fixtures/, and takes it down again.

    python3 record.py evm-development   # 98 chains, compose.yaml
    python3 record.py development       # the branch's development network
    python3 record.py defects           # the upstream defects of revolution.md 8.2
    python3 record.py devnet-3.2.1      # a running chainweb-node 3.2.1 development node
    python3 record.py blockhistory2     # 3.2.1 Pact databases and the branch's migrations of them

Each run writes `<name>/` under the fixtures directory, or under `--out`,
and prints what it found. `--keep` leaves the containers up.
"""

import argparse
import base64
import hashlib
import hmac
import json
import os
import socket
import ssl
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = [os.path.join(HERE, "..", "fixtures")]

NODE_IMAGE = (
    "ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen"
    "@sha256:72af17c7c42c84ac0c5033a6fd49e62050f8fb2c305568f85db136121574168d"
)
FIX55_IMAGE = (
    "ghcr.io/kda-community/chainweb-node:sha-5f90227-frozen"
    "@sha256:94ad7b69fa72ed51f16a8a6380b911746e0411cc37dfc1829e93a816ada2cf63"
)
NODE_321_IMAGE = "cw-node:3.2.1"
SENDER00 = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
RETH_IMAGE = (
    "ghcr.io/kadena-io/kadena-reth:sha-efd0465"
    "@sha256:c905e645064b50f2d3c92275ba54a1d2a2823a4159cd3a18ec8ad392b9969b73"
)
JWT_SECRET = bytes.fromhex(open(os.path.join(HERE, "config", "jwtsecret")).read().strip())

EVM_SERVICE = "http://127.0.0.1:18590"
EVM_P2P = "https://127.0.0.1:18589"
DEV_SERVICE = "http://127.0.0.1:18592"
DEV_P2P = "https://127.0.0.1:18591"
RETH_RPC = {c: f"http://127.0.0.1:{18600 + c}" for c in range(20, 25)}
RETH_ENGINE = {c: f"http://127.0.0.1:{18700 + c}" for c in range(20, 25)}
DEV_CONTAINER = "pactbox-revolution-dev"

INSECURE = ssl.create_default_context()
INSECURE.check_hostname = False
INSECURE.verify_mode = ssl.CERT_NONE


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def unb64url(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def http(method, url, body=None, accept=None, content_type=None, timeout=30):
    """One request; the status, the response's Content-Type and its bytes."""
    data = body.encode() if isinstance(body, str) else body
    req = urllib.request.Request(url, data=data, method=method)
    if accept:
        req.add_header("Accept", accept)
    if content_type:
        req.add_header("Content-Type", content_type)
    ctx = INSECURE if url.startswith("https") else None
    try:
        with urllib.request.urlopen(req, timeout=timeout, context=ctx) as r:
            return r.status, r.headers.get("Content-Type"), r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type"), e.read()


def get_json(url, accept=None):
    status, _, body = http("GET", url, accept=accept)
    if status != 200:
        raise RuntimeError(f"{url}: {status} {body[:200]!r}")
    return json.loads(body)


def docker(*args, check=True, capture=False):
    return subprocess.run(
        ["docker", *args], check=check, cwd=HERE, text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.STDOUT if capture else None,
    )


def wait_for(url, seconds=600):
    deadline = time.time() + seconds
    while time.time() < deadline:
        try:
            if http("GET", url, timeout=3)[0] == 200:
                return
        except OSError:
            pass
        time.sleep(2)
    raise RuntimeError(f"{url} did not come up within {seconds}s")


def image_source():
    out = {}
    for name, ref in [("chainweb-node", NODE_IMAGE), ("kadena-reth", RETH_IMAGE)]:
        labels = docker(
            "image", "inspect", ref, "--format", "{{json .Config.Labels}}",
            capture=True,
        ).stdout
        out[name] = {"image": ref, "revision": json.loads(labels).get("org.opencontainers.image.revision")}
    return out


# --------------------------------------------------------------------------
# Mining through the node's own API: --disable-pow takes any nonce, so the
# work goes back unchanged.


class Miner:
    def __init__(self, service, version):
        self.base = f"{service}/chainweb/0.0/{version}"
        self.works = []
        self.refusals = {}

    def cut_heights(self):
        cut = get_json(f"{self.base}/cut")
        return {int(c): h["height"] for c, h in cut["hashes"].items()}

    def mine(self, until_height, max_stall=120, pause=0.0):
        """Mines until every chain is at `until_height` or the cut stops
        moving for `max_stall` requests."""
        stall = 0
        last = self.cut_heights()
        while min(last.values()) < until_height and stall < max_stall:
            status, _, work = http("GET", f"{self.base}/mining/work", timeout=20)
            if status != 200:
                key = f"{status} {work[:120].decode(errors='replace')}"
                self.refusals[key] = self.refusals.get(key, 0) + 1
                stall += 1
                continue
            solved = http("POST", f"{self.base}/mining/solved", body=work[36:],
                          content_type="application/octet-stream")
            self.works.append({"work": b64url(work), "solved": solved[0]})
            if pause:
                time.sleep(pause)
            now = self.cut_heights()
            stall = 0 if now != last else stall + 1
            last = now
        return last

    def settle(self, quiet=6):
        """Waits for the solutions still in flight: `mining/solved`
        answers before the block is in the cut."""
        last = self.cut_heights()
        while True:
            time.sleep(quiet)
            now = self.cut_heights()
            if now == last:
                return now
            last = now


class HeaderStream:
    """`header/updates` read raw, from before the first block is mined."""

    def __init__(self, service, version, events):
        self.url = f"{service}/chainweb/0.0/{version}/header/updates"
        self.events = events
        self.lines = []
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self):
        seen = 0
        try:
            with urllib.request.urlopen(self.url, timeout=600) as r:
                for line in r:
                    self.lines.append(line.decode())
                    if line.startswith(b"data:"):
                        seen += 1
                    if seen >= self.events and line.strip() == b"":
                        return
        except OSError as e:
            self.lines.append(f"# stream ended: {e}\n")

    def text(self):
        self.thread.join(timeout=5)
        return "".join(self.lines)


# --------------------------------------------------------------------------
# What a node serves.


def headers(service, version, chains, top):
    out = {}
    for c in chains:
        items, nxt = [], None
        while True:
            url = f"{service}/chainweb/0.0/{version}/chain/{c}/header?minheight=0&maxheight={top}"
            if nxt:
                url += f"&next={nxt}"
            page = get_json(url)
            items += page["items"]
            nxt = page.get("next")
            if not nxt:
                break
        out[str(c)] = items
    return out


def header_fields(text):
    raw = unb64url(text)
    count = int.from_bytes(raw[48:50], "little")
    at = 50 + 36 * count
    return {
        "chain": int.from_bytes(raw[at + 64:at + 68], "little"),
        "height": int.from_bytes(raw[at + 100:at + 108], "little"),
        "payload": b64url(raw[at + 32:at + 64]),
        "hash": b64url(raw[-32:]),
    }


def exchange(name, method, url, base, body=None, accept=None, content_type=None):
    status, ctype, data = http(method, url, body=body, accept=accept, content_type=content_type)
    entry = {"name": name, "method": method, "path": url[len(base):]}
    if body is not None:
        entry["body"] = body
    if content_type:
        entry["contentType"] = content_type
    if accept:
        entry["accept"] = accept
    entry["status"] = status
    if ctype:
        entry["responseType"] = ctype
    if ctype and ctype.startswith("application/octet-stream"):
        entry["responseBase64"] = b64url(data)
    else:
        try:
            entry["response"] = data.decode()
        except UnicodeDecodeError:
            entry["responseBase64"] = b64url(data)
    return entry


def payloads(service, p2p, version, recorded):
    """Each block's payload on both APIs, JSON and binary."""
    out = []
    for c, items in recorded.items():
        for text in items:
            f = header_fields(text)
            for api, base in [("service", service), ("p2p", p2p)]:
                url = f"{base}/chainweb/0.0/{version}/chain/{c}/height/{f['height']}/payload/{f['payload']}"
                for accept in ["application/json", "application/octet-stream"]:
                    e = exchange(f"payload {c} {f['height']} {api} {accept}", "GET", url, base, accept=accept)
                    e.update(api=api, chain=int(c), height=f["height"], payloadHash=f["payload"])
                    out.append(e)
    return out


def batches(service, p2p, version, recorded, chains):
    out = []
    for c in chains:
        items = [header_fields(t) for t in recorded[str(c)]]
        body = json.dumps([{"height": f["height"], "hash": f["payload"]} for f in items])
        old = json.dumps({"heights": [f["height"] for f in items], "hashes": [f["payload"] for f in items]})
        for api, base in [("service", service), ("p2p", p2p)]:
            url = f"{base}/chainweb/0.0/{version}/chain/{c}/payload/batch"
            for accept in ["application/json", "application/octet-stream"]:
                out.append(exchange(f"batch {c} {api} {accept}", "POST", url, base, body=body,
                                    accept=accept, content_type="application/json"))
            out.append(exchange(f"batch {c} {api} legacy body", "POST", url, base, body=old,
                                content_type="application/json"))
    return out


def eth(chain, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    status, _, data = http("POST", RETH_RPC[chain], body=body, content_type="application/json")
    return json.loads(data)


def eth_blocks(chains):
    out = {}
    for c in chains:
        head = int(eth(c, "eth_blockNumber", [])["result"], 16)
        blocks = [eth(c, "eth_getBlockByNumber", [hex(n), True])["result"] for n in range(head + 1)]
        tags = {t: eth(c, "eth_getBlockByNumber", [t, False])["result"] for t in ["latest", "safe", "finalized"]}
        out[str(c)] = {"chainId": eth(c, "eth_chainId", [])["result"], "blocks": blocks, "tags": tags}
    return out


def jwt():
    header = b64url(json.dumps({"alg": "HS256", "typ": "JWT"}, separators=(",", ":")).encode())
    claims = b64url(json.dumps({"iat": int(time.time())}, separators=(",", ":")).encode())
    signing = f"{header}.{claims}".encode()
    return f"{header}.{claims}.{b64url(hmac.new(JWT_SECRET, signing, hashlib.sha256).digest())}"


def engine(chain, method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(RETH_ENGINE[chain], data=body, method="POST")
    req.add_header("Content-Type", "application/json")
    req.add_header("Authorization", f"Bearer {jwt()}")
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.loads(r.read())


def write(name, file, value):
    path = os.path.join(FIXTURES[0], name, file)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        if isinstance(value, str):
            f.write(value)
        else:
            json.dump(value, f, indent=1, sort_keys=False)
            f.write("\n")
    print(f"wrote {path}")


# --------------------------------------------------------------------------
# evm-development: compose.yaml. Its Pact chains are left unconfigured (see
# config/payload-providers.yaml), so the cut stops a few blocks above genesis
# where every chain waits for a Pact neighbour.


def record_evm_development(keep):
    version = "evm-development"
    docker("compose", "down", "-v", check=False)
    docker("compose", "up", "-d")
    try:
        wait_for(f"{EVM_SERVICE}/info")
        source = {"recorded": int(time.time()), "images": image_source()}
        stream = HeaderStream(EVM_SERVICE, version, events=400)
        time.sleep(2)
        miner = Miner(EVM_SERVICE, version)
        cut = miner.mine(until_height=10, max_stall=800)
        print("cut heights:", sorted(set(cut.values())), "refusals:", miner.refusals)
        top = max(miner.settle().values())
        chains = range(98)
        recorded = headers(EVM_SERVICE, version, chains, top)
        write(version, "headers.json", {"source": source, "version": version, "chains": recorded})
        write(version, "work.json", {"source": source, "works": miner.works, "refusals": miner.refusals})
        write(version, "header-updates.txt", stream.text())
        write(version, "payloads.json", {"source": source, "payloads": payloads(EVM_SERVICE, EVM_P2P, version, recorded)})
        write(version, "batches.json", {
            "source": source,
            "batches": batches(EVM_SERVICE, EVM_P2P, version, recorded, [0, 20, 25]),
        })
        write(version, "service.json", {"source": source, "service": service_requests(EVM_SERVICE, version),
                                         "p2p": p2p_requests(EVM_P2P, version)})
        write(version, "minimal-genesis.json", {"source": source, "genesis": minimal_genesis(version, 11)})
        write(version, "eth.json", {"source": source, "chains": eth_blocks(range(20, 25))})
        write(version, "reth-rewind.json", {"source": source, "rewind": reth_rewind(20)})
    finally:
        if not keep:
            docker("compose", "down", "-v", check=False)


def minimal_genesis(version, code):
    """A Minimal chain's genesis payload asked for by the hash the version
    pins and by the hash of the payload the provider stores (version code
    `code`, reward 0, redeem chain the chain itself, no account)."""
    out = []
    for c in [25, 61, 97]:
        encoded = (code.to_bytes(4, "little") + c.to_bytes(4, "little") + bytes(8) + bytes(8)
                   + c.to_bytes(4, "little") + bytes(2))
        stored = b64url(hashlib.new("sha512_256", b"\x00\x00\x35" + encoded).digest())
        for api, base in [("service", EVM_SERVICE), ("p2p", EVM_P2P)]:
            url = f"{base}/chainweb/0.0/{version}/chain/{c}/height/0/payload/{stored}"
            e = exchange(f"minimal genesis {c} {api} stored", "GET", url, base, accept="application/octet-stream")
            e.update(chain=c, encoded=b64url(encoded), storedHash=stored)
            out.append(e)
    return out


def service_requests(service, version):
    base = f"{service}/chainweb/0.0/{version}"
    out = [
        exchange("info", "GET", f"{service}/info", service),
        exchange("cut", "GET", f"{base}/cut", service),
        exchange("health-check", "GET", f"{service}/health-check", service),
        exchange("header object", "GET", f"{base}/chain/25/header?minheight=0&maxheight=1", service,
                 accept="application/json;blockheader-encoding=object"),
    ]
    for c in [0, 20, 25]:
        out += [
            exchange(f"block {c}", "GET", f"{base}/chain/{c}/block", service),
            exchange(f"block branch {c}", "POST", f"{base}/chain/{c}/block/branch", service, body="{}",
                     content_type="application/json"),
            exchange(f"pact spv {c}", "POST", f"{base}/chain/{c}/pact/spv", service, body="{}",
                     content_type="application/json"),
            exchange(f"pact local {c}", "POST", f"{base}/chain/{c}/pact/api/v1/local", service, body="{}",
                     content_type="application/json"),
            exchange(f"spv event {c}", "GET", f"{base}/chain/0/spv/chain/{c}/height/1/transaction/0/event/0", service),
            exchange(f"peer {c}", "GET", f"{base}/chain/{c}/peer", service),
        ]
    out += [
        exchange("spv event bad height", "GET", f"{base}/chain/0/spv/chain/20/height/9999/transaction/0/event/0", service),
        exchange("spv event bad transaction", "GET", f"{base}/chain/0/spv/chain/20/height/1/transaction/7/event/0", service),
        exchange("block updates", "GET", f"{base}/block/updates", service),
        exchange("mempool", "POST", f"{base}/chain/0/mempool/getPending", service, body="{}",
                 content_type="application/json"),
        exchange("config on service", "GET", f"{base}/config", service),
    ]
    return out


def p2p_requests(p2p, version):
    base = f"{p2p}/chainweb/0.0/{version}"
    out = [
        exchange("config", "GET", f"{base}/config", p2p),
        exchange("cut", "GET", f"{base}/cut", p2p),
        exchange("cut peers", "GET", f"{base}/cut/peer", p2p),
    ]
    for c in [0, 20, 25]:
        out += [
            exchange(f"peer {c}", "GET", f"{base}/chain/{c}/peer", p2p),
            exchange(f"mempool peer {c}", "GET", f"{base}/chain/{c}/mempool/peer", p2p),
            exchange(f"pact payload {c}", "GET", f"{base}/chain/{c}/payload/{'A' * 43}", p2p),
            exchange(f"payload miss {c}", "GET", f"{base}/chain/{c}/height/0/payload/{'A' * 43}", p2p),
        ]
    return out


def reth_rewind(chain):
    """Two blocks built on reth through the Engine API as the EVM provider
    builds them, then a forkchoice update to the first without payload
    attributes, as the provider sends on a rewind: what reth answers and
    where its head is after. The provider itself builds nothing on the
    pinned pair (its getPayloadV4 response does not decode), so the blocks
    are built here."""
    miner = "0xd42d71cdc2a0a78fe7fbe7236c19925f62c442ba"
    zero = "0x" + "00" * 32
    head = eth(chain, "eth_getBlockByNumber", ["0x0", False])["result"]
    built = []
    for n in (1, 2):
        state = {"headBlockHash": head["hash"], "safeBlockHash": head["hash"], "finalizedBlockHash": head["hash"]}
        attributes = {
            "timestamp": hex(int(head["timestamp"], 16) + 1),
            "prevRandao": zero,
            "suggestedFeeRecipient": miner,
            "withdrawals": [{"index": hex(n), "validatorIndex": "0x0", "address": miner, "amount": hex(235155408)}],
            "parentBeaconBlockRoot": zero,
        }
        fcu = engine(chain, "engine_forkchoiceUpdatedV3", [state, attributes])
        time.sleep(1.5)
        got = engine(chain, "engine_getPayloadV4", [fcu["result"]["payloadId"]])
        payload = got["result"]["executionPayload"]
        status = engine(chain, "engine_newPayloadV4",
                        [payload, [], zero, got["result"]["executionRequests"]])
        moved = engine(chain, "engine_forkchoiceUpdatedV3",
                       [{"headBlockHash": payload["blockHash"], "safeBlockHash": payload["blockHash"],
                         "finalizedBlockHash": payload["blockHash"]}, None])
        built.append({"getPayloadV4": got, "newPayloadV4": status, "forkchoice": moved})
        head = eth(chain, "eth_getBlockByNumber", ["latest", False])["result"]
    first = eth(chain, "eth_getBlockByNumber", ["0x1", False])["result"]
    state = {"headBlockHash": first["hash"], "safeBlockHash": first["hash"], "finalizedBlockHash": first["hash"]}
    answer = engine(chain, "engine_forkchoiceUpdatedV3", [state, None])
    after = eth(chain, "eth_getBlockByNumber", ["latest", False])["result"]
    return {"built": built,
            "before": {"number": head["number"], "hash": head["hash"]},
            "forkchoice": state, "answer": answer,
            "after": {"number": after["number"], "hash": after["hash"]}}


# --------------------------------------------------------------------------
# The branch's development network: twenty Pact chains, HashedAdjacentRecord
# from genesis, its stale genesis pins.


def dev_node(*extra, network="development"):
    docker("rm", "-f", DEV_CONTAINER, check=False)
    dev_mode = [] if network == "mainnet01" else ["--disable-pow"]
    docker(
        "run", "-d", "--name", DEV_CONTAINER, "--platform", "linux/amd64",
        "-p", "127.0.0.1:18592:1848", "-p", "127.0.0.1:18591:1789",
        "-v", f"{HERE}/config:/config:ro",
        "--entrypoint", "/chainweb/chainweb-node", NODE_IMAGE,
        f"--config-file=/config/{network}.yaml",
        f"--config-file=/config/{network}-providers.yaml",
        "--database-directory=/chainweb/db", *dev_mode, *extra,
    )
    deadline = time.time() + 600
    while time.time() < deadline:
        try:
            if http("GET", f"{DEV_SERVICE}/info", timeout=3)[0] == 200:
                return
        except OSError:
            pass
        state = docker("inspect", "-f", "{{.State.Running}}", DEV_CONTAINER, capture=True).stdout.strip()
        if state != "true":
            raise RuntimeError("the node exited: " + exit_reason(dev_logs()))
        time.sleep(2)
    raise RuntimeError("the node did not come up")


def exit_reason(logs):
    """The line a node that stopped by itself printed last about why."""
    lines = [line for line in logs.splitlines() if line.startswith("chainweb-node:")]
    return lines[-1][:600] if lines else logs[-600:]


def dev_logs():
    return docker("logs", DEV_CONTAINER, check=False, capture=True).stdout or ""


def record_development(keep):
    version = "development"
    try:
        dev_node()
        source = {"recorded": int(time.time()), "images": image_source()}
        stream = HeaderStream(DEV_SERVICE, version, events=80)
        time.sleep(2)
        miner = Miner(DEV_SERVICE, version)
        cut = miner.mine(until_height=4)
        print("cut heights:", sorted(set(cut.values())), "refusals:", miner.refusals)
        top = max(miner.settle().values())
        recorded = headers(DEV_SERVICE, version, range(20), top)
        write(version, "headers.json", {"source": source, "version": version, "chains": recorded})
        write(version, "work.json", {"source": source, "works": miner.works, "refusals": miner.refusals})
        write(version, "header-updates.txt", stream.text())
        genesis = {c: header_fields(recorded[str(c)][0])["payload"] for c in [0, 1]}
        computed = {0: "1I4CRQ2BGFZEFr7_X_U1hMPPZI4YMbfxEr6cyrRYlsA", 1: "jrfVQ_AVbtnWRVXeUhyNurrz1XXl37sofUfEBh7EBG0"}
        requests = []
        for c in [0, 1]:
            for api, base in [("service", DEV_SERVICE), ("p2p", DEV_P2P)]:
                b = f"{base}/chainweb/0.0/{version}/chain/{c}"
                for label, h in [("pinned", genesis[c]), ("computed", computed[c])]:
                    requests += [
                        exchange(f"genesis {label} {c} {api} new", "GET", f"{b}/height/0/payload/{h}", base,
                                 accept="application/json"),
                        exchange(f"genesis {label} {c} {api} new binary", "GET", f"{b}/height/0/payload/{h}", base,
                                 accept="application/octet-stream"),
                        exchange(f"genesis {label} {c} {api} old", "GET", f"{b}/payload/{h}", base),
                        exchange(f"genesis {label} {c} {api} old outputs", "GET", f"{b}/payload/{h}/outputs", base),
                    ]
        requests += [
            exchange("pact local 0", "POST", f"{DEV_SERVICE}/chainweb/0.0/{version}/chain/0/pact/api/v1/local",
                     DEV_SERVICE, body="{}", content_type="application/json"),
            exchange("info", "GET", f"{DEV_SERVICE}/info", DEV_SERVICE),
        ]
        write(version, "service.json", {"source": source, "service": requests})
        write(version, "batches.json", {"source": source, "batches": batches(DEV_SERVICE, DEV_P2P, version, recorded, [0])})
        write(version, "payloads.json", {"source": source, "payloads": payloads(DEV_SERVICE, DEV_P2P, version, {"0": recorded["0"]})})
    finally:
        if not keep:
            docker("rm", "-f", DEV_CONTAINER, check=False)


# --------------------------------------------------------------------------
# Defects (revolution.md 8.2) that need a node of their own.


def record_defects(keep):
    found = {}
    # /mining/solved where HashedAdjacentRecord is off. development
    # bounded below the fork and recap-development (the fork at 40) are
    # tried first; neither runs its genesis. mainnet01, alone and with no
    # peers, mines its first blocks at the largest target.
    for name, args in [("developmentBoundedBelowTheFork", ["--fork-upper-bound=chainweb228Pact"]),
                       ("recapDevelopment", ["--chainweb-version=recap-development"])]:
        try:
            dev_node(*args)
            found[name] = {"started": True}
        except RuntimeError as e:
            found[name] = {"started": False, "exit": str(e)}
        finally:
            docker("rm", "-f", DEV_CONTAINER, check=False)
    try:
        dev_node(network="mainnet01")
        miner = Miner(DEV_SERVICE, "mainnet01")
        before = miner.cut_heights()
        miner.mine(until_height=1, max_stall=30)
        after = miner.cut_heights()
        logs = dev_logs()
        orphaned = [line for line in logs.splitlines() if "orphaned" in line]
        work_errors = sorted({line.split("]", 1)[-1].strip()[:200] for line in logs.splitlines()
                              if "randomWork" in line and "Info" not in line})
        found["solvedWithoutHashedAdjacentRecord"] = {
            "version": "mainnet01",
            "solvedStatuses": sorted({w["solved"] for w in miner.works}),
            "submissions": len(miner.works),
            "refusals": miner.refusals,
            "cutMoved": before != after,
            "orphanedLogLines": len(orphaned),
            "sample": orphaned[0].split("]", 1)[-1].strip()[:300] if orphaned else None,
            "workErrors": work_errors,
        }
    except RuntimeError as e:
        found["solvedWithoutHashedAdjacentRecord"] = {"version": "mainnet01", "error": str(e)}
    finally:
        docker("rm", "-f", DEV_CONTAINER, check=False)
    # evm-development with its Pact chains configured, as the sandbox does.
    with open(os.path.join(HERE, "config", "payload-providers.yaml")) as f:
        evm_only = f.read()
    pact = "".join(
        f"    chain-{c}:\n      type: pact\n      miner:\n        account: NoMiner\n"
        f"        predicate: <\n        public-keys: []\n" for c in range(20)
    )
    path = os.path.join(HERE, "config", "payload-providers-with-pact.yaml")
    with open(path, "w") as f:
        f.write(evm_only + pact)
    try:
        docker("compose", "down", "-v", check=False)
        env = dict(os.environ, PACTBOX_REVOLUTION_PROVIDERS="payload-providers-with-pact.yaml")
        subprocess.run(["docker", "compose", "up", "-d"], cwd=HERE, env=env, check=True)
        deadline = time.time() + 300
        while time.time() < deadline:
            state = docker("compose", "ps", "-a", "--format", "{{.Name}} {{.State}}", capture=True).stdout
            if "rev-node-1 exited" in state:
                break
            time.sleep(3)
        logs = docker("compose", "logs", "rev-node", check=False, capture=True).stdout or ""
        found["evmDevelopmentWithPact"] = {
            "exited": "rev-node-1 exited" in state,
            "error": [line.split("|", 1)[-1].strip() for line in logs.splitlines()
                      if "fork cannot be at genesis" in line or "Guards.hs" in line][:3],
        }
    finally:
        os.remove(path)
        if not keep:
            docker("compose", "down", "-v", check=False)
    write("revolution-defects", "defects.json", found)


# --------------------------------------------------------------------------
# A chainweb-node 3.2.1 development node already running, which nothing
# here changes: its genesis headers, a recent window of headers on every
# chain and its update stream, for checking that 3.2.1 networks are
# untouched.


def record_devnet_321(url):
    version = "development"
    name = "development-3.2.1"
    source = {"recorded": int(time.time()), "node": "chainweb-node 3.2.1", "url": url}
    stream = HeaderStream(url, version, events=40)
    cut = get_json(f"{url}/chainweb/0.0/{version}/cut")
    low = min(h["height"] for h in cut["hashes"].values())
    chains = sorted(int(c) for c in cut["hashes"])
    genesis, window = {}, {}
    for c in chains:
        base = f"{url}/chainweb/0.0/{version}/chain/{c}/header"
        genesis[str(c)] = get_json(f"{base}?minheight=0&maxheight=0")["items"]
        window[str(c)] = get_json(f"{base}?minheight={low - 6}&maxheight={low - 1}")["items"]
    text = stream.text()
    streamed = {}
    for line in text.splitlines():
        if line.startswith("data:"):
            h = json.loads(line[5:])["header"]
            url_h = f"{url}/chainweb/0.0/{version}/chain/{h['chainId']}/header/{h['hash']}"
            streamed.setdefault(str(h["chainId"]), []).append(get_json(url_h))
    write(name, "genesis.json", {"source": source, "version": version, "chains": genesis})
    write(name, "headers.json", {"source": source, "version": version, "chains": window})
    write(name, "streamed.json", {"source": source, "version": version, "chains": streamed})
    write(name, "header-updates.txt", text)
    write(name, "service.json", {"source": source, "service": [
        exchange("info", "GET", f"{url}/info", url),
        exchange("cut", "GET", f"{url}/chainweb/0.0/{version}/cut", url),
    ]})


# --------------------------------------------------------------------------
# BlockHistory2: a chainweb-node 3.2.1 development node's Pact databases,
# and the same databases after the Revolution branch's node (evm/main and
# #55) migrated them on its first start.


def run_321(volume, port):
    docker("rm", "-f", "pactbox-revolution-321", check=False)
    docker(
        "run", "-d", "--name", "pactbox-revolution-321", "--platform", "linux/amd64",
        "-p", f"127.0.0.1:{port}:1848", "-v", f"{volume}:/db", "--entrypoint", "/cw/chainweb-node",
        NODE_321_IMAGE, "--chainweb-version=development", "--database-directory=/db", "--disable-pow",
        "--enable-mining-coordination", f"--mining-public-key={SENDER00}", "--service-port=1848",
        "--service-interface=0.0.0.0", "--enable-private", "--log-level=warn", "--disable-telemetry-logger",
    )
    wait_for(f"http://127.0.0.1:{port}/info")


def mine_321(url, until):
    """3.2.1's mining API: work for the configured miner, which goes back
    unchanged (the development network takes any nonce)."""
    miner = json.dumps({"account": f"k:{SENDER00}", "predicate": "keys-all", "public-keys": [SENDER00]})
    base = f"{url}/chainweb/0.0/development"
    while min(h["height"] for h in get_json(f"{base}/cut")["hashes"].values()) < until:
        status, _, work = http("GET", f"{base}/mining/work", body=miner, content_type="application/json")
        if status == 200:
            http("POST", f"{base}/mining/solved", body=work[36:], content_type="application/octet-stream")


def migrate(image, volume, label):
    """Starts the branch's node on a copy of the 3.2.1 database, which
    migrates each chain's BlockHistory when its Pact provider starts, and
    stops it once its service API answers, every provider having
    started."""
    name = f"pactbox-revolution-migrate-{label}"
    docker("rm", "-f", name, check=False)
    docker(
        "run", "-d", "--name", name, "--platform", "linux/amd64", "-p", "127.0.0.1:18594:1848",
        "-v", f"{HERE}/config:/config:ro", "-v", f"{volume}:/chainweb/db", "--entrypoint", "/chainweb/chainweb-node",
        image, "--config-file=/config/development.yaml", "--config-file=/config/development-providers.yaml",
        "--database-directory=/chainweb/db", "--disable-pow",
    )
    try:
        wait_for("http://127.0.0.1:18594/info")
    finally:
        logs = docker("logs", name, check=False, capture=True).stdout or ""
        docker("stop", name, check=False)
        docker("rm", "-f", name, check=False)
    said = []
    for line in logs.splitlines():
        if ("igration" in line or "BlockHistory" in line) and ("|chain=0|" in line or "|chain=1|" in line):
            chain = line.split("|chain=", 1)[1].split("|", 1)[0]
            said.append(f"chain {chain}: " + line.split("type=ChainwebApp] ", 1)[-1].strip()[:160])
    return said


def copy_out(volume, chain, dest, tmp):
    """`VACUUM INTO` copy of a chain's Pact database, zstd-compressed, as
    chainweb-node's own backup copies it. `tmp` is a directory Docker can
    mount, kept for the whole recording: a bind mount of one deleted and
    made again can go stale."""
    for f in os.listdir(tmp):
        os.remove(os.path.join(tmp, f))
    docker("run", "--rm", "-v", f"{volume}:/db", "-v", f"{tmp}:/out", "--entrypoint", "/bin/sh",
           NODE_321_IMAGE, "-c", f"cp /db/0/sqlite/pact-v1-chain-{chain}.sqlite* /out/")
    raw = os.path.join(tmp, f"pact-v1-chain-{chain}.sqlite")
    vacuumed = os.path.join(tmp, "vacuumed.sqlite")
    import sqlite3
    with sqlite3.connect(raw) as db:
        db.execute(f"VACUUM INTO '{vacuumed}'")
    subprocess.run(["zstd", "-q", "-19", "-f", vacuumed, "-o", dest], check=True)


def record_blockhistory2():
    name = "blockhistory2-snapshot"
    out = os.path.join(FIXTURES[0], name)
    os.makedirs(out, exist_ok=True)
    port, url = 18593, "http://127.0.0.1:18593"
    volumes = {k: f"pactbox-revolution-bh2-{k}" for k in ["321", "main", "fix55"]}
    for v in volumes.values():
        docker("volume", "rm", "-f", v, check=False)
        docker("volume", "create", v, capture=True)
    try:
        run_321(volumes["321"], port)
        mine_321(url, until=12)
        subprocess.run(
            ["cargo", "run", "-q", "-p", "pactbox-chainweb-sync", "--example", "record_blocks", "--",
             url, "development", os.path.join(out, "blocks.json"), "20", "0"],
            check=True, cwd=os.path.join(HERE, "..", "..", ".."),
        )
        docker("stop", "pactbox-revolution-321")
        docker("rm", "-f", "pactbox-revolution-321")
        for k in ["main", "fix55"]:
            docker("run", "--rm", "-v", f"{volumes['321']}:/from", "-v", f"{volumes[k]}:/to",
                   "--entrypoint", "/bin/sh", NODE_321_IMAGE, "-c", "cp -a /from/. /to/")
        found = {"source": {"recorded": int(time.time()), "chainweb-node-3.2.1": NODE_321_IMAGE,
                            "evm/main": NODE_IMAGE, "#55": FIX55_IMAGE}}
        found["evm/main"] = migrate(NODE_IMAGE, volumes["main"], "main")
        found["#55"] = migrate(FIX55_IMAGE, volumes["fix55"], "fix55")
        tmp = os.path.abspath(os.path.join(HERE, "..", "target-sqlite"))
        os.makedirs(tmp, exist_ok=True)
        try:
            for chain in [0, 1]:
                copy_out(volumes["321"], chain, os.path.join(out, f"chain-{chain}.sqlite.zst"), tmp)
                copy_out(volumes["main"], chain, os.path.join(out, f"chain-{chain}.migrated.sqlite.zst"), tmp)
                copy_out(volumes["fix55"], chain, os.path.join(out, f"chain-{chain}.ctxdata.sqlite.zst"), tmp)
        finally:
            subprocess.run(["rm", "-rf", tmp], check=True)
        write(name, "migration.json", found)
    finally:
        docker("rm", "-f", "pactbox-revolution-321", check=False)
        for v in volumes.values():
            docker("volume", "rm", "-f", v, check=False)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("what", choices=["evm-development", "development", "defects", "devnet-3.2.1", "blockhistory2"])
    p.add_argument("--keep", action="store_true", help="leave the reference running")
    p.add_argument("--out", help="where to write, instead of the fixtures directory")
    p.add_argument("--url", default="http://127.0.0.1:18490", help="the 3.2.1 node for devnet-3.2.1")
    a = p.parse_args()
    if a.out:
        FIXTURES[0] = a.out
    if a.what == "devnet-3.2.1":
        return record_devnet_321(a.url)
    if a.what == "blockhistory2":
        return record_blockhistory2()
    {"evm-development": record_evm_development, "development": record_development,
     "defects": record_defects}[a.what](a.keep)


if __name__ == "__main__":
    sys.exit(main())
