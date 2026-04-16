// src/state_root.rs
use blake3::Hasher;

pub type Hash32 = [u8; 32];

fn h(bytes: &[u8]) -> Hash32 {
    let mut hasher = Hasher::new();
    hasher.update(bytes);
    *hasher.finalize().as_bytes()
}

fn hash_pair(a: &Hash32, b: &Hash32) -> Hash32 {
    let mut hasher = Hasher::new();
    hasher.update(a);
    hasher.update(b);
    *hasher.finalize().as_bytes()
}

/// Fold list of leaf hashes into one root deterministically.
fn fold_hashes(mut v: Vec<Hash32>) -> Hash32 {
    if v.is_empty() {
        return [0u8; 32];
    }
    v.sort(); // lexicographic sort for determinism

    let mut root = h(b"DAHB_STATE_ROOT_V1");
    for x in v {
        root = hash_pair(&root, &x);
    }
    root
}

/// Record tags
const TAG_BAL: &[u8] = b"BAL";
const TAG_NON: &[u8] = b"NON";
const TAG_STO: &[u8] = b"STO";

pub fn leaf_balance(addr32: &[u8; 32], bal: u64) -> Hash32 {
    let mut buf = Vec::with_capacity(3 + 32 + 8);
    buf.extend_from_slice(TAG_BAL);
    buf.extend_from_slice(addr32);
    buf.extend_from_slice(&bal.to_le_bytes());
    h(&buf)
}

pub fn leaf_nonce(addr32: &[u8; 32], nonce: u64) -> Hash32 {
    let mut buf = Vec::with_capacity(3 + 32 + 8);
    buf.extend_from_slice(TAG_NON);
    buf.extend_from_slice(addr32);
    buf.extend_from_slice(&nonce.to_le_bytes());
    h(&buf)
}

pub fn leaf_storage(owner32: &[u8; 32], key32: &[u8; 32], v: u64) -> Hash32 {
    let mut buf = Vec::with_capacity(3 + 32 + 32 + 8);
    buf.extend_from_slice(TAG_STO);
    buf.extend_from_slice(owner32);
    buf.extend_from_slice(key32);
    buf.extend_from_slice(&v.to_le_bytes());
    h(&buf)
}

pub fn compute_state_root(leaves: Vec<Hash32>) -> Hash32 {
    fold_hashes(leaves)
}
