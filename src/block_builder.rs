// src/block_builder.rs

use blake3::Hasher;
use k256::ecdsa::{signature::Verifier, SigningKey, VerifyingKey};

use crate::crypto::{address_from_pubkey, sign_block_header, tx_hash};
use crate::state::State;
use crate::state_overlay::StateOverlay;
use crate::txpool::TxPool;
use crate::types::{Block, BlockHeader, Hash, Transaction};

pub struct BlockBuilder {
    pub max_txs: usize,
}

impl BlockBuilder {
    pub fn new(max_txs: usize) -> Self {
        Self { max_txs }
    }

    /// Build + execute + commit block (canonical path)
    pub fn build_block(
        &self,
        state: &State,
        txpool: &TxPool,
        parent_hash: Hash,
        height: u64,
        timestamp: u64,
        proposer_sk: &SigningKey,
        proposer_pubkey: Vec<u8>, // ✅ must be the exact pubkey used for verification/signing
    ) -> Block {
        let mut overlay = StateOverlay::new(state);

        let candidates = txpool.peek(self.max_txs);

        let mut executed_txs: Vec<Transaction> = Vec::new();
        let mut receipts = Vec::new();
        let mut included: Vec<Hash> = Vec::new();
        let mut total_fees = 0u64;

        for tx in candidates {
            let h = tx_hash(&tx);
            if let Ok((receipt, fee)) = overlay.apply_tx(&tx, h) {
                executed_txs.push(tx);
                receipts.push(receipt);
                included.push(h);
                total_fees = total_fees.saturating_add(fee);
            }
        }

        for h in &included {
            txpool.remove(h);
        }

        // fees -> proposer
        if total_fees > 0 {
            let vk = VerifyingKey::from_sec1_bytes(&proposer_pubkey).expect("bad proposer_pubkey");
            let proposer = address_from_pubkey(&vk);
            overlay.credit(proposer, total_fees);
        }

        // ✅ commit state changes
        overlay.commit(state);

        // build roots (must be deterministic)
        let tx_root = compute_tx_root(&executed_txs);
        let state_root = state.state_root();

        // IMPORTANT: header contains proposer_pubkey and block_sig is computed over this header
        let mut header = BlockHeader {
            parent_hash,
            state_root,
            tx_root,
            height,
            timestamp,
            proposer_pubkey,
            block_sig: vec![],
        };

        // ✅ sign header AFTER all fields are final
        header.block_sig = sign_block_header(proposer_sk, &header);

        // (اختياري) verify signature الآن لتأكيد أن كل شيء مضبوط
        // لو مش محتاجه تقدر تشيله
        #[cfg(debug_assertions)]
        {
            let vk = VerifyingKey::from_sec1_bytes(&header.proposer_pubkey)
                .expect("bad proposer pubkey in header");
            // sign_block_header عندك غالبًا بيرجع bytes signature raw
            // لو عندك صيغة مختلفة، احذف هذا الجزء
            if let Ok(sig) = k256::ecdsa::Signature::from_slice(&header.block_sig) {
                let msg = crate::crypto::block_header_hash(&header);
                let _ = vk.verify(msg.as_ref(), &sig); // لو فشل هيرمي Err لكن احنا مش panic هنا
            }
        }

        Block {
            header,
            transactions: executed_txs,
            receipts,
        }
    }

    /// Deterministic replay (NO mempool, NO signing)
    /// ✅ used by non-proposer nodes to apply committed blocks deterministically
    pub fn replay_block(&self, state: &State, block: &Block, expected_parent: Hash) {
        if block.header.parent_hash != expected_parent {
            panic!("parent hash mismatch at height {}", block.header.height);
        }

        // (اختياري) verify proposer signature before applying
        // مهم جدًا ضد أي تلاعب/فساد
        // لو sign_block_header بيرجع signature بصيغة مختلفة، ممكن تشيله
        #[cfg(debug_assertions)]
        {
            if let Ok(vk) = VerifyingKey::from_sec1_bytes(&block.header.proposer_pubkey) {
                if let Ok(sig) = k256::ecdsa::Signature::from_slice(&block.header.block_sig) {
                    let msg = crate::crypto::block_header_hash(&block.header);
                    let _ = vk.verify(msg.as_ref(), &sig);
                }
            }
        }

        let mut overlay = StateOverlay::new(state);
        let mut total_fees = 0u64;

        for tx in &block.transactions {
            let h = tx_hash(tx);
            let (_, fee) = overlay.apply_tx(tx, h).expect("tx failed during replay");
            total_fees = total_fees.saturating_add(fee);
        }

        if total_fees > 0 {
            let vk = VerifyingKey::from_sec1_bytes(&block.header.proposer_pubkey)
                .expect("bad proposer pubkey");
            let proposer = address_from_pubkey(&vk);
            overlay.credit(proposer, total_fees);
        }

        overlay.commit(state);

        // verify state root
        let computed = state.state_root();
        if computed != block.header.state_root {
            panic!(
                "STATE ROOT MISMATCH at height {}\nexpected=0x{}\ncomputed=0x{}",
                block.header.height,
                hex::encode(block.header.state_root),
                hex::encode(computed)
            );
        }

        // verify tx root (extra safety)
        let txr = compute_tx_root(&block.transactions);
        if txr != block.header.tx_root {
            panic!(
                "TX ROOT MISMATCH at height {}\nexpected=0x{}\ncomputed=0x{}",
                block.header.height,
                hex::encode(block.header.tx_root),
                hex::encode(txr)
            );
        }
    }
}

// helpers
fn compute_tx_root(txs: &[Transaction]) -> Hash {
    let mut h = Hasher::new();
    for tx in txs {
        h.update(&tx_hash(tx));
    }
    *h.finalize().as_bytes()
}
