# Packages: design for review

This is the design of section 3 of `packages-and-genesis.md` (packages),
written before more code. It keeps that plan's settled decisions (no
registry at first; path, git and on-chain sources; repositories without a
manifest are forked and the fork carries it; `util` becomes a package) and
says where it departs from the rest of that section, and why. Nothing of it
is implemented yet.

## 1. How Pact libraries are built and deployed today

marmalade-v2 (`kda-community/marmalade` at `0404eb7`, `pact/`):

- One repository holds four namespaces' code: `kip` interfaces
  (`pact/kip/*.pact`), a drifted copy of `util` (`pact/util/`), the
  `marmalade-v2` modules and the `marmalade-sale` sale contracts.
- Every marmalade file starts `(namespace (read-msg 'ns))`
  (`ledger/ledger.pact:1`), so the module's own namespace is init data,
  while references to other namespaces are hard-coded:
  `(implements kip.poly-fungible-v3)`, `(use util.fungible-util)`,
  `(marmalade-v2.policy-manager.enforce-init ...)` (`ledger.pact:11-17,220`),
  `policies:[module{kip.token-policy-v2}]`.
- Keysets are hard-coded strings in eight modules:
  `(defconst ADMIN-KS:string "marmalade-v2.marmalade-contract-admin")`
  (`ledger.pact:54`, `policy-manager.pact:11`, each concrete policy), and
  `"marmalade-sale.marmalade-contract-admin"` in both auctions. The keyset
  itself is defined by a deploy script from data:
  `(define-keyset (+ (read-msg 'ns) ".marmalade-contract-admin"))`
  (`marmalade-ns/ns-contract-admin.pact:2`).
- Module names also appear as data: the dutch auction compares a quote's
  `sale-type` with the literal `"marmalade-sale.dutch-auction"`
  (`dutch-auction.pact:143`).
- Init lives in the same file as the module, after it, switched by data:
  `(if (read-msg 'upgrade) ... [(create-table ledger) (create-table tokens)])`
  (`ledger.pact`, last form). Post-install steps are separate files
  (`policy-manager/manager-init.pact` registers the concrete policies).
- Deploy order is a hand-numbered list (`pact/yaml/README.md`, "Deployment
  Order / Dependencies") over request YAML templated with `{{...}}`
  (`pact/yaml/marmalade-v2/*.yaml`); the README says that in another `kip`
  namespace "the links have to be manually fixed before deployment".
- Tests load drifted copies of coin, ns and the fungible interfaces from
  `pact/root/` and register namespaces by hand (`pact/marmalade.repl`).
- Error text in tests embeds the home namespace:
  `"Managed capability not installed: (marmalade-v2.ledger.MINT"`
  (`ledger/ledger.repl:64`).

marmalade-ng (`kda-community/marmalade-ng` at `1e50368`):

- Sources are namespace-free (`pact/ledger.pact` names siblings bare:
  `(use token-policy-ng-v1 [token-info])`), and deploys run m4 over them:
  `define(`kip', __KIP_NAMESPACE__)` then `(namespace "__NAMESPACE__")` and
  `include(ledger.pact)` (`deployment/templates/core-ledger.m4`). m4
  rewrites every `kip` token, in strings and comments too, and nothing
  checks the result. Init is `ifdef(`__INIT__', (create-table ...))`.
- Namespaces per network are Makefile variables
  (`deployment/Makefile`: mainnet `n_4e470a97...` for modules and
  `n_4e47017e...` for its `kip` interface); keyset names and the governance
  lock flag are data (`deployment/mainnet_data.yaml`).
- Governance is one `governance` module whose keyset name is a constant
  read from data at install, `(defconst ADMIN-KEYSET:string (read-string
  "admin_keyset"))` (`pact/governance.pact:3`), and every module's
  `GOVERNANCE` capability calls it.
- It depends on modules that already exist on chain and are never
  deployed by it: `free.util-strings`, `free.util-time`,
  `free.util-fungible` (`pact/ledger.pact:5-7`). Its tests get them from a
  git submodule of copied files (`.gitmodules`: `kadena_repl_sandbox`).

`util` and other on-chain libraries (pact-corpus `1cf5550`, chain 0):

- `util.guards` (governance `AUTONOMOUS`, `(enforce false
  "Non-upgradeable")`), `util.guards1`, and `util.fungible-util`, whose
  governance is the root keyset `'util-ns-admin` and which
  `(implements kip.account-protocols-v1)`
  (`0/latest/util.fungible-util-10650267.pact:2,5`). So `util` depends on
  `kip`.
- Stored `code` has no `(namespace ...)` form: the namespace is outside
  the module text.
- `free.util-strings` has 12 versions on chain 0 (`0/modules`): libraries
  upgrade in place under one name. A Pact module's identity is its
  namespaced name; its version is its hash at a point in time.
- `kip` holds interfaces from different repositories (marmalade's
  `poly-fungible-v3` and `token-policy-v2`, marmalade-ng's
  `ng-poly-fungible-v1` on its own `kip` namespace). A namespace is shared
  between packages; module names, not packages, must not collide.

Pact 5 rules that constrain the design (pact-5 `72f4276`):

- A module hash is Blake2b over the CBOR of the lowered module
  (`IR/ModuleHashing.hs:134`), covering the namespaced name, governance,
  and every external reference's module hash, excluding source text and
  spans. The same text under another namespace, or over a dependency at
  another hash, hashes differently.
- A new keyset must be named `<current namespace>.<name>` when
  `FlagRequireKeysetNs` is set (`CEK/CoreBuiltin.hs:1146-1169`,
  `MismatchingKeysetNamespace`), which Chainweb sets. A root keyset such as
  `util-ns-admin` cannot be created on a fresh network.
- Interfaces cannot be upgraded (`Compile.hs:180`); `(use m "hash")`
  checks the current hash only (`IR/Desugar.hs:1498`).
- A module deployed before the Pact 5 fork keeps its Pact 4 hash, which
  this compiler cannot reproduce from its source.

What this means for a package. The deploy unit is a file, not a module
(module plus init forms). There are four kinds of parameter: the
package's namespace, other packages' namespaces, keyset names, and init
data including the upgrade flag. Some dependencies exist on chain and must
never be redeployed. Ordering is knowledge the compiler already has
(the references lowering resolves) that projects currently keep by hand.

## 2. Other ecosystems, and what carries over

Read from the sources at: rust-lang/cargo `1c15dee`, npm/cli `787f152`
(npm 12), golang/website `f9824da` (`_content/ref/mod.md`),
foundry-rs/book `438e83a`, mario-eth/soldeer `de2fbd1`, MystenLabs/sui
`fa7e373` with sui-docs `8f3ae4d`, aptos-labs/aptos-core `e3d804a`,
solana-foundation/anchor `0856c92`.

Pinning. Cargo writes the resolved commit of a git dependency into the
lock when it is added and moves it only on `cargo update`
(`doc/book/src/reference/specifying-dependencies.md`, "Choice of
commit"); Foundry's `foundry.lock` keeps both the ref asked for and the
commit, `{"tag":{"name":"v5.0.0","rev":"<sha>"}}`
(`src/pages/projects/dependencies.mdx:29-53`). Applies: the manifest
states intent (`tag`, `rev`), the lock the full commit.

Lock shape. Cargo's lock is versioned TOML, `[[package]]` entries sorted by
name with short dependency edges and a checksum (`src/resolver/encode.rs`,
lines 66-98 and 511, 612); path packages carry no source, so their names
must be unique. Go has no lock, because minimal version selection is
deterministic (`mod.md:1063-1068`), and records hashes in `go.sum`.
Applies: sorted versioned TOML, unique names, a checksum per entry. Go's
argument does not carry over whole, since on-chain sources change
under a pin and must be recorded.

Resolution. Cargo unifies semver-compatible versions and lets majors
coexist as distinct crates. Its `links` key allows one copy of a native
library and makes two a resolve error (`reference/resolver.md`, "links").
npm nests duplicates and warns that install order can change the tree
(`commands/npm-install.md:361-388`); Go selects the highest minimum each
requirer asks for (`mod.md:1042-1081`) and makes a new major a new path,
`/v2` (`mod.md:220-261`); Foundry has no resolver
(`dependencies.mdx:244-307`). Applies: a Pact module name in a namespace is
Cargo's `links` case, one copy per network, and Pact already writes majors
into names (`poly-fungible-v3`), as Go does. So: MVS over tags, no
nesting, and a duplicate module name is an error.

Integrity. Go hashes "the names and contents of files ... in a
deterministic order", not the archive, and a mismatch is a security error
that deletes the download (`mod.md:4100-4118`); its checksum database is a
transparent log (`mod.md:4170-4190`). Soldeer hashes a folder the same way
(`crates/core/src/utils.rs:146-215`). Cargo checksums only registry
tarballs, so a git dependency is pinned by its commit alone, and fetches
submodules recursively (`specifying-dependencies.md:310-320`). npm 12
blocks dependency install scripts by default
(`commands/npm-approve-scripts.md`) but still builds git dependencies with
`prepare` scripts at install (`configuring-npm/package-json.md:654-666`).
Applies: a tree hash for git and path sources; on chain, the module hash
plays the part of Go's public log. Pact has no build scripts; the design
keeps it that way and fetches no submodules.

Vendoring and workspaces. `cargo vendor` writes per-crate checksums that
are "not a security mechanism" (`reference/source-replacement.md:136-149`);
Go checks `vendor/modules.txt` against `go.mod` (`mod.md:1652-1698`), and
its download cache is itself a valid proxy (`mod.md:3019-3023`). All three
honour overrides only at the root (`reference/workspaces.md`,
`mod.md:823-880`, npm `overrides`). Applies: `vendor/` checked against the
lock, a `--locked` mode that refuses to change the lock, one lock per
workspace root.

Renaming. Cargo renames with `package =`
(`specifying-dependencies.md:581-640`), npm with `alias@npm:`
(`using-npm/package-spec.md:33-43`); Go refuses, a replacement must keep
the module path (`mod.md:840-843`). Foundry remaps import prefixes, and its
book records that version 1.9 "silently compiled all three against
`permit2`'s copy" when remappings overlapped (`dependencies.mdx:130`).
Applies, as a warning: Pact's binding is a rename of namespaces, and it
must never resolve silently. Here a binding is per network and per
namespace, recorded in the lock, and any collision is an error.

On-chain addressing. Move substitutes addresses in the compiler: Aptos
passes a name-to-address table to the compiler and fails on unbound names
(`third_party/move/tools/move-package/src/resolution/resolution_graph.rs:205-212,1020`);
Sui binds each dependency's name to its `original-id` per build
environment (`external-crates/move/crates/move-package/src/graph/package_info.rs`)
and records each publication per environment, with the chain id, in a
committed `Published.toml` (`move-package/src/schema/pubfile.rs:14-40`;
sui-docs `develop/manage-packages/move-package-management.mdx:73`). Anchor
regex-rewrites the `declare_id!` literal in source (`cli/src/lib.rs:7069-7140`).
Applies: Pact stores source, so the chosen namespace must appear in the
deployed text as in Anchor, but the substitution belongs in the compiler as
in Move, with text emitted from what the compiler bound; the per-network
publication record is the lock's `[[network]]`, keyed by network id.

Verification. Sui's `verify-source` rebuilds with the recorded toolchain
and reads addresses from the publication record, never from an argument,
so verification and linking cannot disagree
(`crates/sui-source-verification/DESIGN.md:3-23,56-105`); Anchor verifies
through reproducible Docker builds. Applies: Pact needs no rebuild, only
the binding, which must therefore come from the committed manifest and
lock, never a command-line flag.

Upgrades and deployed dependencies. Sui's `UpgradeCap` policies only
tighten, and the CLI checks layout compatibility before sending
(`crates/sui-framework/packages/sui-framework/sources/package.move:76-126`;
sui-docs `upgrade.mdx:83-103`); Aptos requires every dependency to exist
on chain and to have an upgrade policy no weaker than the dependent's
(`aptos-move/framework/aptos-framework/sources/code.move:317-365`). Sui
refuses to publish a dependency without a publication on the target, and
deploys dependencies only on explicit request (`crates/sui-move-build/src/lib.rs:331-350`).
Anchor brings mainnet programs into a local validator by cloning accounts
(`[[test.validator.clone]]`, anchor docs `reference/anchor-toml.mdx:126-186`).
Applies: Pact's per-module governance is the upgrade capability. A
pre-flight compatibility check and Aptos's governance rule are lints for the
deploy engine. A dependency missing on a real network is refused unless the
user explicitly binds it to a namespace they deploy to. Locally,
dependencies are redeployed from source, since Chainweb state cannot be
cloned into a fresh network except through a snapshot.

What does not apply: semver ranges against a registry (there is none, and
an on-chain module has no version but its hash); npm's nested duplicates;
Sui's coexisting versions under one identity (a Pact upgrade replaces the
module in place, so a hash pin fails after an upstream upgrade, which is
intended); bytecode rebuild verification.

## 3. The package model

A package is a directory with a `pact.toml` holding a `[package]` table.
It has exactly one home namespace, the namespace its sources are written
against; a repository with code for several namespaces (marmalade) holds
several packages, one per namespace, in a workspace. One namespace per
package keeps binding, keysets and the namespace guard at one granularity:
all of a namespace's keysets and modules move together when it is bound.

A package declares:

- `contracts`: the files it deploys, as globs relative to the package root.
  Each file is a deploy unit (module or interface plus trailing forms such
  as marmalade's `create-table` switch). No order is written: it comes from
  lowering (section 6).
- `deploy`: transactions besides modules, with exactly the shape and
  meaning of a project's `[[deploy]]` entries in `project-and-deploy.md`
  (2.1, 2.3): marmalade's `manager-init.pact` is one with
  `when = "install"`. No second step model.
- `keysets`: the keyset names the sources write as `"<home>.<name>"`, each
  with a role the deployer maps to key material per network.
- `data`: the message keys its files read at deploy, each filled from
  `namespace` (the bound home namespace), `keyset:<name>` (a declared
  keyset's bound full name), or a literal value. marmalade-ng's
  `admin_keyset` is `keyset:admin`. The upgrade flag is the project's
  `upgrade-key`, which the deployer sets from the chain.
- `tests`: `.repl` files, run with the dependency closure installed.
- `deployed.<network>`: where the package already lives on a real network
  (namespace, chains). Consumers never redeploy it there; the lock pins
  the hashes found.
- `dependencies`: other packages, with the same entry syntax as a
  project's `[dependencies]`.

Manifest sketch (the schema itself is the project agent's to publish;
this is what the package side needs from it):

```toml
[package]
name = "marmalade"
version = "2.1.0"
namespace = "marmalade-v2"
contracts = ["pact/ledger/*.pact", "pact/policy-manager/*.pact", "pact/concrete-policies/**/*.pact"]
tests = ["pact/**/*.repl"]

[package.keysets]
marmalade-contract-admin = "admin"

[package.data]
ns = "namespace"

[[package.deploy]]
name = "policy-init"
code-file = "pact/policy-manager/manager-init.pact"
when = "install"

[package.deployed.mainnet01]
namespace = "marmalade-v2"
chains = "all"

[package.dependencies]
kip = { git = "https://github.com/acme/marmalade", rev = "<sha>" }
util = { path = "../util" }
```

One manifest model: `kda-pact-project` owns `pact.toml` and parses
`[package]` and `[dependencies]` into its typed data
(`project-and-deploy.md` section 2). `kda-pact-packages` depends on
`kda-pact-project` for those types and for the deploy unit type the
planner consumes, and produces those units; `kda-pact-project` does not
depend on `kda-pact-packages`, and the CLI composes the two. No crate
cycle and no second model. A package's keyset roles are filled from the
consumer's `[keysets.<name>]` and network signers, the same mechanism the
project uses for its own keysets.

## 4. Sources, resolution, lock, cache, security

Sources:

- `path = "../mylib"`: read in place, never copied, checksummed into the
  lock so a change is visible.
- `git = "<url>"` with `rev` (a commit) or `tag` (resolved to a commit by
  `pact add` and recorded); optional `path` selects a workspace member,
  else the member whose `[package].name` matches the dependency's name.
- `chain = "<network>"` with `modules = ["util.guards"]`: fetched by
  `describe-module` over `/local` through `kda-chainweb-sync`'s `NodeApi`
  (the one node client, paced off the node's rate-limit headers), pinned
  to the returned hash per chain.

Resolution:

- The graph is built from manifests only. A package is identified by its
  source (normalised URL plus member, path, or network plus module set).
- Versions: within one source, requirements given as `tag` order by
  semver and the highest required tag within a major is chosen (Go's
  minimal version selection); `rev` requirements are exact and must agree.
  The root manifest's own entry wins over any transitive one; anything
  else that disagrees is a conflict naming both requirers.
- Collision is checked per module name under each network's binding, not
  per package: two packages may share `kip`, two modules may not share a
  name there.
- Package-level cycles are refused at resolution.

Lock (`pact.lock`, TOML, written sorted by name so diffs are stable):

```toml
version = 1

[[package]]
name = "marmalade"
version = "2.1.0"
source = "git+https://github.com/acme/marmalade#<full commit>"
tag = "v2.1.0"
member = "pact/marmalade"
checksum = "blake2b256:<base64url>"
dependencies = ["kip", "util"]

[[package]]
name = "guards"
source = "chain+mainnet01"

[[package.module]]
name = "util.guards"
hash = "<hash>"
code = "blake2b256:<...>"
chains = [0, 2, 3]

[[network]]
name = "testnet04"
bind = { "marmalade-v2" = "n_4e47..." }
existing = { "util.guards" = "<hash>", "kip.poly-fungible-v3" = "<hash>" }
```

- `checksum` is one Blake2b-256 over the package's files: the sorted list
  of `path NUL blake2b(file)`, as Go's `h1:` directory hash does. The
  plan asked for a checksum per file; a tree hash gives the same
  guarantee with a short lock, and the cache keeps the per-file list to
  say which file changed.
- `[[network]]` records, per real target network (by network id; local
  networks are never recorded), the binding in force and the pinned hash
  of every module that must already exist there. The binding is read from
  here and from the manifest, never from a command-line flag, so
  emission, verification and deploy cannot disagree. Hashes of modules we
  deploy are not predicted: the deploy engine probes them on the target
  with `/local` of the real transaction and records them in its journal
  (`project-and-deploy.md` 2.4, 2.5), which is exact where a local replica
  of the target's state would not be (constants read data, dependencies
  carry Pact 4 hashes).
- `--locked` refuses any change to the lock (CI), and the lock is one
  per workspace root.
- The format leaves room for a registry later: `source` is a URL-like
  string with a scheme, so `registry+<index>` can be added.

Cache: `$PACT_HOME/cache` (default the platform cache directory):
`git/<blake2b(url)>` bare repositories, `src/<checksum>` checked-out trees
(read-only, content addressed by the lock's checksum, so two projects
share them), `chain/<network>/<module>/<hash>.pact`. `pact vendor` copies
trees into `vendor/<name>` and the lock then resolves from there.

Security:

- Nothing runs at resolution: manifests are data, no build scripts exist,
  `.repl` files are not executed, and the git client runs no hooks,
  filters, LFS or submodules.
- Every source is pinned by commit plus our tree checksum, or by module
  hash plus a code checksum, and checked against the lock before every use
  (load, check, deploy), not only at fetch.
- Package paths are confined to the package root: no `..`, no absolute
  paths, no symlink leaving the root.
- An on-chain source is trusted up to its pinned hash. Where the module
  was deployed under Pact 5, the hash is recomputed from the fetched code
  and its dependencies; a Pact 4 hash cannot be, and the lock says which.

## 5. Namespace and keyset binding

A binding, per target network, maps home namespaces to target
namespaces, plus the names declared in each bound namespace (keysets from
the manifests, modules and interfaces from the packages' files). It is a
parameter of lowering: `LowerEnv` gains `binding()`, default none.
Lowering applies it where it reads namespaces:

- the namespace token of a three-part name (`marmalade-v2.policy-manager.f`),
- a module reference in `use`, `implements` and `module{...}` types,
- a schema name in a type (`object{kip.token-policy-v2.token-info}`),
- a two-part name `kip.token-policy-v2`, only where resolution takes it as
  module-in-namespace (after `kip` failed as a module): this is why the
  binding is in the resolver and not a text pass, since only the resolver
  knows which reading a two-part name gets,
- a string literal equal to a bound home namespace (`(namespace 'util)`),
  or to `"<home>.<name>"` for a declared keyset or a module of the bound
  namespace (`ADMIN-KS`, `"marmalade-sale.dutch-auction"`),
- a keyset governance string `(module m "<home>.ks" ...)`.

Any other string literal that starts with `"<home>."` is an error at its
location: lowering cannot tell what it names, so the author must declare
it or change it. A name built at run time from data is not an error, as
the earlier plan had it: `(+ (read-msg 'ns) ".marmalade-contract-admin")`
is correct because the deployer fills `ns` with the bound namespace, and a
name built from literals is caught by the literal rule.

Every site the binding changed is recorded in `Lowered` as a byte range in
the source and its replacement token text. The REPL, the type checker, the
LSP and a local network use the bound lowering directly and never need
text. A real deploy needs text, so emission replaces exactly the recorded
ranges in the file and nothing else.

The guarantee: the emitted file is lowered again with no binding against
the same environment (same dependencies, same namespace, same data), and
each module's and interface's hash must equal the hash of the bound
lowering, or the deploy stops naming the first differing module. The
comparison is over the lowered IR's hash before constants are evaluated,
which spans and source text never enter; equal IR evaluates to equal
constants under the same data, so equal pre-evaluation hashes imply equal
deployed hashes. By construction every replaced token lowers to what the
binding produced at that site and every other token is untouched; the check
exists so that a site the binding handled without recording it fails
loudly instead of deploying a different module.

Governance is parameterised by the same means: keyset governance strings
and keyset constants rebind as declared keysets; capability governance
reaches its keyset through those constants or through data
(marmalade-ng); `AUTONOMOUS`-style governance needs nothing. A root
keyset such as `util-ns-admin` is not rebound. Pact 5 refuses to install
a module whose governance keyset does not exist, and under
`RequireKeysetNs` no transaction can create a root one, so a fresh network
can only have such a module if the network itself writes the keyset into
state: local networks do that for the prelude (section 8), and nothing
else does.

Rejected alternatives: text templating (m4, pact-toolbox's `{{var}}`) is
blind to syntax and unchecked; aliasing names at module lookup would leave
home names in the IR and hash the wrong module; a syntax rewrite before
lowering would need its own resolution of two-part names, a second
resolver.

Limits: `.repl` tests run at the home namespace, since their expected
error text embeds it (`ledger.repl:64`); local networks register home
namespaces, so this costs nothing locally. Object keys are data, never
rebound.

## 6. Dependency deploys and the boundary with `pact deploy`

For a target network, every package in the closure is either:

- existing: on-chain sources on their own network, and packages whose
  manifest lists `deployed.<network>`. Before any deploy, each module's
  hash on the target must equal the lock's; otherwise the deploy stops and
  asks for `pact update`. Never redeployed.
- deployed by us: everything else, under the network's binding. On a real
  network this requires an explicit binding of its home namespace to a
  namespace the deployer controls; with no binding and no `deployed`
  entry the deploy is refused ("marmalade is not on testnet04: bind
  marmalade-v2 to a namespace you own, or list where it is deployed").
  Binding is the consent to deploy someone else's code.

On a local network everything not in genesis is deployed, on-chain
sources included (from their fetched code). Their local hash is the Pact 5
hash, not mainnet's Pact 4 one, so a `(use m "hash")` pinned to a Pact 4
hash cannot be satisfied locally until snapshot networks exist (4 such
uses in pact-corpus).

Order: one sort, the project planner's (`project-and-deploy.md` 2.3),
over every file of the project and of the deployed packages together,
from `Lowered::deps`. The package graph contributes only package-level
edges and the refusal of package cycles; it does not order files itself.

Boundary: `kda-pact-packages` gives the planner, per network, the units of
every deployed package: package, file, emitted (bound) text, the rebound
sites, the data keys with their values, the keysets to define with their
roles, and the package's `deploy` entries; plus the existing modules with
their pinned hashes, which the planner checks with `describe-module` and
never sends. The planner owns ordering, diffing against the chain,
probes, plans, journals, signing, key material, gas and sending. The hash
check runs on the packages side before a unit is handed over, in a
lowering environment holding the closure.

## 7. Integrations

- Local network: `kda-pact-network` gains an install hook that takes
  already bound units (it does not depend on the package crate) and runs
  them in the first blocks after genesis, registering namespaces through
  `ns.write-registry` and `define-namespace` signed by the development
  namespace operator (genesis `ns-v2.yaml` sets `ns-operate-keyset` to
  `368820f8...`, the `sender00` key), defining declared keysets with
  development keys. Genesis payloads stay exact. The hook's shape is
  agreed with the dev/deploy agent.
- REPL: `ReplConfig` gains package roots by name; `load` resolves
  `@name/rest` in `host::resolve`, the one place paths are resolved, read
  through the `Files` trait. `pact test` installs the closure once and
  clones the database per file.
- Type checker and `pact check`: the check `Host` (`kda-pact-repl`
  `check.rs`) supplies package modules, lowered at their home namespace.
- LSP: the workspace (`kda-pact-lsp/src/workspace.rs`) adds locked package
  trees as read-only roots, so its module index and go-to-definition reach
  them; no diagnostics for package files.
- Codegen: reads the lock's per-network module names and hashes; the
  emitter is the codegen owner's.
- Playground: `pact vendor --bundle` writes sources and lock as one JSON
  file loaded into `Files::Memory`; the package crate stays out of the
  wasm build.

## 8. Forks, and `util` as a package

A repository without a manifest is forked; the fork adds only `pact.toml`
files (a workspace root and one per member) on top of an upstream commit
and records `upstream = { git, rev }`. A check confirms that every file
other than manifests is byte-identical to the upstream commit, so a fork
can never smuggle code changes; `pact update` reports upstream drift. The
marmalade fork has members `kip`, `marmalade` (namespace `marmalade-v2`,
depending on `kip` and `util`) and `marmalade-sale`; its drifted
`pact/util` and `pact/root` copies are not packages. marmalade-ng's fork
has `kip-ng` and `marmalade-ng`, the latter depending on on-chain
`free.util-*` modules.

`util` becomes a package in this repository (`packages/util`), with
`util.guards`, `util.guards1` and `util.fungible-util` byte-identical to
mainnet's stored code (`packages/README.md` has the provenance), depending
on a `kip` package (`packages/kip`) for `kip.account-protocols-v1`, and
listing `deployed.mainnet01` on the chains pact-corpus shows them on.
Local networks install both by default as the prelude
(`kda_pact_network::prelude`) in the first block after genesis, through the
same hook `[networks.local] packages` uses, with `util-ns-admin` written
into the genesis state holding the development operator's key so
`util.guards1` installs and can be upgraded locally. On real networks they
are always existing.

## 9. Reuse and what changes

Reused as is: lowering, name resolution and module hashes
(`kda-pact-ir`), the lossless syntax tree with token offsets
(`kda-pact-syntax`), `Files` and `host::resolve` (`kda-pact-repl`), the
check `Host`, the LSP workspace index, `NodeApi` and its `Pacer`
(`kda-chainweb-sync`), command building (`kda-pact-api`), Blake2b and
base64url (`kda-pact-crypto`), the exact development genesis and
`Network::send`/`local` (`kda-pact-network`).

Built so far: nothing; I stopped before the first edit.

Departures from `packages-and-genesis.md` section 3, for approval:

- One home namespace per package; multi-namespace repositories are
  workspaces.
- Collisions are per module name, not per package and namespace.
- Literals naming a bound namespace or a declared module also rebind, and
  undeclared `"<home>.x"` literals are errors; names built from data are
  allowed.
- A tree checksum per package in the lock rather than one per file.
- The lock pins only modules that must pre-exist on a network; hashes
  of modules we deploy come from the deploy engine's `/local` probe, as
  `project-and-deploy.md` decided, not from a local prediction.
- Package init steps reuse the project's `[[deploy]]` model.
- Deploying a dependency to a real network requires binding its namespace
  to one the deployer controls.

## 10. Phases and costs

1. Binding in `kda-pact-ir`: `LowerEnv::binding`, recorded sites,
   emission, the hash check; tests with marmalade-v2 under a non-home
   binding of `marmalade-v2`, `kip` and `util`, and `util.guards`. About
   600 lines, 1.5 days.
2. `kda-pact-packages` core over `kda-pact-project`'s types: path
   sources, tree checksum, cache, package graph, unit emission with the
   hash check, lock read and write. 2 days.
3. Git sources through `gix` (pure Rust, no hooks or submodules): the
   largest dependency in the workspace by crate count and a slower clean
   build; kept out of the wasm graph. 1 day plus the dependency review.
   Shelling out to `git` is cheaper and was ruled out by the plan.
4. On-chain sources: `describe-module` through `NodeApi`, tests on
   recorded answers. 1 day.
5. CLI `pact add/remove/update/vendor`, editing `pact.toml` without
   losing its formatting (`toml_edit`, owned with the project agent).
   1 day.
6. REPL `@name/` loads and `pact test` preloading. 1 day.
7. Check host, type checker and LSP roots. 1 day.
8. Local pre-install hook with the dev/deploy agent; marmalade installed
   on `pact dev` and its suite run. 1 day.
9. Fork fixtures, the `util` and `kip` packages, the fork check. 1 day.
    Creating real forks on GitHub is an outward action for the user.

About 10 days in all. Phase 1 needs nothing from the project agent;
phases 2 and 5 need `kda-pact-project`'s manifest and unit types.

## 11. Questions

1. Crate direction: `kda-pact-packages` depends on `kda-pact-project`
   (manifest and unit types), and the CLI composes them. The project agent
   needs to expose a unit type the planner accepts from packages.
2. Is `gix` acceptable as a dependency for git sources?
3. Where do the forks live (`kda-community` or your account), and do
   `util` and `kip` live in this repository under `packages/`?
4. Is the binding-as-consent rule for deploying dependencies to real
   networks what you want, or should dependencies be deployable to a real
   network at their home namespace when it is free?

## Decisions (user, 2026-11-27)

- kda-pact-packages depends on kda-pact-project for the manifest and the
  deploy-unit type; the CLI composes both.
- Git sources are fetched with gix (pure Rust), kept out of the wasm
  build.
- util and kip live in this repository under packages/, byte-identical
  to mainnet's code; forks of external repositories (marmalade and
  others) live under github.com/salamaashoush.
- Deploying a dependency to a real network requires binding its
  namespace to one the project controls.
