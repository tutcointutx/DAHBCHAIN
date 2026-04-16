// src/block_commit.rs
use crate::state::State;
use crate::types::Block;

/// commit صار داخل block_builder (single-node stability)
pub fn commit_block(_state: &State, _block: &Block) {
    // noop
}
