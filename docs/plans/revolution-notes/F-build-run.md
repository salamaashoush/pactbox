# F. Obtaining and running chainweb-node evm/main bad4d1ae + kadena-reth on this Mac

Researched 2026-12-05. Target: kda-community/chainweb-node evm/main at
bad4d1ae6289243048d5707739f2f1e4416eddf9 ("Fix flags management in Pact service",
2026-11-18). Worktree: ~/Workspace/kadena-refs/chainweb-node-evm (read only).
Machine: Apple M5 Max, 18 cores, 48 GiB. colima VM is aarch64, 8 CPU, 16 GiB,
amd64 through Rosetta. No ghc/cabal/ghcup/nix on the host. Homebrew has gmp,
llvm, lz4, mpfr, openssl@3, pkgconf, zstd. It does not have gflags or snappy.

## Bottom line

- A prebuilt image of exactly bad4d1ae exists and anyone can pull it:
  `ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen`. Its OCI labels give
  revision bad4d1ae6289243048d5707739f2f1e4416eddf9, ghc-9.10.3, ubuntu-22.04 and
  opt level 2. It is amd64 only, about 134 MB compressed. Pin it by digest
  (details below).
- A prebuilt kadena-reth exists for both arm64 and amd64:
  `ghcr.io/kadena-io/kadena-reth:sha-efd0465` (equal to `:latest` and `:main`).
  evm/main's `evm-genesis` tool uses this image, and the sandbox's evm branch
  pins it.
- The kadena-evm-sandbox branch `evm/lars/update-development-version` (66b5383)
  has EVM genesis payload hashes that match evm/main bad4d1ae byte for byte
  (chains 20-24, verified below). Its payloadProviders config uses the
  `chain-<id>` schema that bad4d1ae parses. Use it with an override:
  `CHAINWEB_NODE_IMAGE=ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen`.
- Expected time to a running network: about 5-10 min, mostly pulls and node
  start. No build is needed.

## 1. CI on evm/main

Workflows on evm/main (`.github/workflows/`):

- applications.yml, "Build and publish application binaries".
  - Triggers: push to any branch except `gh-readonly-queue/**`, merge_group and
    workflow_dispatch (applications.yml:9-30). Every push to evm/* builds and
    publishes.
  - Build matrix for push events (applications.yml:161-189):
    - ghc 9.10.3 on ubuntu-22.04 and ubuntu-24.04, unfrozen
    - ghc 9.12.2 on ubuntu-24.04, unfrozen
    - ghc 9.12.2 on macos-latest (arm64), unfrozen
    - ghc 9.10.3, cabal 3.14, on ubuntu-22.04, frozen (`use-freeze-file: true`).
      This is the release configuration.
  - System deps:
    - ubuntu: `libgflags-dev liblz4-dev libzstd-dev libsnappy-dev libbz2-dev libmpfr-dev` (:270)
    - macOS: `brew install gflags llvm snappy` (:273)
  - Build cache: cabal-cache to S3 `community-kda-cabal-cache/packages/<os>`.
    This needs secrets, so forks cannot use it (:373-383).
  - Built: lib:chainweb, then exes b64, compact, ea, genconf, known-graphs,
    standalone-pruner, pact-diff, pact-replay, evm-genesis, tx-list and
    run-nodes, the tests, the bench, and finally chainweb-node (:384-414).
    It then runs `ea` and checks the genesis headers (:424-430).
  - Artifacts:
    - GitHub artifact `chainweb-applications.<frozen>.<ghc>.<os>`, holding a
      tarball `chainweb.<frozen>.<ghc>.<os>.<sha7>.tar.gz` (:433-474). The
      tarball contains chainweb-node, evm-genesis, pact-replay, compact, ea,
      genconf, all test binaries, the bench and the cabal project files.
      Retention is 90 days.
  - `publish` job (:718-737): uploads the tarball to
    `s3://community-kda-cabal-cache/chainweb-node/` with public-read.
    - The job has `needs: [config, build]` and no `always()`, so it is skipped
      when any matrix build fails or is cancelled.
    - Public URL pattern:
      `https://s3.us-east-1.amazonaws.com/community-kda-cabal-cache/chainweb-node/chainweb.<frozen>.<ghc>.<os>.<sha7>.tar.gz`.
    - The bucket cannot be listed (AccessDenied).
  - `docker-image` job (:742-875):
    - Runs with `always()` on a 2-entry matrix (ghc 9.10.3, ubuntu-22.04,
      frozen and unfrozen).
    - Writes a runtime Dockerfile from `ubuntu:22.04` plus runtime libs, copies
      in chainweb-node, b64 and compact, and sets ENTRYPOINT
      `/chainweb/chainweb-node`.
    - Pushes to `ghcr.io/kda-community/chainweb-node` with tags `sha-<sha7>`,
      `<branch with / replaced by ->` (e.g. `evm-main`), plus the `-frozen`
      suffix variants.
    - Single platform (amd64). It uses the runner's native buildx and sets no
      `platforms:`.
  - Test jobs on evm branches:
    - Run: remote-tests, rocksdb-library-tests, unit-tests.
    - Disabled with `if: false`: compaction, multi-node (comment: "100 chains
      probably overwhelms the runners", :536), benchmarks and
      blockhistory-migration.
- macos.yaml, "Build with MacOS".
  - Runs on every push. Matrix: ghc 9.12.2 on macos-latest (arm64, per
    cabal-cache path `.../cabal-cache/1.1.0.1/arm64`).
  - It never uploads artifacts.
  - It has failed on every evm/main push since at least 2026-11-02:
    - The cause is a stale target: `cabal build -j ... exe:calculate-release`
      (macos.yaml:148). That component does not exist on the evm branch.
    - Error from run 43737318269: `Error: [Cabal-7130] Internal error in target matching: could not make an unambiguous fully qualified target selector for 'exe:calculate-release'.`
    - It reached that point after building lib:chainweb, which shows that the
      native arm64 build of the library works.
- nix.yml, "Build and cache with Nix".
  - State: `disabled_manually` (`gh workflow list`). The last 100 runs are all
    `startup_failure` on other branches. It never ran for evm/*.
- release.yml: workflow_dispatch only.
  - Retags `ghcr.io/kda-community/chainweb-node:sha-<sha7>-frozen` to
    `.../ubuntu:<ver>` and `:latest` (release.yml:82,149-161).
  - Pulls the ubuntu tarball from the S3 URL pattern above (:181).
  - It does nothing for evm pushes.
- scratch-image.yaml: workflow_dispatch only. It is stale: alpine, ghc 8.8.4
  path, `larskuhtz/rocksdb-haskell` (:65-121). It is irrelevant.
- misc.yaml: FIXME check on CHANGELOG, runs on main and PRs only.
- Composite action `.github/actions/install-chainweb-from-artifacts/action.yml`:
  - apt installs libgflags2.2; on mac it runs `brew install gflags llvm snappy`.
  - Untars `chainweb.<frozen>.<ghc>.<os>.*.tar.gz` and adds `./chainweb` to
    PATH (:39-48).
  - The test jobs use it to reuse the build job's binaries.

Run history (`gh run list -R kda-community/chainweb-node --branch evm/main`):

- bad4d1ae, run 44391914584 (applications): conclusion "cancelled".
  - All 4 ubuntu builds succeeded:
    - ubuntu-22.04 frozen: 9m23s
    - ubuntu-22.04 9.10.3: 15m
    - ubuntu-24.04 9.10.3: 10m42s
    - ubuntu-24.04 9.12.2: 13m22s
  - Both docker-image jobs succeeded (20:46:49-20:48:25Z). All ubuntu
    unit, remote and rocksdb tests passed.
  - Only the macos-latest jobs were cancelled. Job 135367286688 annotation:
    `The job was not acquired by Runner of type hosted even after multiple attempts`
    plus `Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.`
    The run then hung until 2026-11-19T05:43Z.
  - Consequences:
    - `publish` was skipped, so there is no S3 tarball for bad4d1a. Probes of
      `chainweb.true.9.10.3.ubuntu-22.04.bad4d1a.tar.gz` and the false variant
      return 403.
    - The ghcr images were pushed.
    - The GitHub artifacts exist.
  - The macos.yaml run for the same push (44391914522, job 135111533765) was
    also never acquired. It shows as "failure".
- d3e98b39, run 43882549400: "failure".
  - All ubuntu jobs passed and the docker images were pushed.
  - The macOS build was cancelled (runner capacity). Then
    `RocksDB library tests (macos)` failed with
    `Unable to download artifact(s): Artifact not found for name: chainweb-applications.false.9.12.2.macos-latest`.
- d15c8a0b, run 43755383376: "failure". Build (9.12.2, ubuntu-24.04) failed in
  `cabal run ea`:
  `ea: Uncaught exception ... user error (Failure reading request yaml ... Error message: OtherParseException <<loop>>)`.
  It looks GHC-9.12-specific and transient; it did not recur at d3e98b39 or
  bad4d1ae. The macOS arm64 artifact of this commit does exist.
- 6c90f9a3, run 43737318261: full success including macOS.
  - macOS build took 38m28s with a warm cabal-cache: lib 8m, apps 15m, node 41s.
  - publish ran, so S3 has these tarballs (HTTP 200):
    - `chainweb.false.9.12.2.macos-latest.6c90f9a.tar.gz`
    - `chainweb.false.9.10.3.ubuntu-22.04.6c90f9a.tar.gz`
    - `chainweb.true.9.10.3.ubuntu-22.04.6c90f9a.tar.gz`
- 64336c76, run 43734610941: every build failed with
  `Error: [Cabal-7129] Unrecognised target ' '`. A malformed pact-replay entry
  in applications.yml was fixed by 6c90f9a3.
- e4941d9d, run 42868069583: frozen build failed at `cp: cannot stat 'cabal.project.freeze'`.
  The freeze file was missing and was added in e2aac2be/29e0e268.
- Ignore the `GHCup-00130 ... not installed` lines in the logs. They are
  harmless noise from haskell-actions/setup.

Typical durations, from job timings:

- Ubuntu build with warm S3 cabal-cache: 9-15 min.
  - Example, job 135367292576: deps 8 s (cached), lib:chainweb 4m34s,
    apps 1m23s, node 16s.
  - The cache syncs about 469 store packages.
- macOS arm64 GitHub runner, warm cache: 38 min.
- No cold-build timing is visible, because every run restores the S3 cache.

GitHub artifacts for evm/main bad4d1ae (all from run 44391914584; expire
2027-02-16):

- 14469627645 `chainweb-applications.true.9.10.3.ubuntu-22.04`, 627,740,764 B (frozen, release config)
- 14469138736 `chainweb-applications.false.9.10.3.ubuntu-22.04`, 625,921,473 B
- 14468173823 `chainweb-applications.false.9.10.3.ubuntu-24.04`, 629,009,417 B
- 14468639003 `chainweb-applications.false.9.12.2.ubuntu-24.04`, 613,969,808 B
- No macOS artifact for bad4d1ae.
- Download needs an authenticated gh:
  `gh run download 44391914584 -R kda-community/chainweb-node -n chainweb-applications.true.9.10.3.ubuntu-22.04`

Other evm/main artifacts:

- macOS arm64:
  - 14179002242: d15c8a0b, 705,713,151 B, expires 2027-02-13
  - 14171914031: 6c90f9a3, 705,004,440 B, also on public S3
  - 14023040763: 29e0e268
- d15c8a0b to bad4d1ae changes only `cwtools/pact-replay/PactReplay.hs` and
  `src/Chainweb/Pact/TransactionExec.hs` (+4/-8).
- But the TransactionExec change is semantic:
  - `applyCmd` used to build its flags from `FlagDisableRuntimeRTC`,
    `FlagEnforceKeyFormats` and the `guardDisablePact5x` flags.
  - It now uses `{FlagDisableHistoryInTransactionalMode, FlagRequireKeysetNs} ∪ flagsFor txCtx`.
- Older macOS artifacts are therefore not bad4d1ae, and should not be used to
  test differences in Pact execution.

evm/fix_fornumbers_spv_lookups artifacts:

- 5f90227d (run 44392109634, expires 2027-02-16):
  - true.9.10.3.ubuntu-22.04 (627,921,773 B)
  - false.9.10.3.ubuntu-22.04 (625,361,849 B)
  - false.9.10.3.ubuntu-24.04 (629,196,009 B)
  - false.9.12.2.ubuntu-24.04 (613,366,011 B)
- cdf5ef73 (run 43952236318) includes a macos-latest artifact (14299687116, 705,825,002 B).
- ghcr tags: `evm-fix_fornumbers_spv_lookups[-frozen]` and `sha-5f90227[-frozen]`.

Other evm branches (gh api branches):

- evm/base64, evm/compaction (be71cdd4, newest, 2026-11-27, with artifacts
  incl. macOS), evm/ghc_9_14, evm/lars/*, evm/ranges (ff81c045 = PR #52),
  evm-main-pact-replay, evm-merge.

## 2. Docker

Repo Dockerfile (chainweb-node-evm/Dockerfile):

- Multi-stage. Builder is `ubuntu:24.04`; args `UBUNTU_VERSION=24.04`,
  `GHC_VERSION=9.12.2` (:49-51).
- Installs GHC through ghcup, with BuildKit cache mounts for ~/.cabal and
  dist-newstyle (:137-201).
- Targets:
  - `chainweb-node`: node only (:361-377), with a HEALTHCHECK on :1848.
  - `chainweb-applications`: all tools incl. evm-genesis (:382-387).
  - `chainweb-node-tested`: the default. It runs the tests, and it references
    `chainweb-build-cwtool`, a stage that is not defined (:336,:394), so the
    default target is likely broken. Use `--target=chainweb-node`.
- Has arm64 branches (`llvm-12`, `libnuma`; :79-84, :129-134).
- `ENV LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu/` (:143) is an amd64 assumption
  but harmless.
- A `linux/arm64` build is supported in principle. CI never uses this
  Dockerfile: the CI image is generated inline in applications.yml.

Published images (anonymous ghcr token, then
`/v2/<org>/<name>/tags/list`; `gh api /orgs/.../packages` needs a
read:packages scope that was not tried):

- `ghcr.io/kda-community/chainweb-node` (241 tags).
  - evm-related tags: `evm-main`, `evm-main-frozen`, `sha-bad4d1a`,
    `sha-bad4d1a-frozen`, `sha-d3e98b3[-frozen]`, `sha-d15c8a0[-frozen]`,
    `sha-6c90f9a[-frozen]`, `evm-fix_fornumbers_spv_lookups[-frozen]`,
    `sha-5f90227[-frozen]`, `evm-compaction[-frozen]`.
  - `evm-main` = `sha-bad4d1a` = index `sha256:141050ffe1d4e292cf70abf927446a447b9d59484b6ddfc90bf0b27359d02478`.
  - `evm-main-frozen` = `sha-bad4d1a-frozen` = index `sha256:72af17c7c42c84ac0c5033a6fd49e62050f8fb2c305568f85db136121574168d`.
    - amd64 manifest `sha256:6b0e3b5e06f9df0b74410d423bca49a4035f844f4dd6ce994b89f5f222c06903`.
    - The other entry is an attestation (unknown/unknown).
    - Layers total 134,235,597 B. Created 2026-11-18T20:47:51Z.
    - Labels: `org.opencontainers.image.revision=bad4d1ae6289...`,
      `com.chainweb.docker.image.compiler=ghc-9.10.3`, `os=ubuntu-22.04`,
      `optimization=2`.
    - Entrypoint `/chainweb/chainweb-node`, workdir `/chainweb`.
    - Contains only chainweb-node, b64 and compact. It does not contain
      evm-genesis or the test binaries; those are in the GitHub artifact.
  - `evm-main` is a moving tag, so pin `sha-bad4d1a-frozen@sha256:72af17c7...`.
- `ghcr.io/kadena-io/chainweb-node`: 1000 tags, none with "evm". This is the
  dead LLC org.
- `ghcr.io/kadena-io/evm-chainweb-node`: tags latest, sandbox,
  sha-8e86759[-frozen], sha-9d88251-frozen, sha-2a260e2-frozen, sha-fd6ee8b.
  - `:sandbox` is amd64, created 2025-10-14, revision fd6ee8b2231d0273700d2a12cb744c0a4562942c (kadena-io evm-main).
  - fd6ee8b is an ancestor of bad4d1ae, 201 commits behind.
- `ghcr.io/kadena-io/evm-devnet-chainweb-node`: per-arch tags
  (`<sha>-linux-arm64` / `-linux-amd64`). Old, from the LLC era.
- `ghcr.io/kda-community/kadena-reth` and `ghcr.io/kda-community/evm-chainweb-node`
  do not exist (NAME_UNKNOWN).
- `ghcr.io/kadena-io/kadena-reth`: 64 tags, including latest, latest-arm64,
  main, sha-efd0465, reth-1.4.4, jose-reth-1.8.1, lars-update-reth-1.8.1,
  sha-eff370d.
  - `latest` = `main` = `sha-efd0465` = index `sha256:c905e645064b50f2d3c92275ba54a1d2a2823a4159cd3a18ec8ad392b9969b73`.
  - arm64: `sha256:9bf515410dd93a14aa72dd10ebf3649242d55af2647553f7b2dddcc9a92f5e52`, 59.1 MB.
  - amd64: `sha256:eb6da266924dac5dbba9304416e8933a492f6f8129efe3f8b48f80ee4f1798f0`, 60.5 MB.
  - Created 2025-10-02, revision efd0465996742b51337f173acfa1db8bfa939a9e.
  - Entrypoint `/app/kadena-reth`. Exposes 30303 tcp/udp, 8545, 8546, 9001.
- kadena-io/kadena-reth and kadena-io/kadena-evm-sandbox on GitHub are
  archived. The kda-community forks are identical apart from dependabot branches.

## 3. Nix

- flake.nix: haskell.nix via `kadena-io/hs-nix-infra@b20a031`.
  - Systems: x86_64/aarch64 for linux and darwin.
  - `nixConfig.extra-substituters = https://nixcache.chainweb.com https://cache.iog.io`
    (flake.nix:23-26).
  - Outputs `packages.default`, `recursive` and `check`.
- default.nix: default `compiler ? "ghc982"` (default.nix:16), and the filter
  excludes `cabal.project.freeze`.
  - The Nix build is GHC 9.8.2 and unfrozen. It does not match the CI release
    build (ghc 9.10.3 frozen), so it would not reproduce the image.
- Binary cache:
  - nix.yml (the only job that pushed to `s3://nixcache.chainweb.com`) is
    disabled_manually and never ran on evm/*.
  - `https://nixcache.chainweb.com/nix-cache-info` did not respond (curl
    failed within 10 s).
  - Expect no evm/main substitutes. A Nix build would be a cold haskell.nix
    build: hours, plus a Nix install. Not recommended.

## 4. Building from source

- `cabal.project`:
  - Packages: chainweb.cabal, node/, cwtools/ and libs/chainweb-storage.
  - Darwin aarch64 sets include and lib dirs to `/opt/homebrew/{include,lib}`
    and `/opt/homebrew/opt/openssl/...` (cabal.project:12-20).
  - pact flags `+cryptonite-ed25519 -build-tool`.
  - crypton `+support_pclmuldq`. This is an x86 flag, but crypton guards it by arch.
- Source-repository-packages, all public (HTTP 200):
  - kda-community/pact d6df7d4
  - kda-community/pact-5 72f4276
  - merkle-log 864f21c
  - pact-json 1d260bf
  - rocksdb-haskell cede9de
  - kadena-ethereum-bridge 96bff6b
  - wai-middleware-validation 65ea176
  - larskuhtz/hs-hashes 141ffcf
  - ixset-typed c234b19
  - base64-bytestring-kadena 9024704
  - pcapriotti/optparse-applicative 7861d08
- The CI build step sets a `SPECIAL_FIX_PAT` git insteadOf
  (applications.yml:230-234). Nothing in cabal.project needs it, since every
  repo listed is public.
- `cabal.project.freeze`:
  - index-state `hackage.haskell.org 2026-11-13T07:47:50Z`.
  - `any.base ==4.20.2.0`, so GHC 9.10.3.
  - 412 lines, about 470 store packages (cabal-cache "Syncing 469 packages").
- `chainweb.cabal`: version 3.2.1, tested-with GHC 9.10 and 9.8. CI also builds
  9.12.2 unfrozen.
- rocksdb is vendored in rocksdb-haskell-kadena (`cxx-sources`). System libs
  needed: snappy, gflags, bz2, lz4, zstd, z, gmp, plus mpfr and openssl for
  pact.
- macOS brew needs: `brew install gflags snappy`; lz4, zstd, mpfr, openssl@3
  and gmp are already installed. Also ghcup with ghc 9.10.3 (for the freeze)
  or 9.12.2 (unfrozen, as in CI), and cabal >= 3.14.
- Native arm64 macOS works in CI: the applications.yml macos-latest job
  succeeded at 6c90f9a3 and produced a 705 MB artifact. One caveat is the
  toolchain/SDK mismatch workaround in macos.yaml:80-100 (`ld: tapi error ...
  arm64e`). The host here runs macOS 27, which is exactly the SDK named there.
- Estimated cold build times (no CI cache is available to us; the S3 cabal
  cache needs AWS secrets):
  - Native arm64 cabal on M5 Max (18 cores, `cabal build -j chainweb-node:exe:chainweb-node exe:evm-genesis`):
    - deps (~470 pkgs, incl. pact-5, pact 4, crypton, servant, aeson stack): about 20-35 min
    - lib:chainweb: about 8-12 min
    - node + tools: about 3-5 min
    - Total about 35-50 min, plus about 5 min for the ghcup install.
    - The binary is native and fastest at runtime. It is also the only option
      that makes `chainweb-node` itself native.
  - Linux arm64 container in colima (8 CPU, 16 GiB, native aarch64), via
    `docker buildx build --platform linux/arm64 --target chainweb-node --build-arg GHC_VERSION=9.10.3 --build-arg UBUNTU_VERSION=22.04 .`:
    - About 50-80 min cold.
    - 16 GiB may be tight for pact-5 modules with -j8.
    - Gives a native-speed Linux arm64 image.
  - amd64 Docker under Rosetta: GHC under Rosetta is typically 2-4x slower.
    Estimate 2.5-4 h cold, with occasional Rosetta/GHC crashes. Not
    recommended, since the CI image already gives the same result.
- Recommendation: do not build. Use the CI image for the exact-commit
  differential baseline. Build natively only if a native Mac binary is needed
  (performance, debugging, or patched runs); in that case use ghc 9.10.3 with
  the freeze file to match the image's dependency set.

## 5. kadena-reth and the sandbox

kadena-reth (~/Workspace/vendor/kadena-reth, origin = kda-community fork; fetched):

- main efd0465 (2025-10-02, "Merge PR #11 jose/reth-1.8.1"). The repo has been
  idle since then; only dependabot branches have newer commits (2026-07-19).
- This is the version that pairs with evm/main:
  - cwtools/evm-genesis/Main.hs:115-136 runs
    `docker run ... -p 854x:854x ghcr.io/kadena-io/kadena-reth:latest node ... --http.port=<8545+cid>`
    to compute genesis headers from chain-spec files, and `:latest` = sha-efd0465.
  - The sandbox's evm branch pins `sha-efd0465`.
- Cargo.toml: edition 2024. Depends on kadena-io/reth fork rev
  415e044fdda16b8f983d4c6f32854cfcc24b9c39 (reth 1.8.1 line). 930 crates in
  Cargo.lock.
- Source layout: src/main.rs, custom_evm.rs, kadena_precompiles/ (x-chain SPV
  precompile, etc.).
- No rust-toolchain file; the Dockerfile uses rustup stable.
  - Local rustc 1.100.0 should build it with `cargo build --release --bin kadena-reth`.
  - Needs libclang for the mdbx bindgen (provided by Xcode CLT or brew llvm).
  - Estimate 10-20 min on the M5 Max.
  - Not needed, because the native arm64 image exists.
- Dockerfile: ubuntu:22.04, rustup stable,
  `cargo build --profile=$BUILD_PROFILE --features $FEATURES --bin kadena-reth`,
  runtime ENTRYPOINT `/app/kadena-reth`.
- CLI as the sandbox runs it (`kadena-evm-sandbox` devnet/compose.py:740-797 on the evm branch):
  ```
  /app/kadena-reth node --datadir=/root/ethereum --chain=/config/chain-spec.json
    --engine.always-process-payload-attributes-on-canonical-head
    --metrics=0.0.0.0:9001 --log.file.directory=/root/logs
    --addr=0.0.0.0 --port=<30303+cid>
    --authrpc.jwtsecret=/run/secrets/jwtsecret --authrpc.addr=0.0.0.0 --authrpc.port=8551
    --http --http.addr=0.0.0.0 --http.port=8545 --rpc.eth-proof-window=1024 --http.api=eth,net,web3,admin,debug,trace,txpool,rpc,reth,ots
    --ws --ws.addr=0.0.0.0 --ws.port=8546 --ws.api=...
    --disable-nat --nat=none --disable-dns-discovery --discovery.port=<30303+cid>
    --engine.persistence-threshold=0 --engine.memory-block-buffer-target=0
    --p2p-secret-key=/run/secrets/p2p-secret
  ```
  - There is one reth per EVM chain (20-24). Each has chainId 1789 + (cid - 20).
    This matches chainweb `EvmProvider (1789 - 20 + i)` in
    src/Chainweb/Version/EvmDevelopment.hs:199.
  - The JWT secret file holds the hex string
    `10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352`
    (compose.py:161). The same hex string goes into chainweb's
    `engineJwtSecret`.
- Chainweb wiring (compose.py:186-232):
  - The sandbox writes `payload-providers.yaml` with
    `chainweb.payloadProviders`.
  - Keys `chain-<cid>` for EVM chains:
    `{type: evm, engineUri: http://<node>-evm-<cid>:8551/, engineJwtSecret: <hex>, minerAddress: 0xd42d71cdc2A0a78fE7fBE7236c19925f62C442bA (mining node only)}`.
  - Keys `chain-<cid>` for Pact chains 0-19: `{type: pact, miner: {...}}`.
  - Key `default`: `{redeemAccount: <base64 of miner address>, redeemChain: 0}`.
  - Consensus config `devnet/config/consensus-config.yaml`: `chainwebVersion: evm-development`,
    serviceApi port 1848, p2p 1789.
  - Node entrypoint (compose.py:610-628):
    `/chainweb/chainweb-node +RTS -T -H400M -A64M -RTS --config-file=config/consensus.yaml --config-file=config/payload-providers.yaml --database-directory=/chainweb/db --disable-pow --cluster-id=<node>-consensus`.
    Add `--enable-mining-coordination` for mining. The bootnode uses the
    bundled p2p cert and key.
  - Chainweb service has `platform: linux/amd64`. reth services have no platform
    key, so they run native arm64.
  - Other images: `ghcr.io/kadena-io/chainweb-mining-client:latest`, the
    mining-trigger, nginx, `ghcr.io/kadena-io/evm-devnet-allocations:latest`,
    curl, oven/bun.
  - Run: `uv run python ./compose.py > docker-compose.yaml && docker compose up -d`
    (devnet/README.md:40), or through the `./network devnet up|down|pull|summary|chain-config` wrapper.
- Schema compatibility with bad4d1ae:
  - bad4d1ae parses exactly `default` + `chain-<n>` keys, with `type: pact|evm`
    and `null` meaning disable (src/Chainweb/Chainweb/Configuration.hs:180-240).
    EVM fields `engineUri`, `engineJwtSecret`, `minerAddress`
    (src/Chainweb/PayloadProvider/EVM.hs:197-212). The sandbox config matches.
  - PR #52 (`evm/ranges`, ff81c045, open, CryptoPascal31, 2026-11-01) replaces
    this with `ChainRangesMap` keys (`*`, `0-19`, ...). It removes most
    per-chain CLI options, keeping `--disable-chain-XX` and
    `--providers-config <json>`. Sandbox configs will not parse against #52.
    The sandbox matches bad4d1ae, not #52.
- Genesis compatibility:
  - Sandbox `origin/main` payloads.json has old EVM genesis hashes, e.g. chain
    20 `qYQdSfQq...`. These do not match bad4d1ae.
  - Branch `origin/evm/lars/update-development-version` (66b5383, 2025-10-15,
    "upgrade to evm-development version with create2 allocation") has
    chains 20-24 `ylbiSj9Q...`, `TgyW8yFz...`, `ZWV82vuX...`, `ba9y4Bty...` and
    `__mJBSF-...`. These are identical to bad4d1ae's EvmDevelopment.hs
    `_genesisBlockPayload`. Use this branch.
  - Its chain-spec-20.json: chainId 1789, timestamp 0x684c5d2a,
    gasLimit 0x1c9c380, 25 alloc entries, cancun/prague/shanghai times.
- What the sandbox expects of chainweb:
  - Branch default `ghcr.io/kadena-io/evm-chainweb-node:sandbox`
    (docker-compose.yaml) is kadena-io evm-main fd6ee8b, 2025-10-14, amd64.
  - fd6ee8b to bad4d1ae changes:
    - config: `backgroundJobsPoolSize` added, `cutFetchTimeout` 3.0 to 4.125 s.
    - EvmDevelopment.hs: `_versionForkNumber=1`, fork-vote fields and
      `_versionInitialGasModel` added.
    - No genesis-hash change.
  - The YAML schema is compatible, so `CHAINWEB_NODE_IMAGE` can be overridden.
- Gotcha: the committed `devnet/docker-compose.yaml` on that branch was only
  partly bumped. One service uses `kadena-reth:sha-efd0465`; nine
  (evm-21..24 + init) still use `sha-eff370d`.
  - Fix either way: set `RETH_IMAGE=ghcr.io/kadena-io/kadena-reth:sha-efd0465`,
    or regenerate with compose.py (its default is sha-efd0465, compose.py:37).
- Scale gotcha:
  - `evm-development` uses `d4k4ChainGraph`, which has 98 chains:
    0-19 Pact, 20-24 EVM, 25-97 Minimal (EvmDevelopment.hs:63,198-200).
  - The singleton and pair versions exist in source but are commented out of
    `knownVersions` (src/Chainweb/Version/Registry.hs:122-123), so they cannot
    be selected without a code change.
  - Under Rosetta, 98 chains with 20 Pact chains is the main runtime cost. CI
    disabled the multi-node tests for the same reason.

## 6. Community sources

- "Chainweb Revolution => End-Game for Kadena => Road to the future",
  KDA Community Edition on Medium, 2026-11-27.
  - URL: https://medium.com/@communitykadena/chainweb-revolution-end-game-for-kadena-road-to-the-future-24449c280591
  - Source: the RSS feed https://medium.com/feed/@communitykadena. It is not in
    the kda-community.github.io repo; that repo's news.json stops at 2026-10-16
    and it has no EVM mentions.
  - Problems it names with today's Chainweb: practical scalability (a node
    cannot run hundreds of congested chains), and old code mixing Pact 4 and
    Pact 5 without clean separation, which blocks Pact 5 features, first of all
    post-quantum signatures.
  - "Chainweb Revolution is a complete rewrite of Chainweb ... execution layer
    decoupled from the consensus layer. ... started during the LLC era for EVM
    inclusion. The community continued its development. Some test nodes are
    already running on Mainnet."
  - Architecture:
    - The consensus layer handles braiding and PoW over Cut and BlockHeader
      only; a payload is just a hash.
    - Independent per-chain executors ("Payload providers") are connected
      through the "ForkInfo Protocol".
    - Benefits: other executors than Pact (EVM first, others possible), and
      per-node choice of which chains to run while keeping global consensus,
      with all chains secured by shared PoW. The post also floats permissioned
      application-specific chains.
  - What's next:
    - The code is public on GitHub (the evm/* branches).
    - The team is testing it on Mainnet.
    - A "non-forking" version will be released soon for anyone to deploy.
    - The next hard fork, with post-quantum signatures, will use Chainweb Revolution.
  - No EVM testnet or EVM mainnet date is given. EVM is framed as an enabled
    possibility, not a commitment.
- kda-community.github.io history.html (§V "The renaissance · 2026"):
  - testnet06, Chainweb Community 3.2 (miner voting, storage 400 GB to
    under 50 GB), post-quantum research (SPHINCS+, `q:`/`x:` accounts), and
    the 3.2 transparency report.
  - No EVM mention.
- KIPs (~/Workspace/kadena-refs/KIPs, kda-community fork, pulled; master b0323c1):
  - No KIP on EVM, payload providers or Revolution, on master or on any remote
    branch.
  - kip-0007 and kip-0011 mention EVM only in passing.
  - kda-community/KIPs PRs: #1 KIP-0024 (merged), #2 KIP-0041 post-quantum
    SLH-DSA (open, impl kda-community/pact-5#4).
- Background (LLC era, 2025):
  - The Chainweb EVM testnet was announced at EthCC (2025). It ran 5 EVM
    chains (20-24); press talked of 20 EVM chains.
  - LLC roadmap summaries targeted mainnet for Q1 2026.
  - Sources: decrypt.co/313142, mpost.io/en/kadena-unveils-chainweb-evm-testnet-at-ethcc-main-stage/,
    coinmarketcap.com/cmc-ai/kadena/latest-updates.
  - The LLC repos (kadena-io/kadena-reth, kadena-evm-sandbox) are archived.
- `chainwebVersion` options on bad4d1ae that carry EVM: `evm-testnet`
  (EvmTestnet.hs) and `evm-development`. PR #52's title calls the work
  "EVM / Revolution Configuration".

## Recommended path (exact steps, nothing run)

1. Pull the images, about 200 MB total, 1-3 min:
   - `docker pull --platform linux/amd64 ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen@sha256:72af17c7c42c84ac0c5033a6fd49e62050f8fb2c305568f85db136121574168d`
   - `docker pull ghcr.io/kadena-io/kadena-reth:sha-efd0465` (resolves to native arm64)
2. Optional: download the CI tarball for evm-genesis, pact-replay and the test
   binaries (628 MB):
   `gh run download 44391914584 -R kda-community/chainweb-node -n chainweb-applications.true.9.10.3.ubuntu-22.04`.
   The binaries are ubuntu-22.04 amd64 and dynamically linked. Run them inside
   the existing `cw-runtime:22.04` image.
3. Sandbox:
   - In a separate worktree of ~/Workspace/vendor/kadena-evm-sandbox at
     `origin/evm/lars/update-development-version`, run
     `uv run python ./compose.py > docker-compose.yaml`.
   - Then start it with the env set:
     `CHAINWEB_NODE_IMAGE=ghcr.io/kda-community/chainweb-node:sha-bad4d1a-frozen RETH_IMAGE=ghcr.io/kadena-io/kadena-reth:sha-efd0465 docker compose up -d`.
   - Check the result with `./network devnet chain-config` and `summary`.
4. Expected first-start time is a few minutes. Startup is dominated by chainweb
   initialising 98 chains under Rosetta.
5. Open questions to verify when running:
   - Rosetta CPU load with 20 Pact chains.
   - Whether the mining-client and allocations images still pull: they are
     kadena-io `:latest` and the org is archived.
   - Whether `--disable-pow` plus mining coordination behaves the same as in
     the LLC sandbox.
6. Only if native or patched binaries are needed:
   - `brew install gflags snappy`, then ghcup with ghc 9.10.3 and cabal 3.14+.
   - In a copy of the evm worktree (not the read-only one), run
     `cabal build -j chainweb-node:exe:chainweb-node exe:evm-genesis`.
   - About 35-50 min cold on the M5 Max.
