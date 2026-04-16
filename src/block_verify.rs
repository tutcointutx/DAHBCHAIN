// src/block_verify.rs
use blake3::Hasher;

use crate::crypto::verify_block_header;
use crate::state::State;
use crate::state_overlay::StateOverlay;
use crate::types::{Block, Hash};

pub struct BlockVerifier;

impl BlockVerifier {
    pub fn verify_block<'a>(
        state: &'a State,
        tip_parent_hash: Hash,
        tip_height: u64,
        block: &Block,
    ) -> Result<StateOverlay<'a>, String> {
        // 1) parent/height checks
        if block.header.parent_hash != tip_parent_hash {
            return Err("bad parent_hash".into());
        }
        if block.header.height != tip_height + 1 {
            return Err("bad height".into());
        }

        // 2) header signature
        if !verify_block_header(&block.header) {
            return Err("bad block signature".into());
        }

        // 3) replay txs on overlay
        let mut overlay = StateOverlay::new(state);

        for tx in &block.transactions {
            let tx_hash = tx_hash(tx);
            overlay
                .apply_tx(tx, tx_hash)
                .map_err(|e| format!("tx invalid: {e}"))?;
        }

        // 4) state root must match
        let sr = overlay.state_root();
        if sr != block.header.state_root {
            return Err("state_root mismatch".into());
        }

        Ok(overlay)
    }
}

fn tx_hash(tx: &crate::types::Transaction) -> Hash {
    let mut h = Hasher::new();
    let b = tx.signing_bytes();
    h.update(&b);
    *h.finalize().as_bytes()
}
