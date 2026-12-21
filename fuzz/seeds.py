"""Seeds a fuzz target's corpus from the repository's recorded fixtures.

Usage: seeds.py <target> <corpus directory>

Binary targets get every base64url or hex string the recordings hold,
JSON targets every document inside them, and `pact_source` the Pact
sources of the repository.
"""

import base64
import hashlib
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "crates/pactbox-chainweb-fixtures/fixtures"
BINARY = {"header", "spv", "cbor", "evm_rlp", "payload"}
JSON = {"payload", "spv", "cbor", "evm_rlp", "command", "p2p_json"}
LIMIT = 3000
MAX = 65536


def decoded(text):
    try:
        if text.startswith("0x"):
            return bytes.fromhex(text[2:])
        standard = text.rstrip("=").translate(str.maketrans("-_", "+/"))
        return base64.b64decode(standard + "=" * (-len(standard) % 4), validate=True)
    except ValueError:
        return b""


def walk(value):
    """Every value inside a recording, those in embedded JSON included."""
    yield value
    if isinstance(value, dict):
        for child in value.values():
            yield from walk(child)
    elif isinstance(value, list):
        for child in value:
            yield from walk(child)
    elif isinstance(value, str):
        for text in (value, decoded(value).decode(errors="ignore")):
            if text[:1] in ("{", "["):
                try:
                    yield from walk(json.loads(text))
                except ValueError:
                    pass


def seeds(target):
    if target == "pact_source":
        for suffix in ("pact", "repl"):
            for path in sorted(ROOT.glob(f"crates/**/*.{suffix}")):
                yield path.read_bytes()
        return
    for path in sorted(FIXTURES.rglob("*.json")):
        for value in walk(json.loads(path.read_text())):
            if target in BINARY and isinstance(value, str) and len(value) > 40:
                yield decoded(value)
            elif target in JSON and isinstance(value, (dict, list)):
                yield json.dumps(value, separators=(",", ":")).encode()


def main():
    target, directory = sys.argv[1], pathlib.Path(sys.argv[2])
    written = set()
    for seed in seeds(target):
        name = hashlib.sha256(seed).hexdigest()[:40]
        if 0 < len(seed) <= MAX and name not in written:
            (directory / name).write_bytes(seed)
            written.add(name)
            if len(written) == LIMIT:
                break
    print(f"{target}: {len(written)} seeds")


if __name__ == "__main__":
    main()
