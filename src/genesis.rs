// src/genesis.rs
// DAHB Genesis Bootstrap (SAFE & ONE-TIME)

use crate::block_builder::BlockBuilder;
use crate::crypto::block_header_hash;
use crate::node::Node;
use crate::types::{Block, BlockHeader, Hash};

use std::sync::{Arc, Mutex};

/// Ensure genesis block exists.
/// - Runs ONLY if chain height == 0
/// - Must be called once at startup from main.rs
pub fn ensure_genesis(node: Arc<Mutex<Node>>) {
    let mut n = node.lock().unwrap();

    // 🔒 already initialized
    if n.height() > 0 {
        println!("🧬 Genesis already exists at height {}", n.height());
        return;
    }

    println!("🧬 Creating GENESIS block...");

    // -------------------------
    // Genesis constants
    // -------------------------
    let parent_hash: Hash = [0u8; 32]; // no parent
    let height: u64 = 1;
    let timestamp: u64 = 0; // fixed for determinism

    // -------------------------
    // Empty roots (deterministic)
    // -------------------------
    let state_root = n.state.state_root();
    let tx_root: Hash = [0u8; 32];

    // -------------------------
    // Genesis header
    // -------------------------
    let header = BlockHeader {
        parent_hash,
        state_root,
        tx_root,
        height,
        timestamp,
        proposer_pubkey: vec![], // no proposer
        block_sig: vec![],       // no signature
    };

    let block = Block {
        header,
        transactions: vec![],
        receipts: vec![],
    };

    let hash = block_header_hash(&block.header);

    // -------------------------
    // Persist genesis
    // -------------------------
    n.blocks.put_block(height, &hash, &block);
    n.blocks.flush();

    n.state.set_chain_height(height);
    n.state.set_chain_head(hash);
    n.state.flush();

    // update node runtime state
    n.set_head(height, hash);

    println!("🧬 GENESIS committed at height=1");
}
