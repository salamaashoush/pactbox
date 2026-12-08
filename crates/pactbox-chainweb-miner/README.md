# pactbox-chainweb-miner

A mining client for Chainweb nodes, behaving as chainweb-mining-client 0.8
(kda-community) does: the same flags, configuration file keys, mining loop,
update-stream preemption, Stratum protocol and test workers, plus CPU and
GPU proof of work that use all of the machine.

```
pactbox-chainweb-miner --node localhost:1848 --public-key <hex> --worker cpu
pactbox-chainweb-miner --worker gpu --gpu-device 0
pactbox-chainweb-miner --worker cpu+gpu --threads 8
pactbox-chainweb-miner --worker stratum --stratum-port 1917 --stratum-difficulty block
pactbox-chainweb-miner --worker on-demand --on-demand-port 1917   # POST /make-blocks {"0": 1}
pactbox-chainweb-miner --print-config --config-file miner.yaml
```

Workers: `cpu`, `gpu`, `cpu+gpu`, `stratum`, `external`, `on-demand`,
`constant-delay`, `simulation`. `--thread-count` (`-c`) is the number of
mining loops, each on its own work, as in the Haskell client; `--threads`
is the CPU worker's hashing threads, shared among them (default: one per
core); `--gpu-device` picks GPUs by the number the miner logs at start
(default: all, each searching its own part of the nonce space).

## Proof of work

Work is a header's bytes without its hash (286 bytes on the 20-chain
graph), the nonce its last eight bytes at offset 278 and the creation time
eight bytes at offset 8, both little endian. Its Blake2s-256 hash, read as
a 256-bit little-endian number, must be at most the target. The nonce sits
in the final 30-byte Blake2s block, so the four leading blocks are
compressed once per creation time (the midstate) and each nonce costs one
compression. Blake2s, its midstate and its multi-lane final block live in
`pactbox-crypto` (`Blake2sMidstate::finish_lanes`, run on the widest
vector unit the processor has, picked at run time). The GPU kernel
(`src/worker/gpu/blake2s.wgsl`, run through wgpu on Metal, Vulkan or
DX12) continues from the same midstate, passed in a uniform buffer; each
invocation tries a run of nonces and the first solution is claimed with an
atomic. Workgroup size and nonces per invocation are tuned per adapter at
start, and the dispatch size continuously, to about 40 ms a dispatch.
Its tests check the kernel's digests against `pactbox_crypto::blake2s_256`
on random work of several lengths and nonce alignments.

## Hash rates

Apple M5 Max, 18 cores, macOS (`cargo run --release --example hashrate`,
`cargo bench --bench search`):

| | MH/s |
|---|---:|
| CPU, 1 thread, Blake2s of the whole work per nonce | 2.6 |
| CPU, 1 thread, midstate, one nonce at a time | 11.3 |
| CPU, 1 thread, midstate, 16 NEON lanes | 25.4 |
| CPU, 18 threads, midstate, lanes | 335 |
| GPU, Apple M5 Max (Metal; workgroup 128, 32 nonces an invocation) | 4,900 |

Compared, on one thread:

- The earlier Rust port (`chainweb-mining-client-rust`, which does not
  build on aarch64 without patching its `is_aarch64_feature_detected!`
  call): 367 ns per Blake2s of the whole work (2.7 MH/s), and its mining
  loop, which hashes each nonce twice, 1.39 MH/s. Its "SIMD" path hashes
  one message at a time and its own SIMD benchmark does not compile.
- chainweb-mining-client 0.8's CPU worker (Linux x86-64 binary, under
  Rosetta in Docker): 0.92 MH/s a thread, measured from its own log over a
  minute of mining. This miner's Linux x86-64 build under the same
  emulation: 1.31 MH/s for the whole work per nonce, 6.1 MH/s from the
  midstate. Emulated AVX2 gains nothing over the midstate alone; the
  vector lanes have not been measured on x86-64 hardware.

## Compatibility with chainweb-mining-client 0.8

Checked against the Haskell binary in Docker: the same Stratum session
(authorize, subscribe, target, notifications, an accepted share, a stale
share, a refused nonce, an unknown request) gives the same messages byte
for byte but for job ids; the on-demand server answers the same statuses,
bodies and content types. Against each other's nodes, this miner mined
chainweb-node 3.2.1's development network and the Haskell client mined
`pactbox-chainweb-node`'s, with no refusals.

What the Haskell client has and this one does not: the `period` Stratum
difficulty, which 0.8 defines but cannot be configured; `--info`,
`--long-info` and `--license`. What this one adds: the GPU and `cpu+gpu`
workers, `--threads`, `--gpu-device`, and requests paced by what the node
says of its rate (`pactbox-chainweb-sync`'s `Pacer`).
