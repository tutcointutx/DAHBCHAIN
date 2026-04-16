// src/dahb30.rs
// DAHB-30 Token Standard (Legacy + V2)

use blake3;

pub const PREFIX_SYS: u8 = 0xA0;
pub const PREFIX_BAL: u8 = 0xB0;

// SYS slots
pub const SYS_INIT_N: u64 = 1;
pub const SYS_TOTAL_N: u64 = 2;
pub const SYS_OWNER_N: u64 = 3; // bytes32 stored in generic storage (State::set_storage)

// --------------------------------------------
// Selectors (runtime, deterministic)
// --------------------------------------------
fn selector4(sig: &str) -> [u8; 4] {
    let h = blake3::hash(sig.as_bytes());
    let b = h.as_bytes();
    [b[0], b[1], b[2], b[3]]
}

// Legacy:
// init(slot:u64, supply:u64, owner_key:u64)
// transfer(slot:u64, from_key:u64, to_key:u64, amount:u64)
pub fn sel_init() -> [u8; 4] {
    selector4("init(u64,u64,u64)")
}
pub fn sel_transfer() -> [u8; 4] {
    selector4("transfer(u64,u64,u64,u64)")
}

// V2:
// initV2(owner:bytes32, supply:u64)
// mint(to:bytes32, amount:u64)
// transferV2(from:bytes32, to:bytes32, amount:u64)
pub fn sel_init_v2() -> [u8; 4] {
    selector4("initV2(bytes32,u64)")
}
pub fn sel_mint() -> [u8; 4] {
    selector4("mint(bytes32,u64)")
}
pub fn sel_transfer_v2() -> [u8; 4] {
    selector4("transferV2(bytes32,bytes32,u64)")
}

// --------------------------------------------
// Storage key derivation
// --------------------------------------------
pub fn mk_key(prefix: u8, n: u64) -> [u8; 32] {
    let mut k = [0u8; 32];
    k[0] = prefix;
    k[1..9].copy_from_slice(&n.to_le_bytes());
    // rest zeros
    k
}

// address32 -> deterministic u64 key
pub fn account_key_u64_from_addr32(addr32: &[u8; 32]) -> u64 {
    let h = blake3::hash(addr32);
    let b = h.as_bytes();
    let mut u = [0u8; 8];
    u.copy_from_slice(&b[0..8]);
    u64::from_le_bytes(u)
}

// read little-endian u64 from exactly 8 bytes slice
pub fn read_u64_le_8(x: &[u8]) -> Result<u64, String> {
    if x.len() != 8 {
        return Err("read_u64_le_8: bad len".into());
    }
    let mut b = [0u8; 8];
    b.copy_from_slice(x);
    Ok(u64::from_le_bytes(b))
}
