use dahb_node::block_store::BlockStore;
use dahb_node::crypto::{block_header_hash, tx_hash};
use dahb_node::state::State;
use dahb_node::state_overlay::StateOverlay;
use dahb_node::types::{Address, Hash, Transaction};

use k256::ecdsa::VerifyingKey;
use k256::elliptic_curve::sec1::ToEncodedPoint;

/// Helper: derive DAHB address from proposer pubkey
fn address_from_pubkey(vk: &VerifyingKey) -> Address {
    // نفس منطق الشبكة: Address = blake3(sec1_compressed_pubkey)
    let enc = vk.to_encoded_point(true);
    let hash = blake3::hash(enc.as_bytes());
    let mut a = [0u8; 32];
    a.copy_from_slice(hash.as_bytes());
    Address(a)
}

fn main() {
    // args:
    // 1) state_path
    // 2) blocks_db_path
    // 3) until_height
    //
    // Example:
    // cargo run --bin replay_verify -- dahb-state blocks_db 120

    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!(
            "Usage: {} <state_path> <blocks_db_path> <until_height>",
            args[0]
        );
        std::process::exit(1);
    }

    let state_path = &args[1];
    let blocks_path = &args[2];
    let until_height: u64 = args[3].parse().expect("until_height must be u64");

    let state = State::new(state_path);
    let blocks = BlockStore::new(blocks_path);

    // Genesis parent = zero hash
    let mut expected_parent: Hash = [0u8; 32];

    for h in 1..=until_height {
        let block = blocks
            .get_block(h)
            .unwrap_or_else(|| panic!("❌ missing block at height {}", h));

        // 1) Parent hash check
        if block.header.parent_hash != expected_parent {
            panic!(
                "❌ parent mismatch at height {}\n header.parent=0x{}\n expected=0x{}",
                h,
                hex::encode(block.header.parent_hash),
                hex::encode(expected_parent)
            );
        }

        // 2) Re-execute txs deterministically
        let mut overlay = StateOverlay::new(&state);
        let mut total_fees: u64 = 0;

        for tx in &block.transactions {
            let th = tx_hash(tx);

            match overlay.apply_tx(tx, th) {
                Ok((_receipt, fee)) => {
                    total_fees = total_fees.saturating_add(fee);
                }
                Err(e) => {
                    panic!("❌ tx execution failed at height {}: {}", h, e);
                }
            }
        }

        // 3) Proposer fee reward (must match build_block logic)
        if total_fees > 0 {
            let vk = VerifyingKey::from_sec1_bytes(&block.header.proposer_pubkey)
                .expect("bad proposer pubkey");
            let proposer = address_from_pubkey(&vk);
            overlay.credit(proposer, total_fees);
        }

        // 4) Commit overlay → base state
        overlay.commit(&state);

        // 5) Deterministic state_root check
        let got_root = state.state_root();
        if got_root != block.header.state_root {
            panic!(
                "❌ state_root mismatch at height {}\n header=0x{}\n got=0x{}",
                h,
                hex::encode(block.header.state_root),
                hex::encode(got_root)
            );
        }

        // Advance expected parent
        expected_parent = block_header_hash(&block.header);

        println!(
            "✅ height {} OK | state_root=0x{}",
            h,
            hex::encode(got_root)
        );
    }

    println!(
        "\n🎯 REPLAY VERIFIED up to height {} | FINAL state_root=0x{}",
        until_height,
        hex::encode(state.state_root())
    );
}
