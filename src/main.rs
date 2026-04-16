// src/main.rs (ENTERPRISE LOCKED VERSION)

use dahb_node::consensus_v2_3::{Bft, ConsensusConfig, Validator};
use dahb_node::genesis::ensure_genesis;
use dahb_node::node::Node;
use dahb_node::rpc::start_rpc;
use dahb_node::state::State;
use dahb_node::txpool::TxPool;
use dahb_node::types::Address;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use std::panic;

// =====================================================
// 🔒 CONSTANTS
// =====================================================

const GENESIS_LOCK_TAG: &str = "DAHB-MAINNET-1";

// =====================================================
// 🔒 GENESIS LOCK
// =====================================================

fn genesis_lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("genesis.lock")
}

fn write_genesis_lock(state_dir: &Path) {
    let lock_path = genesis_lock_path(state_dir);

    let body = format!(
        "{}\ncreated_at={}\n",
        GENESIS_LOCK_TAG,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );

    fs::write(&lock_path, body).expect("cannot write genesis.lock");
}

fn verify_genesis_lock(state_dir: &Path) {
    let lock_path = genesis_lock_path(state_dir);

    if !lock_path.exists() {
        panic!("❌ GENESIS LOCK REQUIRED — REFUSING TO START");
    }

    let content = fs::read_to_string(&lock_path)
        .expect("cannot read genesis.lock");

    if !content.contains(GENESIS_LOCK_TAG) {
        panic!("❌ INVALID GENESIS LOCK");
    }
}

fn is_bootstrap_node() -> bool {
    matches!(
        std::env::var("DAHB_BOOTSTRAP")
            .unwrap_or_else(|_| "0".into())
            .as_str(),
        "1" | "true" | "TRUE"
    )
}

// =====================================================
// 🔒 STRICT VALIDATOR KEY
// =====================================================

fn load_validator_key_strict(path: &str) -> Vec<u8> {
    let content = fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("❌ validator_sk.hex NOT FOUND: {}", path));

    let hex_str = content.trim();

    let bytes = hex::decode(hex_str)
        .unwrap_or_else(|_| panic!("❌ INVALID HEX in validator_sk.hex"));

    if bytes.len() != 32 {
        panic!("❌ validator_sk must be exactly 32 bytes");
    }

    bytes
}

// =====================================================
// 🔒 VALIDATORS
// =====================================================

fn load_validators(path: &str) -> Vec<Validator> {
    let s = fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("failed to read {}", path));

    let v: serde_json::Value =
        serde_json::from_str(&s).expect("validators.json must be valid JSON");

    let arr = v.as_array().expect("validators.json must be array");

    arr.iter()
        .map(|x| {
            let addr_hex = x["addr32"].as_str().expect("addr32 missing");
            let p2p = x["p2p"].as_str().expect("p2p missing").to_string();
            let pk_hex = x["pubkey33"].as_str().expect("pubkey33 missing");

            let addr32 = Address::from_hex(addr_hex)
                .expect("invalid addr32");

            let pubkey33 = hex::decode(pk_hex)
                .expect("invalid pubkey33");

            if pubkey33.len() != 33 {
                panic!("pubkey33 must be 33 bytes");
            }

            Validator { addr32, p2p, pubkey33 }
        })
        .collect()
}

// =====================================================
// 🚀 MAIN
// =====================================================

fn main() {
    println!("🚀 DAHB ENTERPRISE NODE STARTING...");

    // =========================
    // ENV (STRICT)
    // =========================

    let me_p2p =
        std::env::var("DAHB_ME_P2P")
            .expect("❌ DAHB_ME_P2P REQUIRED");

    let p2p_bind =
        std::env::var("DAHB_P2P_BIND")
            .expect("❌ DAHB_P2P_BIND REQUIRED");

    let rpc_bind =
        std::env::var("DAHB_RPC_BIND")
            .unwrap_or_else(|_| "0.0.0.0:8545".into());

    let state_dir_str =
        std::env::var("DAHB_STATE_DIR")
            .expect("❌ DAHB_STATE_DIR REQUIRED");

    let validators_file =
        std::env::var("DAHB_VALIDATORS_FILE")
            .unwrap_or_else(|_| "validators.json".into());

    let validator_sk_file =
        std::env::var("DAHB_VALIDATOR_SK")
            .expect("❌ DAHB_VALIDATOR_SK REQUIRED");

    let state_dir = PathBuf::from(&state_dir_str);

    // =========================
    // 🔒 KEY VALIDATION
    // =========================

    load_validator_key_strict(&validator_sk_file);

    // =========================
    // VALIDATORS
    // =========================

    let validators = load_validators(&validators_file);

    let peers: Vec<String> = validators
        .iter()
        .filter(|v| v.p2p != me_p2p)
        .map(|v| v.p2p.clone())
        .collect();

    println!("🧩 Node: {me_p2p}");
    println!("🧩 Validators: {}", validators.len());

    // =========================
    // NODE
    // =========================

    fs::create_dir_all(&state_dir).unwrap();

    let state = State::new(state_dir.to_str().unwrap());
    let txpool = TxPool::new();

    let node = Arc::new(Mutex::new(
        Node::new(state, txpool, state_dir.to_str().unwrap())
    ));

    // =========================
    // GENESIS LOCK
    // =========================

    let bootstrap = is_bootstrap_node();
    let lock_path = genesis_lock_path(&state_dir);

    if !lock_path.exists() {
        if bootstrap {
            println!("🧱 BOOTSTRAP GENESIS...");
            ensure_genesis(node.clone());
            write_genesis_lock(&state_dir);
        } else {
            panic!("❌ genesis.lock missing");
        }
    } else {
        verify_genesis_lock(&state_dir);
        ensure_genesis(node.clone());
    }

    // =========================
    // CONSENSUS
    // =========================

    let cfg = ConsensusConfig {
        p2p_bind,
        me_p2p: me_p2p.clone(),
        peers,
        validators: validators.clone(),
        validator_key_file: validator_sk_file,
    };

    let consensus = Bft::new(cfg);

    let my_addr = consensus.my_address();

    println!("✅ My validator address: {}", my_addr.to_hex0x());

    // =========================
    // 🔒 VALIDATOR MATCH CHECK
    // =========================

    let mut found = false;

    for v in &validators {
        if v.p2p == me_p2p {
            if v.addr32 != my_addr {
                panic!(
                    "❌ VALIDATOR MISMATCH\nexpected: {}\nfound: {}",
                    v.addr32.to_hex0x(),
                    my_addr.to_hex0x()
                );
            }
            found = true;
        }
    }

    if !found {
        panic!("❌ NODE NOT IN VALIDATOR SET");
    }

    println!("🔐 Validator identity verified");

    // =========================
    // START NETWORK
    // =========================

    consensus.start_p2p(node.clone());

    // RPC
    {
        let node = node.clone();
        let consensus = consensus.clone();
        let rpc_bind_clone = rpc_bind.clone();

        thread::spawn(move || {
            println!("🌐 RPC http://{}/rpc", rpc_bind_clone);
            start_rpc(&rpc_bind_clone, node, consensus);
        });
    }

    println!("🧠 Consensus started");

    loop {
        let _ = panic::catch_unwind({
            let consensus = consensus.clone();
            let node = node.clone();

            move || {
                consensus.tick(node);
            }
        });

        thread::sleep(Duration::from_millis(800));
    }
}
