// src/faucet.rs
// DAHB Faucet – Secure v1 & v2

use crate::types::Address;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

// =========================
// Faucet v1 (simple limits)
// =========================
#[derive(Clone)]
pub struct FaucetConfigV1 {
    pub max_amount: u64,
}

impl Default for FaucetConfigV1 {
    fn default() -> Self {
        Self { max_amount: 100 }
    }
}

pub struct FaucetV1 {
    cfg: FaucetConfigV1,
}

impl FaucetV1 {
    pub fn new(cfg: FaucetConfigV1) -> Self {
        Self { cfg }
    }

    pub fn fund<F>(
        &self,
        addr: Address,
        amount: u64,
        mut credit: F,
    ) -> Result<serde_json::Value, String>
    where
        F: FnMut(Address, u64),
    {
        if amount == 0 || amount > self.cfg.max_amount {
            return Err("amount exceeds faucet limit".into());
        }

        credit(addr, amount);

        Ok(serde_json::json!({
            "address": addr.to_hex0x(),
            "amount": amount,
            "faucet": "v1",
            "status": "ok"
        }))
    }
}

// =========================
// Faucet v2 (IP + nonce)
// =========================
#[derive(Clone)]
pub struct FaucetConfigV2 {
    pub max_amount: u64,
    pub cooldown_sec: u64,
}

impl Default for FaucetConfigV2 {
    fn default() -> Self {
        Self {
            max_amount: 50,
            cooldown_sec: 60,
        }
    }
}

pub struct FaucetV2 {
    cfg: FaucetConfigV2,
    last_call: HashMap<String, u64>,
}

impl FaucetV2 {
    pub fn new(cfg: FaucetConfigV2) -> Self {
        Self {
            cfg,
            last_call: HashMap::new(),
        }
    }

    pub fn challenge(&self, ip: &str) -> serde_json::Value {
        serde_json::json!({
            "ip": ip,
            "nonce": now(),
            "message": "use nonce in dahb_faucet_v2"
        })
    }

    pub fn fund<F>(
        &mut self,
        ip: &str,
        addr: Address,
        amount: u64,
        nonce: Option<&str>,
        mut credit: F,
    ) -> Result<serde_json::Value, String>
    where
        F: FnMut(Address, u64),
    {
        if amount == 0 || amount > self.cfg.max_amount {
            return Err("amount exceeds faucet v2 limit".into());
        }

        let ts = now();
        if let Some(last) = self.last_call.get(ip) {
            if ts - *last < self.cfg.cooldown_sec {
                return Err("cooldown active".into());
            }
        }

        if nonce.is_none() {
            return Err("missing nonce".into());
        }

        self.last_call.insert(ip.to_string(), ts);
        credit(addr, amount);

        Ok(serde_json::json!({
            "address": addr.to_hex0x(),
            "amount": amount,
            "faucet": "v2",
            "status": "ok"
        }))
    }
}
