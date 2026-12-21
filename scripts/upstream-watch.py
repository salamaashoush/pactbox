#!/usr/bin/env python3
"""Compares kda-community's work and mainnet's fork state with a baseline.

`scripts/upstream.json` records what this repository was last checked
against. A difference prints and, with `--issue`, opens one GitHub issue
or updates the one still open. After reviewing the change, `--update`
rewrites the baseline. Needs `gh`.
"""

import argparse
import base64
import json
import pathlib
import struct
import subprocess
import sys
import urllib.request

BASELINE = pathlib.Path(__file__).with_name("upstream.json")
TITLE = "Upstream moved past the recorded baseline"
REPOS = ("pact-5", "chainweb-node", "kadena-reth", "KIPs")
NODE = "https://api.chainweb-community.org/chainweb/0.0/mainnet01"


def gh(*args, stdin=None):
    return subprocess.run(
        ["gh", *args], input=stdin, check=True, stdout=subprocess.PIPE, text=True
    ).stdout


def api(path):
    return json.loads(gh("api", f"repos/kda-community/{path}"))


def get(path):
    request = urllib.request.Request(NODE + path, headers={"Accept": "application/json"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def fork_state():
    """The fork number and whether any chain's head carries votes: the low
    and high 32 bits of a header's first word."""
    number, voting = 0, False
    for chain, head in get("/cut")["hashes"].items():
        text = get(f"/chain/{chain}/header/{head['hash']}")
        header = base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))
        (word,) = struct.unpack("<Q", header[:8])
        number = max(number, word & 0xFFFFFFFF)
        voting = voting or word >> 32 != 0
    return {"mainnet fork number": number, "mainnet fork votes": voting}


def observe():
    seen = {}
    for repo in REPOS:
        info = api(repo)
        branch = info["default_branch"]
        seen[f"{repo} {branch}"] = api(f"{repo}/commits/{branch}")["sha"]
        releases = api(f"{repo}/releases?per_page=1")
        seen[f"{repo} release"] = releases[0]["tag_name"] if releases else None
        for pull in api(f"{repo}/pulls?state=open&per_page=100"):
            if pull["user"]["type"] != "Bot":
                seen[f"{repo}#{pull['number']}"] = pull["head"]["sha"]
    return seen | fork_state()


def link(key):
    if "#" in key:
        repo, number = key.split("#")
        return f"https://github.com/kda-community/{repo}/pull/{number}"
    repo = key.split()[0]
    return f"https://github.com/kda-community/{repo}" if repo in REPOS else NODE + "/cut"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--issue", action="store_true", help="open or update the GitHub issue")
    parser.add_argument("--update", action="store_true", help="record what is upstream now")
    args = parser.parse_args()

    seen = observe()
    if args.update:
        BASELINE.write_text(json.dumps(seen, indent=2, sort_keys=True) + "\n")
        return 0
    known = json.loads(BASELINE.read_text())
    changes = [
        f"- [{key}]({link(key)}): `{known.get(key, 'new')}` to `{seen.get(key, 'closed')}`"
        for key in sorted(known.keys() | seen.keys())
        if known.get(key) != seen.get(key) or (key in known) != (key in seen)
    ]
    if not changes:
        print("upstream matches the baseline")
        return 0
    body = "\n".join(changes) + (
        "\n\nReview each change against `docs/plans/upstream-2026-12.md`, then run"
        " `python3 scripts/upstream-watch.py --update` and commit the baseline.\n"
    )
    print(body)
    if args.issue:
        issues = json.loads(gh("issue", "list", "--state", "open", "--limit", "200", "--json", "number,title,body"))
        found = next((i for i in issues if i["title"] == TITLE), None)
        if found is None:
            gh("issue", "create", "--title", TITLE, "--body-file", "-", stdin=body)
        elif found["body"].replace("\r\n", "\n").strip() != body.strip():
            gh("issue", "edit", str(found["number"]), "--body-file", "-", stdin=body)
            gh("issue", "comment", str(found["number"]), "--body", "Upstream moved again; the description is current.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
