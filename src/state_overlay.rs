// src/state_overlay.rs
use crate::dahb30;
use crate::state::State;
use crate::types::{Address, Event, Hash, Receipt, Transaction};

use std::collections::HashMap;

type StorageKey = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StorageSlot {
    owner: Address,
    key: StorageKey,
}

pub struct StateOverlay<'a> {
    base: &'a State,
    balances: HashMap<Address, u64>,
    nonces: HashMap<Address, u64>,
    storage_u64: HashMap<StorageSlot, u64>,
}

impl<'a> StateOverlay<'a> {
    pub fn new(base: &'a State) -> Self {
        Self {
            base,
            balances: HashMap::new(),
            nonces: HashMap::new(),
            storage_u64: HashMap::new(),
        }
    }

    // -------------------------
    // Native balances
    // -------------------------
    fn get_balance(&self, a: &Address) -> u64 {
        self.balances
            .get(a)
            .copied()
            .unwrap_or_else(|| self.base.get_balance(a))
    }

    fn set_balance(&mut self, a: Address, v: u64) {
        self.balances.insert(a, v);
    }

    pub fn credit(&mut self, a: Address, amount: u64) {
        let bal = self.get_balance(&a);
        self.set_balance(a, bal.saturating_add(amount));
    }

    pub fn credit_fee_reward(&mut self, a: &Address, amount: u64) {
        self.credit(*a, amount);
    }

    // -------------------------
    // Nonces
    // -------------------------
    fn get_nonce(&self, a: &Address) -> u64 {
        self.nonces
            .get(a)
            .copied()
            .unwrap_or_else(|| self.base.get_nonce(a))
    }

    fn set_nonce(&mut self, a: Address, v: u64) {
        self.nonces.insert(a, v);
    }

    // -------------------------
    // Storage u64 overlay
    // -------------------------
    fn get_storage_u64(&self, owner: &Address, key: &StorageKey) -> u64 {
        let slot = StorageSlot {
            owner: *owner,
            key: *key,
        };
        if let Some(v) = self.storage_u64.get(&slot) {
            *v
        } else {
            self.base.get_storage_u64(owner, key)
        }
    }

    fn set_storage_u64(&mut self, owner: Address, key: StorageKey, v: u64) {
        let slot = StorageSlot { owner, key };
        self.storage_u64.insert(slot, v);
    }

    // =========================
    // DISPATCH envelope parsing
    // =========================
    // tx.data:
    // [DISPATCH:1][selector:4][calldata_len:u16 LE][calldata:len][func_count:u8][func_table...]
    fn parse_dispatch_envelope(data: &[u8]) -> Result<([u8; 4], &[u8]), String> {
        if data.len() < 7 {
            return Err("bad dispatch: too short".into());
        }
        if data[0] != crate::instr::DISPATCH {
            return Err("not a dispatch envelope".into());
        }
        let sel: [u8; 4] = [data[1], data[2], data[3], data[4]];

        let len = u16::from_le_bytes([data[5], data[6]]) as usize;
        let start = 7;
        let end = start + len;
        if data.len() < end {
            return Err("bad dispatch: calldata_len out of range".into());
        }
        Ok((sel, &data[start..end]))
    }

    // =========================
    // DAHB-30 execution (Legacy + V2)
    // =========================
    fn try_apply_dahb30(
        &mut self,
        contract: Address,
        tx: &Transaction,
    ) -> Result<Vec<Event>, String> {
        let data = tx.data.as_slice();
        if data.is_empty() {
            return Ok(vec![]);
        }

        let (sel, calldata) = match Self::parse_dispatch_envelope(data) {
            Ok(v) => v,
            Err(_) => return Ok(vec![]),
        };

        let k_init = dahb30::mk_key(dahb30::PREFIX_SYS, dahb30::SYS_INIT_N);
        let initialized = self.get_storage_u64(&contract, &k_init) != 0;

        let k_total = dahb30::mk_key(dahb30::PREFIX_SYS, dahb30::SYS_TOTAL_N);
        let k_owner = dahb30::mk_key(dahb30::PREFIX_SYS, dahb30::SYS_OWNER_N);

        // -------------------------------------------------
        // LEGACY INIT: [slot:u64][supply:u64][owner_key:u64] = 24
        // selector: init(u64,u64,u64)
        // -------------------------------------------------
        if sel == dahb30::sel_init() {
            if calldata.len() != 24 {
                return Err("DAHB30 legacy init: bad calldata size".into());
            }
            if initialized {
                return Err("DAHB30: already initialized".into());
            }

            let slot = dahb30::read_u64_le_8(&calldata[0..8])?;
            let supply = dahb30::read_u64_le_8(&calldata[8..16])?;
            let owner_key = dahb30::read_u64_le_8(&calldata[16..24])?;

            let k_owner_bal = dahb30::mk_key(dahb30::PREFIX_BAL, owner_key);

            self.set_storage_u64(contract, k_init, 1);
            self.set_storage_u64(contract, k_total, supply);

            let cur = self.get_storage_u64(&contract, &k_owner_bal);
            self.set_storage_u64(contract, k_owner_bal, cur.saturating_add(supply));

            return Ok(vec![Event {
                kind: "dahb30_init".to_string(),
                slot: Some(slot),
                from: contract,
                to: contract,
                value: supply,
            }]);
        }

        // -------------------------------------------------
        // LEGACY TRANSFER:
        // [slot:u64][from_key:u64][to_key:u64][amount:u64] = 32
        // selector: transfer(u64,u64,u64,u64)
        // -------------------------------------------------
        if sel == dahb30::sel_transfer() {
            if calldata.len() != 32 {
                return Err("DAHB30 legacy transfer: bad calldata size".into());
            }
            if !initialized {
                return Err("DAHB30: not initialized".into());
            }

            let slot = dahb30::read_u64_le_8(&calldata[0..8])?;
            let from_key = dahb30::read_u64_le_8(&calldata[8..16])?;
            let to_key = dahb30::read_u64_le_8(&calldata[16..24])?;
            let amount = dahb30::read_u64_le_8(&calldata[24..32])?;

            if amount == 0 {
                return Ok(vec![]);
            }

            let k_from = dahb30::mk_key(dahb30::PREFIX_BAL, from_key);
            let k_to = dahb30::mk_key(dahb30::PREFIX_BAL, to_key);

            let from_bal = self.get_storage_u64(&contract, &k_from);
            if from_bal < amount {
                return Err("DAHB30: insufficient token balance".into());
            }

            let to_bal = self.get_storage_u64(&contract, &k_to);
            self.set_storage_u64(contract, k_from, from_bal - amount);
            self.set_storage_u64(contract, k_to, to_bal.saturating_add(amount));

            return Ok(vec![Event {
                kind: "dahb30_transfer".to_string(),
                slot: Some(slot),
                from: tx.from,
                to: tx.to,
                value: amount,
            }]);
        }

        // -------------------------------------------------
        // V2 INIT:
        // selector: initV2(bytes32,u64)
        // calldata = [owner:32][supply:u64]  => 40 bytes
        // -------------------------------------------------
        if sel == dahb30::sel_init_v2() {
            if initialized {
                return Err("DAHB30v2: already initialized".into());
            }
            if calldata.len() != 40 {
                return Err("DAHB30v2 init: bad calldata size".into());
            }

            let mut owner32 = [0u8; 32];
            owner32.copy_from_slice(&calldata[0..32]);
            let supply = dahb30::read_u64_le_8(&calldata[32..40])?;

            // init + total
            self.set_storage_u64(contract, k_init, 1);
            self.set_storage_u64(contract, k_total, supply);

            // store owner bytes32 (note: writes base directly)
            self.base.set_storage(&contract, &k_owner, &owner32);

            // mint supply to owner
            let owner_key_u64 = dahb30::account_key_u64_from_addr32(&owner32);
            let k_owner_bal = dahb30::mk_key(dahb30::PREFIX_BAL, owner_key_u64);
            let cur = self.get_storage_u64(&contract, &k_owner_bal);
            self.set_storage_u64(contract, k_owner_bal, cur.saturating_add(supply));

            return Ok(vec![Event {
                kind: "dahb30v2_init".to_string(),
                slot: None,
                from: Address(owner32),
                to: contract,
                value: supply,
            }]);
        }

        // -------------------------------------------------
        // V2 MINT:
        // selector: mint(bytes32,u64)
        // calldata = [to:32][amount:u64] => 40 bytes
        // only owner can mint
        // -------------------------------------------------
        if sel == dahb30::sel_mint() {
            if !initialized {
                return Err("DAHB30v2: not initialized".into());
            }
            if calldata.len() != 40 {
                return Err("DAHB30v2 mint: bad calldata size".into());
            }

            let owner32 = self.base.get_storage(&contract, &k_owner);
            if owner32 != tx.from.0 {
                return Err("DAHB30v2: only owner can mint".into());
            }

            let mut to32 = [0u8; 32];
            to32.copy_from_slice(&calldata[0..32]);
            let amount = dahb30::read_u64_le_8(&calldata[32..40])?;
            if amount == 0 {
                return Ok(vec![]);
            }

            let to_key_u64 = dahb30::account_key_u64_from_addr32(&to32);
            let k_to = dahb30::mk_key(dahb30::PREFIX_BAL, to_key_u64);

            let prev = self.get_storage_u64(&contract, &k_to);
            self.set_storage_u64(contract, k_to, prev.saturating_add(amount));

            let total = self.get_storage_u64(&contract, &k_total);
            self.set_storage_u64(contract, k_total, total.saturating_add(amount));

            return Ok(vec![Event {
                kind: "dahb30v2_mint".to_string(),
                slot: None,
                from: tx.from,
                to: Address(to32),
                value: amount,
            }]);
        }

        // -------------------------------------------------
        // V2 TRANSFER:
        // selector: transferV2(bytes32,bytes32,u64)
        // calldata = [from:32][to:32][amount:u64] => 72 bytes
        // rule: tx.from must match calldata.from
        // -------------------------------------------------
        if sel == dahb30::sel_transfer_v2() {
            if !initialized {
                return Err("DAHB30v2: not initialized".into());
            }
            if calldata.len() != 72 {
                return Err("DAHB30v2 transfer: bad calldata size".into());
            }

            let mut from32 = [0u8; 32];
            let mut to32 = [0u8; 32];
            from32.copy_from_slice(&calldata[0..32]);
            to32.copy_from_slice(&calldata[32..64]);
            let amount = dahb30::read_u64_le_8(&calldata[64..72])?;
            if amount == 0 {
                return Ok(vec![]);
            }

            if from32 != tx.from.0 {
                return Err("DAHB30v2: from mismatch".into());
            }

            let from_key_u64 = dahb30::account_key_u64_from_addr32(&from32);
            let to_key_u64 = dahb30::account_key_u64_from_addr32(&to32);

            let k_from = dahb30::mk_key(dahb30::PREFIX_BAL, from_key_u64);
            let k_to = dahb30::mk_key(dahb30::PREFIX_BAL, to_key_u64);

            let from_bal = self.get_storage_u64(&contract, &k_from);
            if from_bal < amount {
                return Err("DAHB30v2: insufficient token balance".into());
            }
            let to_bal = self.get_storage_u64(&contract, &k_to);

            self.set_storage_u64(contract, k_from, from_bal - amount);
            self.set_storage_u64(contract, k_to, to_bal.saturating_add(amount));

            return Ok(vec![Event {
                kind: "dahb30v2_transfer".to_string(),
                slot: None,
                from: Address(from32),
                to: Address(to32),
                value: amount,
            }]);
        }

        Ok(vec![])
    }

    // =========================
    // Apply tx (Native + DAHB30)
    // =========================
    pub fn apply_tx(&mut self, tx: &Transaction, tx_hash: Hash) -> Result<(Receipt, u64), String> {
        let fee = tx.max_fee();
        let need = tx.amount.saturating_add(fee);

        let from_bal = self.get_balance(&tx.from);
        if from_bal < need {
            return Err("insufficient balance".into());
        }

        // deduct amount + fee
        self.set_balance(tx.from, from_bal - need);

        // native transfer
        if tx.amount > 0 {
            let to_bal = self.get_balance(&tx.to);
            self.set_balance(tx.to, to_bal.saturating_add(tx.amount));
        }

        // nonce++
        let nonce = self.get_nonce(&tx.from);
        self.set_nonce(tx.from, nonce + 1);

        let mut events: Vec<Event> = Vec::new();

        if tx.amount > 0 {
            events.push(Event {
                kind: "native_transfer".to_string(),
                slot: None,
                from: tx.from,
                to: tx.to,
                value: tx.amount,
            });
        }

        // token exec
        if !tx.data.is_empty() {
            match self.try_apply_dahb30(tx.to, tx) {
                Ok(mut evs) => events.append(&mut evs),
                Err(_) => {
                    let receipt = Receipt {
                        tx_hash,
                        gas_used: tx.gas_limit,
                        fee_paid: fee,
                        success: false,
                        return_data: Vec::new(),
                        events: Vec::new(),
                    };
                    return Ok((receipt, fee));
                }
            }
        }

        let receipt = Receipt {
            tx_hash,
            gas_used: tx.gas_limit,
            fee_paid: fee,
            success: true,
            return_data: Vec::new(),
            events,
        };

        Ok((receipt, fee))
    }

    // =========================
    // Commit overlay → base state
    // =========================
    pub fn commit(self, base: &State) {
        for (a, b) in self.balances {
            base.set_balance(&a, b);
        }
        for (a, n) in self.nonces {
            base.set_nonce(&a, n);
        }
        for (slot, v) in self.storage_u64 {
            base.set_storage_u64(&slot.owner, &slot.key, v);
        }
        base.flush();
    }

    pub fn state_root(&self) -> Hash {
        self.base.state_root()
    }
}
