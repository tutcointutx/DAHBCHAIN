// src/protocol.rs

/// ===============================
/// DAHB PROTOCOL – OFFICIAL CONFIG
/// ===============================
/// شبكة DAHB مستقلة تمامًا (ليست Ethereum)
use crate::types::{Address, Hash};

/// ===============================
/// Network Identity
/// ===============================

/// Human-readable network name
pub const DAHB_NETWORK_NAME: &str = "DAHB Mainnet";

/// Chain ID
/// Decimal: 177
/// Hex: 0xB1
pub const DAHB_CHAIN_ID: u64 = 177;

/// Protocol version
/// ⚠️ يزاد فقط عند Hard Fork
pub const DAHB_PROTOCOL_VERSION: u32 = 1;

/// Native currency symbol
pub const DAHB_NATIVE_SYMBOL: &str = "DAHB";

/// ===============================
/// Genesis Configuration
/// ===============================

/// Genesis block height
pub const GENESIS_HEIGHT: u64 = 0;

/// Genesis parent hash (all zero)
pub const GENESIS_PARENT_HASH: Hash = [0u8; 32];

/// Genesis timestamp (unix seconds)
/// يمكن تثبيته لاحقًا – حاليًا صفر
pub const GENESIS_TIMESTAMP: u64 = 0;

/// Genesis initial allocations
/// (Address → balance)
pub fn genesis_alloc() -> Vec<(Address, u64)> {
    vec![
        // ⬇️ مثال (اختياري)
        // (Address([0x11; 32]), 1_000_000_000),
    ]
}

/// ===============================
/// Block & Consensus Rules
/// ===============================

/// Slot duration (block time) in milliseconds
pub const SLOT_DURATION_MS: u64 = 1000;

/// Max transactions per block
pub const MAX_TXS_PER_BLOCK: usize = 100;

/// ===============================
/// Gas Rules (DAHB-native)
/// ===============================

/// Base gas cost for any transaction
pub const BASE_TX_GAS: u64 = 10;

/// Gas per VM opcode
pub const GAS_PER_OPCODE: u64 = 1;
