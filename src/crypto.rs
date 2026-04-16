// src/crypto.rs
use blake3::Hasher;
use k256::ecdsa::{
    signature::{Signer, Verifier},
    Signature, SigningKey, VerifyingKey,
};
use rand_core::OsRng;

use crate::types::{Address, BlockHeader};
use crate::types::{Hash, Transaction};
pub fn generate_keypair() -> (SigningKey, VerifyingKey) {
    let sk = SigningKey::random(&mut OsRng);
    let vk = sk.verifying_key().clone();
    (sk, vk)
}

/// DAHB Address = BLAKE3(compressed_pubkey)[0..32]
pub fn address_from_pubkey(vk: &VerifyingKey) -> Address {
    let encoded = vk.to_encoded_point(true); // compressed 33 bytes
    let mut h = Hasher::new();
    h.update(encoded.as_bytes());
    Address(*h.finalize().as_bytes())
}

/// IMPORTANT: must match wallet behavior
/// Wallet signs tx.signing_bytes() directly (no extra blake3)
pub fn sign_tx(sk: &SigningKey, tx: &Transaction) -> Signature {
    sk.sign(&tx.signing_bytes())
}

pub fn verify_tx_sig(vk: &VerifyingKey, tx: &Transaction, sig: &Signature) -> bool {
    vk.verify(&tx.signing_bytes(), sig).is_ok()
}

pub fn sign_block_header(sk: &SigningKey, h: &BlockHeader) -> Vec<u8> {
    let msg32 = block_header_hash(h);
    let sig: Signature = sk.sign(&msg32);
    sig.to_bytes().to_vec()
}

pub fn verify_block_header(h: &BlockHeader) -> bool {
    let vk = match VerifyingKey::from_sec1_bytes(&h.proposer_pubkey) {
        Ok(v) => v,
        Err(_) => return false,
    };

    let sig = match Signature::from_slice(&h.block_sig) {
        Ok(s) => s,
        Err(_) => return false,
    };

    let msg32 = block_header_hash(h);
    vk.verify(&msg32, &sig).is_ok()
}

/// deterministic header bytes (no signature included)
fn block_header_bytes(h: &BlockHeader) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + 32 + 32 + 32 + 8 + 2 + h.proposer_pubkey.len());

    v.extend_from_slice(&h.height.to_le_bytes());
    v.extend_from_slice(&h.parent_hash);
    v.extend_from_slice(&h.state_root);
    v.extend_from_slice(&h.tx_root);
    v.extend_from_slice(&h.timestamp.to_le_bytes());

    let pk_len = h.proposer_pubkey.len() as u16;
    v.extend_from_slice(&pk_len.to_le_bytes());
    v.extend_from_slice(&h.proposer_pubkey);

    v
}

pub fn block_header_hash(h: &BlockHeader) -> [u8; 32] {
    let bytes = block_header_bytes(h);
    let mut hasher = Hasher::new();
    hasher.update(&bytes);
    *hasher.finalize().as_bytes()
}
pub fn tx_hash(tx: &Transaction) -> Hash {
    // DAHB30 tx-hash = blake3( signing_bytes || pubkey || signature )
    let mut v = tx.signing_bytes();
    v.extend_from_slice(&tx.pubkey);
    v.extend_from_slice(&tx.signature);
    *blake3::hash(&v).as_bytes()
}
pub fn account_key_u64(addr: &Address) -> u64 {
    use blake3::Hasher;

    let mut h = Hasher::new();
    h.update(b"DAHB30_ACCOUNT");
    h.update(&addr.0);
    let out = h.finalize();
    let mut b = [0u8; 8];
    b.copy_from_slice(&out.as_bytes()[..8]);
    u64::from_le_bytes(b)
}
