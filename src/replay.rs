use crate::block_builder::BlockBuilder;
use crate::block_store::BlockStore;
use crate::crypto::block_header_hash;
use crate::state::State;
use crate::types::Hash;

pub fn replay_chain(
    state_path: &str,
    blocks: &BlockStore,
    until_height: u64,
) -> Hash {
    let state = State::new(state_path);
    let builder = BlockBuilder::new(1024);

    let head = blocks.head_height();
    let max_h = until_height.min(head);

    let mut parent: Hash = [0u8; 32];

    for h in 1..=max_h {
        let block = blocks.get_block(h).expect("missing block");

        // sanity
        if block.header.height != h {
            panic!("height mismatch at replay {h}");
        }

        // replay
        builder.replay_block(&state, &block, parent);

        // verify block hash determinism
        let computed_hash = block_header_hash(&block.header);
        if let Some(stored) = blocks.get_block_hash(h) {
            if stored != computed_hash {
                panic!(
                    "block hash mismatch at height {h}\nstored=0x{}\ncomputed=0x{}",
                    hex::encode(stored),
                    hex::encode(computed_hash)
                );
            }
        }

        parent = computed_hash;
    }

    state.state_root()
}
