"""Copies the genesis payloads and upgrade transactions of chainweb-node's
generated Haskell modules into this crate as data, their base64url text
unchanged. Usage: python3 -I extract.py <chainweb-node checkout>."""

import json
import pathlib
import re
import sys

GENESIS = [
    *(f"Mainnet{n}Payload" for n in range(10)),
    "Mainnet10to19Payload",
    "Testnet040Payload",
    "Testnet041to19Payload",
    "Testnet060Payload",
    "Testnet061to19Payload",
    "RecapDevelopment0Payload",
    "RecapDevelopment1to9Payload",
    "RecapDevelopment10to19Payload",
    "Development0Payload",
    "Development1to19Payload",
]
UPGRADES = [
    *(f"Mainnet{n}Transactions" for n in range(10)),
    "RecapDevelopmentTransactions",
    "OtherTransactions",
    "CoinV3Transactions",
    "CoinV4Transactions",
    "CoinV5Transactions",
    "CoinV6Transactions",
    "MainnetKADTransactions",
]

source = pathlib.Path(sys.argv[1])
here = pathlib.Path(__file__).parent

for name in GENESIS:
    text = (source / "src/Chainweb/BlockHeader/Genesis" / f"{name}.hs").read_text()
    expected, miner, coinbase, *pairs = re.findall(r'unsafeFromText "([^"]*)"', text)
    payload = {
        "payloadHash": expected,
        "minerData": miner,
        "coinbase": coinbase,
        "transactions": [list(p) for p in zip(pairs[0::2], pairs[1::2])],
    }
    (here / "genesis" / f"{name}.json").write_text(json.dumps(payload, indent=0) + "\n")

for name in UPGRADES:
    text = (source / "src/Chainweb/Pact/Transactions" / f"{name}.hs").read_text()
    listed = text[text.index("mapM decodeTx [") :]
    commands = re.findall(r'"([A-Za-z0-9_-]+)"', listed)
    (here / "upgrades" / f"{name}.txt").write_text("".join(c + "\n" for c in commands))
