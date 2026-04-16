// src/vm.rs
use blake3;
use std::collections::HashMap;

use crate::types::Address;

/// 4-byte selector (runtime, NOT const)
pub fn selector4(sig: &str) -> [u8; 4] {
    let h = blake3::hash(sig.as_bytes());
    let b = h.as_bytes();
    [b[0], b[1], b[2], b[3]]
}

/// Temporary execution host (stub, DAHB-30 compatible)
#[derive(Clone, Debug)]
pub struct VmTempHost {
    pub caller: Address,
    pub callee: Address,
    pub value: u64,
    pub calldata: Vec<u8>,
    pub return_data: Vec<u8>,
    pub storage_u64: HashMap<[u8; 32], u64>,
}

impl VmTempHost {
    pub fn new(caller: Address, callee: Address, value: u64, calldata: Vec<u8>) -> Self {
        Self {
            caller,
            callee,
            value,
            calldata,
            return_data: Vec::new(),
            storage_u64: HashMap::new(),
        }
    }

    /// Read u64 from calldata at offset (LE)
    /// IMPORTANT: offset must respect DAHB-30 layout
    pub fn calldataload_u64(&self, offset: usize) -> u64 {
        if self.calldata.len() < offset + 8 {
            return 0;
        }
        let mut b = [0u8; 8];
        b.copy_from_slice(&self.calldata[offset..offset + 8]);
        u64::from_le_bytes(b)
    }

    /// Return u64 (LE)
    pub fn ret_u64(&mut self, v: u64) {
        self.return_data.clear();
        self.return_data.extend_from_slice(&v.to_le_bytes());
    }

    /// SLOAD (stub)
    pub fn sload_u64(&self, key32: &[u8; 32]) -> u64 {
        *self.storage_u64.get(key32).unwrap_or(&0)
    }

    /// SSTORE (stub)
    pub fn sstore_u64(&mut self, key32: [u8; 32], v: u64) {
        self.storage_u64.insert(key32, v);
    }
}

/// Minimal VM executor (stub)
pub struct Vm;

impl Vm {
    pub fn run_readonly(_code: &[u8], host: &VmTempHost) -> Result<Vec<u8>, String> {
        Ok(host.return_data.clone())
    }

    pub fn run(_code: &[u8], host: &mut VmTempHost) -> Result<Vec<u8>, String> {
        Ok(std::mem::take(&mut host.return_data))
    }
}

/// Selectors (runtime helpers)
pub fn sel_init() -> [u8; 4] {
    selector4("init(u64,u64)")
}
pub fn sel_total_supply() -> [u8; 4] {
    selector4("totalSupply()")
}
pub fn sel_balance_of() -> [u8; 4] {
    selector4("balanceOf(u64)")
}
pub fn sel_transfer() -> [u8; 4] {
    selector4("transfer(u64,u64,u64)")
}
