// The final Blake2s-256 compression of Chainweb work, on the GPU.
//
// The host compresses the work's leading blocks once (the midstate) and
// passes it with the final block's words, where the nonce goes in them,
// the message length and the target. Each invocation of `search` tries
// `nonce.z` consecutive nonces from the dispatch's base; the first that
// meets the target sets `found`. `digest` writes the digest of one nonce
// per invocation, for testing the kernel against the CPU's Blake2s.
//
// `ROUNDS` is replaced by the ten rounds of the compression, unrolled with
// the message schedule's indices as constants.

struct Params {
  // The chaining words after the leading blocks.
  mid: array<vec4<u32>, 2>,
  // The final block's sixteen words, the nonce's bytes zero.
  block: array<vec4<u32>, 4>,
  // The target's words, least significant first.
  bound: array<vec4<u32>, 2>,
  // The dispatch's first nonce (low, high word) and nonces per invocation.
  nonce: vec4<u32>,
  // The message length (low, high word), the word the nonce starts in and
  // the bit it starts at within that word.
  shape: vec4<u32>,
}

struct Found {
  flag: atomic<u32>,
  lo: u32,
  hi: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> found: Found;
@group(0) @binding(2) var<storage, read_write> digests: array<u32>;

override WORKGROUP: u32 = 256u;

const IV0: u32 = 0x6A09E667u;
const IV1: u32 = 0xBB67AE85u;
const IV2: u32 = 0x3C6EF372u;
const IV3: u32 = 0xA54FF53Au;
const IV4: u32 = 0x510E527Fu;
const IV5: u32 = 0x9B05688Cu;
const IV6: u32 = 0x1F83D9ABu;
const IV7: u32 = 0x5BE0CD19u;

fn rotr(x: u32, n: u32) -> u32 {
  return (x >> n) | (x << (32u - n));
}

// The digest's words of the work with `lo`, `hi` as its nonce.
fn compress(lo: u32, hi: u32) -> array<u32, 8> {
  var m: array<u32, 16>;
  for (var i = 0u; i < 16u; i++) {
    m[i] = params.block[i / 4u][i % 4u];
  }
  let w = params.shape.z;
  let s = params.shape.w;
  if (s == 0u) {
    m[w] = lo;
    m[w + 1u] = hi;
  } else {
    let low = (1u << s) - 1u;
    m[w] = (m[w] & low) | (lo << s);
    m[w + 1u] = (lo >> (32u - s)) | (hi << s);
    m[w + 2u] = (m[w + 2u] & ~low) | (hi >> (32u - s));
  }
  let m0 = m[0]; let m1 = m[1]; let m2 = m[2]; let m3 = m[3];
  let m4 = m[4]; let m5 = m[5]; let m6 = m[6]; let m7 = m[7];
  let m8 = m[8]; let m9 = m[9]; let m10 = m[10]; let m11 = m[11];
  let m12 = m[12]; let m13 = m[13]; let m14 = m[14]; let m15 = m[15];
  let h0 = params.mid[0].x; let h1 = params.mid[0].y; let h2 = params.mid[0].z; let h3 = params.mid[0].w;
  let h4 = params.mid[1].x; let h5 = params.mid[1].y; let h6 = params.mid[1].z; let h7 = params.mid[1].w;
  var v0 = h0; var v1 = h1; var v2 = h2; var v3 = h3;
  var v4 = h4; var v5 = h5; var v6 = h6; var v7 = h7;
  var v8 = IV0; var v9 = IV1; var v10 = IV2; var v11 = IV3;
  var v12 = IV4 ^ params.shape.x;
  var v13 = IV5 ^ params.shape.y;
  var v14 = ~IV6;
  var v15 = IV7;
ROUNDS
  return array<u32, 8>(
    h0 ^ v0 ^ v8, h1 ^ v1 ^ v9, h2 ^ v2 ^ v10, h3 ^ v3 ^ v11,
    h4 ^ v4 ^ v12, h5 ^ v5 ^ v13, h6 ^ v6 ^ v14, h7 ^ v7 ^ v15,
  );
}

// Whether the digest, a 256-bit little-endian number, is at most the
// target.
fn meets(d: array<u32, 8>) -> bool {
  for (var i = 7i; i >= 0i; i--) {
    let t = params.bound[u32(i) / 4u][u32(i) % 4u];
    if (d[i] != t) {
      return d[i] < t;
    }
  }
  return true;
}

// The nonce `offset` past the dispatch's base, as low and high words.
fn nonce_at(offset: u32) -> vec2<u32> {
  let lo = params.nonce.x + offset;
  return vec2<u32>(lo, params.nonce.y + select(0u, 1u, lo < offset));
}

fn invocation(gid: vec3<u32>, groups: vec3<u32>) -> u32 {
  return gid.x + gid.y * groups.x * WORKGROUP;
}

@compute @workgroup_size(WORKGROUP)
fn search(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
  let per = params.nonce.z;
  let first = invocation(gid, groups) * per;
  for (var k = 0u; k < per; k++) {
    let n = nonce_at(first + k);
    if (meets(compress(n.x, n.y))) {
      if (atomicExchange(&found.flag, 1u) == 0u) {
        found.lo = n.x;
        found.hi = n.y;
      }
      return;
    }
  }
}

@compute @workgroup_size(WORKGROUP)
fn digest(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
  let i = invocation(gid, groups);
  if (i * 8u >= arrayLength(&digests)) {
    return;
  }
  let n = nonce_at(i);
  let d = compress(n.x, n.y);
  for (var j = 0u; j < 8u; j++) {
    digests[i * 8u + j] = d[j];
  }
}
