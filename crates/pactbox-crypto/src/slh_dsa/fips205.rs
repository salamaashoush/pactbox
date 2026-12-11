//! FIPS 205's internal algorithms for one security category (`N` bytes per
//! hash): `slh_keygen_internal`, `slh_sign_internal` and
//! `slh_verify_internal`.
//!
//! The results are FIPS 205's to the byte; the work is arranged for speed.
//! Hashes run four at a time ([`Hashes::f4`], [`Hashes::h4`],
//! [`Hashes::t4`]): the chains of a WOTS+ key, the leaves of a tree, the
//! nodes of one tree level. Signing builds each tree it needs whole once
//! (every FORS tree, and the XMSS tree of each hypertree layer, which do
//! not depend on one another) and reads authentication paths and roots off
//! it, spread over `threads`.

use std::sync::Mutex;

use super::hash::{
  Adrs, FORS_PRF, FORS_ROOTS, FORS_TREE, Hashes, SecretScratch, TREE, WOTS_HASH, WOTS_PK, WOTS_PRF, Words, from_words,
  to_words,
};
use super::sha2::{LANES, Sha2};

/// FIPS 205's table 2 for the SHA2 `s` sets, by `n`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shape {
  pub(super) h: u32,
  pub(super) d: u32,
  pub(super) hp: u32,
  pub(super) a: u32,
  pub(super) k: u32,
  pub(super) m: usize,
}

pub(super) const fn shape(n: usize) -> Shape {
  match n {
    16 => Shape {
      h: 63,
      d: 7,
      hp: 9,
      a: 12,
      k: 14,
      m: 30,
    },
    24 => Shape {
      h: 63,
      d: 7,
      hp: 9,
      a: 14,
      k: 17,
      m: 39,
    },
    _ => Shape {
      h: 64,
      d: 8,
      hp: 8,
      a: 14,
      k: 22,
      m: 47,
    },
  }
}

/// WOTS+ chains per key: `2n` message digits and three checksum digits.
pub(super) const fn wots_len(n: usize) -> usize {
  2 * n + 3
}

pub(super) const fn signature_len(n: usize) -> usize {
  let s = shape(n);
  n * (1 + (s.k * (1 + s.a)) as usize + s.h as usize + s.d as usize * wots_len(n))
}

const LEN_MAX: usize = wots_len(32);
const W: u8 = 16;

/// The base-16 digits WOTS+ signs: the message's nibbles, then the
/// checksum's.
fn wots_digits<const N: usize>(msg: &[u8; N]) -> [u8; LEN_MAX] {
  let mut d = [0u8; LEN_MAX];
  let mut csum: u32 = 0;
  for (i, b) in msg.iter().enumerate() {
    d[2 * i] = b >> 4;
    d[2 * i + 1] = b & 0x0f;
    csum += u32::from(W - 1 - (b >> 4)) + u32::from(W - 1 - (b & 0x0f));
  }
  let c = (csum << 4).to_be_bytes();
  d[2 * N] = c[2] >> 4;
  d[2 * N + 1] = c[2] & 0x0f;
  d[2 * N + 2] = c[3] >> 4;
  d
}

/// One WOTS+ chain to advance: `value` hashed with hash addresses `from`
/// up to `to`.
#[derive(Clone, Copy, Default)]
struct Chain {
  adrs: Adrs,
  value: Words,
  from: u8,
  to: u8,
}

/// Advances every chain, four at a time; a lane whose chain ends takes the
/// next one, so chains of different lengths share the lanes. Once no chain
/// is left to take, the last ones finish one at a time.
fn run_chains<const N: usize>(hs: &Hashes<N>, scratch: &mut SecretScratch, jobs: &mut [Chain]) {
  const IDLE: usize = usize::MAX;
  let mut lanes = [IDLE; LANES];
  let mut next = 0;
  loop {
    for lane in &mut lanes {
      if *lane == IDLE {
        while next < jobs.len() && jobs[next].from >= jobs[next].to {
          next += 1;
        }
        if next < jobs.len() {
          *lane = next;
          next += 1;
        }
      }
    }
    if lanes.contains(&IDLE) {
      for &j in lanes.iter().filter(|&&j| j != IDLE) {
        let job = &mut jobs[j];
        while job.from < job.to {
          job.adrs.set_word3(u32::from(job.from));
          hs.f1_words(scratch, &job.adrs, &job.value);
          job.value = scratch.states[0];
          job.from += 1;
        }
      }
      return;
    }
    let adrs = lanes.map(|j| {
      let mut a = jobs[j].adrs;
      a.set_word3(u32::from(jobs[j].from));
      a
    });
    hs.f4_words(scratch, &adrs, |l| jobs[lanes[l]].value);
    for (lane, v) in lanes.iter_mut().zip(&scratch.states) {
      let job = &mut jobs[*lane];
      job.value = *v;
      job.from += 1;
      if job.from >= job.to {
        *lane = IDLE;
      }
    }
  }
}

/// `PRF(PK.seed, SK.seed, adrs)` for each chain's address, four at a
/// time, as the chain's starting value.
fn prf_chains<const N: usize>(hs: &Hashes<N>, scratch: &mut SecretScratch, adrs: &[Adrs], jobs: &mut [Chain]) {
  let (groups, rest) = adrs.as_chunks::<LANES>();
  let (outs, out_rest) = jobs.as_chunks_mut::<LANES>();
  for (a, o) in groups.iter().zip(outs) {
    hs.prf4(scratch, a);
    for (job, v) in o.iter_mut().zip(&scratch.states) {
      job.value = *v;
    }
  }
  for (a, o) in rest.iter().zip(out_rest) {
    hs.prf1(scratch, a);
    o.value = scratch.states[0];
  }
}

/// The WOTS+ public keys (`wots_pkGen`) of consecutive key pairs `first..`
/// of the XMSS tree at `base`, one per slot of `out`.
fn wots_leaves<const N: usize>(hs: &Hashes<N>, sk_seed: &[u8; N], base: Adrs, first: u32, out: &mut [[u8; N]]) {
  let len = wots_len(N);
  let mut scratch = SecretScratch::with_seed(sk_seed);
  let mut jobs = [Chain::default(); LANES * LEN_MAX];
  let mut sk_adrs = [Adrs::default(); LANES * LEN_MAX];
  for (group, outs) in out.chunks_mut(LANES).enumerate() {
    let leaf0 = first + u32::try_from(group * LANES).unwrap_or(u32::MAX);
    let count = outs.len() * len;
    for (q, leaf) in (leaf0..).take(outs.len()).enumerate() {
      for i in 0..len {
        let chain = u32::try_from(i).unwrap_or(u32::MAX);
        let mut s = base.typed(WOTS_PRF);
        s.set_key_pair(leaf);
        s.set_word2(chain);
        sk_adrs[q * len + i] = s;
        let mut c = base.typed(WOTS_HASH);
        c.set_key_pair(leaf);
        c.set_word2(chain);
        jobs[q * len + i] = Chain {
          adrs: c,
          value: Words::default(),
          from: 0,
          to: W - 1,
        };
      }
    }
    prf_chains(hs, &mut scratch, &sk_adrs[..count], &mut jobs[..count]);
    run_chains(hs, &mut scratch, &mut jobs[..count]);
    let tips: [[u8; N]; LANES * LEN_MAX] = core::array::from_fn(|i| from_words(&jobs[i].value));
    let pk_adrs = |q: usize| {
      let mut a = base.typed(WOTS_PK);
      a.set_key_pair(leaf0 + u32::try_from(q).unwrap_or(u32::MAX));
      a
    };
    if outs.len() == LANES {
      let adrs = core::array::from_fn(pk_adrs);
      let values = core::array::from_fn(|q| &tips[q * len..(q + 1) * len]);
      outs.copy_from_slice(&hs.t4(&adrs, values));
    } else {
      for (q, o) in outs.iter_mut().enumerate() {
        *o = hs.t(&pk_adrs(q), &tips[q * len..(q + 1) * len]);
      }
    }
  }
}

/// Every level of a Merkle tree over `leaves`, leaves first, each node
/// hashed with the address `node(height, index)` gives it.
fn merkle<const N: usize>(hs: &Hashes<N>, leaves: Vec<[u8; N]>, node: impl Fn(u32, u32) -> Adrs) -> Vec<Vec<[u8; N]>> {
  let mut levels = vec![leaves];
  let mut z = 0;
  while levels[levels.len() - 1].len() > 1 {
    z += 1;
    let below = &levels[levels.len() - 1];
    let mut level = vec![[0u8; N]; below.len() / 2];
    let pairs = below.as_chunks::<2>().0;
    let (groups, rest) = level.as_chunks_mut::<LANES>();
    for (g, out) in groups.iter_mut().enumerate() {
      let at = |l: usize| g * LANES + l;
      let adrs = core::array::from_fn(|l| node(z, u32::try_from(at(l)).unwrap_or(u32::MAX)));
      let left = core::array::from_fn(|l| pairs[at(l)][0]);
      let right = core::array::from_fn(|l| pairs[at(l)][1]);
      *out = hs.h4(&adrs, &left, &right);
    }
    let done = groups.len() * LANES;
    for (i, out) in rest.iter_mut().enumerate() {
      let at = done + i;
      *out = hs.h(
        &node(z, u32::try_from(at).unwrap_or(u32::MAX)),
        &pairs[at][0],
        &pairs[at][1],
      );
    }
    levels.push(level);
  }
  levels
}

fn auth_path<const N: usize>(levels: &[Vec<[u8; N]>], index: u32) -> Vec<[u8; N]> {
  levels[..levels.len() - 1]
    .iter()
    .enumerate()
    .map(|(j, level)| level[((index >> j) ^ 1) as usize])
    .collect()
}

/// The keys and options one signature is made with.
pub(super) struct SecretKey<'a, const N: usize> {
  pub(super) sk_seed: &'a [u8; N],
  pub(super) sk_prf: &'a [u8; N],
  pub(super) pk_seed: &'a [u8; N],
  pub(super) pk_root: &'a [u8; N],
}

/// `slh_keygen_internal`'s `PK.root`: the root of the top layer's tree.
pub(super) fn pk_root<const N: usize>(sha: Sha2, sk_seed: &[u8; N], pk_seed: &[u8; N], threads: usize) -> [u8; N] {
  let hs = Hashes::new(sha, pk_seed);
  let s = shape(N);
  let base = Adrs::new(s.d - 1, 0);
  let leaves = xmss_leaves(&hs, sk_seed, base, s.hp, threads);
  let levels = merkle(&hs, leaves, |z, i| xmss_node_adrs(base, z, i));
  levels[levels.len() - 1][0]
}

fn xmss_node_adrs(base: Adrs, z: u32, i: u32) -> Adrs {
  let mut a = base.typed(TREE);
  a.set_word2(z);
  a.set_word3(i);
  a
}

/// Leaves are computed in chunks of this many, the unit of work a thread
/// takes.
const LEAF_CHUNK: usize = 16;

fn xmss_leaves<const N: usize>(hs: &Hashes<N>, sk_seed: &[u8; N], base: Adrs, hp: u32, threads: usize) -> Vec<[u8; N]> {
  let mut leaves = vec![[0u8; N]; 1 << hp];
  let work: Vec<(u32, &mut [[u8; N]])> = leaves
    .chunks_mut(LEAF_CHUNK)
    .enumerate()
    .map(|(c, out)| (u32::try_from(c * LEAF_CHUNK).unwrap_or(u32::MAX), out))
    .collect();
  parallel(threads, work, |(first, out)| wots_leaves(hs, sk_seed, base, first, out));
  leaves
}

/// Runs `f` on every item, on up to `threads` threads; a WebAssembly build
/// runs them in turn.
fn parallel<T: Send>(threads: usize, items: Vec<T>, f: impl Fn(T) + Sync) {
  let threads = if cfg!(target_family = "wasm") { 1 } else { threads };
  if threads < 2 || items.len() < 2 {
    for item in items {
      f(item);
    }
    return;
  }
  let helpers = threads.min(items.len()) - 1;
  let queue = Mutex::new(items.into_iter());
  let next = || queue.lock().ok().and_then(|mut q| q.next());
  std::thread::scope(|scope| {
    for _ in 0..helpers {
      scope.spawn(|| {
        while let Some(item) = next() {
          f(item);
        }
      });
    }
    while let Some(item) = next() {
      f(item);
    }
  });
}

/// The message digest's parts: FORS's `md`, the hypertree's tree and leaf.
fn split_digest<const N: usize>(digest: &[u8]) -> (&[u8], u64, u32) {
  let s = shape(N);
  let md_len = (s.k * s.a).div_ceil(8) as usize;
  let tree_len = (s.h - s.hp).div_ceil(8) as usize;
  let leaf_len = s.hp.div_ceil(8) as usize;
  let md = &digest[..md_len];
  let tree = digest[md_len..md_len + tree_len]
    .iter()
    .fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
  let leaf = digest[md_len + tree_len..md_len + tree_len + leaf_len]
    .iter()
    .fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
  let tree_bits = s.h - s.hp;
  let tree = if tree_bits >= 64 {
    tree
  } else {
    tree & ((1u64 << tree_bits) - 1)
  };
  (md, tree, leaf & ((1u32 << s.hp) - 1))
}

/// `base_2b(md, a, k)`: the leaf each FORS tree reveals.
fn fors_indices<const N: usize>(md: &[u8]) -> Vec<u32> {
  let s = shape(N);
  let mut out = Vec::with_capacity(s.k as usize);
  let (mut total, mut bits, mut at) = (0u64, 0u32, 0usize);
  for _ in 0..s.k {
    while bits < s.a {
      total = (total << 8) | u64::from(md[at]);
      at += 1;
      bits += 8;
    }
    bits -= s.a;
    out.push(u32::try_from((total >> bits) & ((1 << s.a) - 1)).unwrap_or(0));
  }
  out
}

/// One FORS tree's part of a signature, and its root.
struct ForsTree<const N: usize> {
  sk: [u8; N],
  auth: Vec<[u8; N]>,
  root: [u8; N],
}

/// One FORS tree, its secret leaves hashed four at a time straight into
/// their public leaves; only the revealed one is kept.
fn fors_tree<const N: usize>(hs: &Hashes<N>, sk_seed: &[u8; N], adrs: Adrs, tree: u32, index: u32) -> ForsTree<N> {
  let a = shape(N).a;
  let width = 1u32 << a;
  let first = tree * width;
  let mut scratch = SecretScratch::with_seed(sk_seed);
  let mut sk = [0u8; N];
  let mut leaves = vec![[0u8; N]; width as usize];
  let (groups, _) = leaves.as_chunks_mut::<LANES>();
  for (g, out) in groups.iter_mut().enumerate() {
    let at = |l: usize| first + u32::try_from(g * LANES + l).unwrap_or(u32::MAX);
    let sk_adrs = core::array::from_fn(|l| {
      let mut s = adrs.typed(FORS_PRF);
      s.set_key_pair(adrs.key_pair());
      s.set_word3(at(l));
      s
    });
    hs.prf4(&mut scratch, &sk_adrs);
    if index as usize / LANES == g {
      sk = from_words(&scratch.states[index as usize % LANES]);
    }
    let leaf_adrs = core::array::from_fn(|l| {
      let mut x = adrs;
      x.set_word2(0);
      x.set_word3(at(l));
      x
    });
    hs.f4_states(&mut scratch, &leaf_adrs);
    *out = core::array::from_fn(|l| from_words(&scratch.states[l]));
  }
  let levels = merkle(hs, leaves, |z, j| {
    let mut n = adrs;
    n.set_word2(z);
    n.set_word3((tree << (a - z)) + j);
    n
  });
  ForsTree {
    sk,
    auth: auth_path(&levels, index),
    root: levels[levels.len() - 1][0],
  }
}

/// The work a signature splits into for threads.
enum Work<'a, const N: usize> {
  Fors {
    tree: u32,
    index: u32,
    out: &'a mut Option<ForsTree<N>>,
  },
  Leaves {
    base: Adrs,
    first: u32,
    out: &'a mut [[u8; N]],
  },
}

/// `slh_sign_internal(M, SK, addrnd)`, `M` given in parts.
pub(super) fn sign<const N: usize>(
  sha: Sha2,
  key: &SecretKey<'_, N>,
  msg: &[&[u8]],
  opt_rand: &[u8; N],
  threads: usize,
) -> Vec<u8> {
  let s = shape(N);
  let hs = Hashes::new(sha, key.pk_seed);
  let r = hs.prf_msg(key.sk_prf, opt_rand, msg);
  let mut digest = [0u8; 64];
  hs.h_msg(&r, key.pk_root, msg, &mut digest[..s.m]);
  let (md, idx_tree, idx_leaf) = split_digest::<N>(&digest[..s.m]);
  let indices = fors_indices::<N>(md);

  let mut fors_adrs = Adrs::new(0, idx_tree).typed(FORS_TREE);
  fors_adrs.set_key_pair(idx_leaf);

  // The tree and leaf each hypertree layer signs with.
  let mut layers = Vec::with_capacity(s.d as usize);
  let (mut tree, mut leaf) = (idx_tree, idx_leaf);
  for j in 0..s.d {
    layers.push((Adrs::new(j, tree), leaf));
    leaf = u32::try_from(tree & ((1 << s.hp) - 1)).unwrap_or(0);
    tree >>= s.hp;
  }

  let mut fors: Vec<Option<ForsTree<N>>> = (0..s.k).map(|_| None).collect();
  let mut leaves: Vec<Vec<[u8; N]>> = (0..s.d).map(|_| vec![[0u8; N]; 1 << s.hp]).collect();
  let mut work: Vec<Work<'_, N>> = Vec::new();
  for (tree, out) in fors.iter_mut().enumerate() {
    let tree = u32::try_from(tree).unwrap_or(u32::MAX);
    work.push(Work::Fors {
      tree,
      index: indices[tree as usize],
      out,
    });
  }
  for ((base, _), layer) in layers.iter().zip(&mut leaves) {
    for (c, out) in layer.chunks_mut(LEAF_CHUNK).enumerate() {
      work.push(Work::Leaves {
        base: *base,
        first: u32::try_from(c * LEAF_CHUNK).unwrap_or(u32::MAX),
        out,
      });
    }
  }
  parallel(threads, work, |w| match w {
    Work::Fors { tree, index, out } => *out = Some(fors_tree(&hs, key.sk_seed, fors_adrs, tree, index)),
    Work::Leaves { base, first, out } => wots_leaves(&hs, key.sk_seed, base, first, out),
  });

  let mut sig = Vec::with_capacity(signature_len(N));
  sig.extend_from_slice(&r);
  let mut roots = Vec::with_capacity(s.k as usize);
  for t in fors.into_iter().flatten() {
    sig.extend_from_slice(&t.sk);
    for node in &t.auth {
      sig.extend_from_slice(node);
    }
    roots.push(t.root);
  }
  let mut pk_adrs = fors_adrs.typed(FORS_ROOTS);
  pk_adrs.set_key_pair(idx_leaf);
  let mut signed = hs.t(&pk_adrs, &roots);

  for ((base, leaf), layer) in layers.into_iter().zip(leaves) {
    let levels = merkle(&hs, layer, |z, i| xmss_node_adrs(base, z, i));
    wots_sign(&hs, key.sk_seed, base, leaf, &signed, &mut sig);
    for node in auth_path(&levels, leaf) {
      sig.extend_from_slice(&node);
    }
    signed = levels[levels.len() - 1][0];
  }
  sig
}

/// `wots_sign(M, SK.seed, PK.seed, ADRS)` for key pair `leaf` of the tree
/// at `base`, appended to `out`.
fn wots_sign<const N: usize>(
  hs: &Hashes<N>,
  sk_seed: &[u8; N],
  base: Adrs,
  leaf: u32,
  msg: &[u8; N],
  out: &mut Vec<u8>,
) {
  let len = wots_len(N);
  let digits = wots_digits(msg);
  let mut scratch = SecretScratch::with_seed(sk_seed);
  let mut sk_adrs = [Adrs::default(); LEN_MAX];
  let mut jobs = [Chain::default(); LEN_MAX];
  for i in 0..len {
    let chain = u32::try_from(i).unwrap_or(u32::MAX);
    let mut s = base.typed(WOTS_PRF);
    s.set_key_pair(leaf);
    s.set_word2(chain);
    sk_adrs[i] = s;
    let mut c = base.typed(WOTS_HASH);
    c.set_key_pair(leaf);
    c.set_word2(chain);
    jobs[i] = Chain {
      adrs: c,
      value: Words::default(),
      from: 0,
      to: digits[i],
    };
  }
  prf_chains(hs, &mut scratch, &sk_adrs[..len], &mut jobs[..len]);
  run_chains(hs, &mut scratch, &mut jobs[..len]);
  for job in &jobs[..len] {
    out.extend_from_slice(&from_words::<N>(&job.value));
  }
}

fn chunk<const N: usize>(bytes: &[u8]) -> [u8; N] {
  core::array::from_fn(|i| bytes[i])
}

/// `slh_verify_internal(M, SIG, PK)`, `M` given in parts. `sig` must be
/// [`signature_len`] bytes.
pub(super) fn verify<const N: usize>(
  sha: Sha2,
  pk_seed: &[u8; N],
  pk_root: &[u8; N],
  msg: &[&[u8]],
  sig: &[u8],
) -> bool {
  let s = shape(N);
  if sig.len() != signature_len(N) {
    return false;
  }
  let hs = Hashes::new(sha, pk_seed);
  let r: [u8; N] = chunk(sig);
  let mut digest = [0u8; 64];
  hs.h_msg(&r, pk_root, msg, &mut digest[..s.m]);
  let (md, idx_tree, idx_leaf) = split_digest::<N>(&digest[..s.m]);
  let fors_len = s.k as usize * (1 + s.a as usize) * N;
  let fors_pk = fors_pk_from_sig(&hs, md, idx_tree, idx_leaf, &sig[N..N + fors_len]);
  ht_root_from_sig(&hs, fors_pk, idx_tree, idx_leaf, &sig[N + fors_len..]) == *pk_root
}

/// `fors_pkFromSig`, the FORS trees climbed four at a time.
fn fors_pk_from_sig<const N: usize>(
  hs: &Hashes<N>,
  md: &[u8],
  idx_tree: u64,
  idx_leaf: u32,
  fors_sig: &[u8],
) -> [u8; N] {
  let s = shape(N);
  let indices = fors_indices::<N>(md);
  let mut fors_adrs = Adrs::new(0, idx_tree).typed(FORS_TREE);
  fors_adrs.set_key_pair(idx_leaf);
  let a = s.a as usize;
  let tree_sig = |i: usize| &fors_sig[i * (1 + a) * N..(i + 1) * (1 + a) * N];
  let mut roots = vec![[0u8; N]; s.k as usize];
  let mut node_index: Vec<u32> = (0..s.k).map(|i| (i << s.a) + indices[i as usize]).collect();
  for group in (0..s.k as usize).collect::<Vec<_>>().chunks(LANES) {
    let lane = |l: usize| group[l.min(group.len() - 1)];
    let leaf_adrs = |i: usize| {
      let mut x = fors_adrs;
      x.set_word2(0);
      x.set_word3(node_index[i]);
      x
    };
    let mut nodes: [[u8; N]; LANES] = if group.len() == LANES {
      hs.f4(
        &core::array::from_fn(|l| leaf_adrs(lane(l))),
        &core::array::from_fn(|l| chunk(tree_sig(lane(l)))),
      )
    } else {
      core::array::from_fn(|l| hs.f(&leaf_adrs(lane(l)), &chunk(tree_sig(lane(l)))))
    };
    for j in 0..a {
      let mut adrs = [Adrs::default(); LANES];
      let mut left = [[0u8; N]; LANES];
      let mut right = [[0u8; N]; LANES];
      for l in 0..LANES {
        let i = lane(l);
        let auth: [u8; N] = chunk(&tree_sig(i)[(1 + j) * N..]);
        if (indices[i] >> j) & 1 == 0 {
          (left[l], right[l]) = (nodes[l], auth);
        } else {
          (left[l], right[l]) = (auth, nodes[l]);
        }
        let mut x = fors_adrs;
        x.set_word2(u32::try_from(j + 1).unwrap_or(u32::MAX));
        x.set_word3(node_index[i] >> 1);
        adrs[l] = x;
      }
      nodes = if group.len() == LANES {
        hs.h4(&adrs, &left, &right)
      } else {
        core::array::from_fn(|l| hs.h(&adrs[l], &left[l], &right[l]))
      };
      for &i in group {
        node_index[i] >>= 1;
      }
    }
    for (l, &i) in group.iter().enumerate() {
      roots[i] = nodes[l];
    }
  }
  let mut pk_adrs = fors_adrs.typed(FORS_ROOTS);
  pk_adrs.set_key_pair(idx_leaf);
  hs.t(&pk_adrs, &roots)
}

/// `ht_verify` up to the root it compares: each layer's WOTS+ key from its
/// signature, then up its tree.
fn ht_root_from_sig<const N: usize>(hs: &Hashes<N>, msg: [u8; N], idx_tree: u64, idx_leaf: u32, ht: &[u8]) -> [u8; N] {
  let s = shape(N);
  let len = wots_len(N);
  let hp = s.hp as usize;
  let layer_len = (len + hp) * N;
  let (mut tree, mut leaf, mut node) = (idx_tree, idx_leaf, msg);
  let mut scratch = SecretScratch::new();
  for j in 0..s.d {
    let base = Adrs::new(j, tree);
    let layer = &ht[j as usize * layer_len..(j as usize + 1) * layer_len];
    let digits = wots_digits(&node);
    let mut jobs = [Chain::default(); LEN_MAX];
    for (i, job) in jobs[..len].iter_mut().enumerate() {
      let mut c = base.typed(WOTS_HASH);
      c.set_key_pair(leaf);
      c.set_word2(u32::try_from(i).unwrap_or(u32::MAX));
      *job = Chain {
        adrs: c,
        value: to_words::<N>(&chunk(&layer[i * N..])),
        from: digits[i],
        to: W - 1,
      };
    }
    run_chains(hs, &mut scratch, &mut jobs[..len]);
    let tips: [[u8; N]; LEN_MAX] = core::array::from_fn(|i| from_words(&jobs[i].value));
    let mut pk_adrs = base.typed(WOTS_PK);
    pk_adrs.set_key_pair(leaf);
    node = hs.t(&pk_adrs, &tips[..len]);
    let mut index = leaf;
    for k in 0..hp {
      let auth: [u8; N] = chunk(&layer[(len + k) * N..]);
      let adrs = xmss_node_adrs(base, u32::try_from(k + 1).unwrap_or(u32::MAX), index >> 1);
      node = if index & 1 == 0 {
        hs.h(&adrs, &node, &auth)
      } else {
        hs.h(&adrs, &auth, &node)
      };
      index >>= 1;
    }
    leaf = u32::try_from(tree & ((1 << s.hp) - 1)).unwrap_or(0);
    tree >>= s.hp;
  }
  node
}
