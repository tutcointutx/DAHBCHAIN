// src/types.rs
use blake3::Hasher;
use hex::{decode, encode};
use k256::ecdsa::VerifyingKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Hash = [u8; 32];

/// =====================
/// Address
/// =====================
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Address(pub [u8; 32]);

impl Address {
    pub fn from_hex(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let s = s.strip_prefix("0x").unwrap_or(s);
        let b = decode(s).map_err(|e| format!("bad hex: {e}"))?;
        if b.len() != 32 {
            return Err("address must be 32 bytes".into());
        }
        let mut a = [0u8; 32];
        a.copy_from_slice(&b);
        Ok(Address(a))
    }

    pub fn to_hex0x(&self) -> String {
        format!("0x{}", encode(self.0))
    }

    /// blake3(compressed secp256k1 pubkey) → 32 bytes
    pub fn from_pubkey_sec1(pubkey_sec1: &[u8]) -> Result<Self, String> {
        VerifyingKey::from_sec1_bytes(pubkey_sec1).map_err(|_| "bad pubkey")?;

        let mut h = Hasher::new();
        h.update(pubkey_sec1);
        Ok(Address(*h.finalize().as_bytes()))
    }
}

/// =====================
/// Transaction (DAHB canonical)
/// =====================
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub from: Address,
    pub to: Address,
    pub amount: u64,
    pub nonce: u64,

    // gas
    pub gas_limit: u64,
    pub gas_price: u64,

    // calldata
    pub data: Vec<u8>,

    // signature
    pub pubkey: Vec<u8>,    // compressed secp256k1 (33)
    pub signature: Vec<u8>, // 64 bytes
}

impl Transaction {
    pub fn max_fee(&self) -> u64 {
        self.gas_limit.saturating_mul(self.gas_price)
    }

    /// Bytes that are signed (MUST match wallet)
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&self.from.0);
        v.extend_from_slice(&self.to.0);
        v.extend_from_slice(&self.amount.to_le_bytes());
        v.extend_from_slice(&self.nonce.to_le_bytes());
        v.extend_from_slice(&self.gas_limit.to_le_bytes());
        v.extend_from_slice(&self.gas_price.to_le_bytes());
        v.extend_from_slice(&(self.data.len() as u64).to_le_bytes());
        v.extend_from_slice(&self.data);
        v
    }

    fn get_u64(v: &Value, k: &str, default: u64) -> u64 {
        v.get(k).and_then(|x| x.as_u64()).unwrap_or(default)
    }

    fn get_hex_bytes(v: &Value, k: &str) -> Result<Vec<u8>, String> {
        match v.get(k).and_then(|x| x.as_str()) {
            Some(s) => {
                let s = s.strip_prefix("0x").unwrap_or(s);
                decode(s).map_err(|e| format!("bad hex in {k}: {e}"))
            }
            None => Ok(Vec::new()),
        }
    }

    /// 🔥 FIX HERE
    pub fn from_rpc(v: &Value) -> Result<Self, String> {
        let from_s = v
            .get("from")
            .and_then(|x| x.as_str())
            .ok_or("from missing")?;
        let to_s = v.get("to").and_then(|x| x.as_str()).ok_or("to missing")?;

        let from = Address::from_hex(from_s)?;
        let to = Address::from_hex(to_s)?;

        let amount = Self::get_u64(v, "amount", 0);
        let nonce = Self::get_u64(v, "nonce", 0);
        let gas_limit = Self::get_u64(v, "gas_limit", 0);
        let gas_price = Self::get_u64(v, "gas_price", 0);

        // ✅ accept all calldata field names
        let data = if v.get("data").is_some() {
            Self::get_hex_bytes(v, "data")?
        } else if v.get("input").is_some() {
            Self::get_hex_bytes(v, "input")?
        } else if v.get("calldata").is_some() {
            Self::get_hex_bytes(v, "calldata")?
        } else {
            Self::get_hex_bytes(v, "data_hex")?
        };

        let pubkey = Self::get_hex_bytes(v, "pubkey_hex")?;
        let signature = Self::get_hex_bytes(v, "signature_hex")?;

        Ok(Transaction {
            from,
            to,
            amount,
            nonce,
            gas_limit,
            gas_price,
            data,
            pubkey,
            signature,
        })
    }

    pub fn require_sig_fields(&self) -> Result<(), String> {
        if self.pubkey.is_empty() {
            return Err("pubkey_hex missing".into());
        }
        if self.signature.is_empty() {
            return Err("signature_hex missing".into());
        }
        Ok(())
    }
}

/// =====================
/// Event
/// =====================
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub kind: String,
    pub from: Address,
    pub to: Address,
    pub value: u64,
    pub slot: Option<u64>,
}

/// =====================
/// Receipt
/// =====================
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub tx_hash: Hash,
    pub gas_used: u64,
    pub fee_paid: u64,
    pub success: bool,
    pub return_data: Vec<u8>,
    pub events: Vec<Event>,
}
/// =====================
/// Block Header
/// =====================
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockHeader {
    pub parent_hash: Hash,
    pub state_root: Hash,
    pub tx_root: Hash,

    pub height: u64,
    pub timestamp: u64,

    // consensus
    pub proposer_pubkey: Vec<u8>, // compressed secp256k1 (33)
    pub block_sig: Vec<u8>,       // 64 bytes
}

/// =====================
/// Block
/// =====================
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    pub header: BlockHeader,
    pub transactions: Vec<Transaction>,
    pub receipts: Vec<Receipt>,
}
