// src/state.rs
use blake3::Hasher;
use sled::Db;

use crate::types::{Address, Hash, Receipt};

use std::fs;
use std::io;
use std::path::Path;

/// =======================
/// Genesis configuration
/// =======================
const GENESIS_SUPPLY: u64 = 1_000_000_000;
const GENESIS_ADDRESS_HEX: &str =
    "50bfd515ad736e34fe64d4cc647bf11690e152c9dc611dab8124875ce998dcb3";

const KEY_GENESIS_DONE: &[u8] = b"__GENESIS_DONE__";

// ✅ Chain head persistence (NOT execution state)
const KEY_CHAIN_HEIGHT: &[u8] = b"__CHAIN_HEIGHT__";
const KEY_CHAIN_HEAD: &[u8] = b"__CHAIN_HEAD__";

/// =======================
/// Helpers
/// =======================
fn u64_to_bytes(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

fn bytes_to_u64(b: &[u8]) -> u64 {
    if b.len() < 8 {
        0
    } else {
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&b[..8]);
        u64::from_le_bytes(buf)
    }
}

// ---- hashed keys ----
fn k_balance(a: &Address) -> Vec<u8> {
    let mut h = Hasher::new();
    h.update(b"BAL");
    h.update(&a.0);
    h.finalize().as_bytes().to_vec()
}

fn k_nonce(a: &Address) -> Vec<u8> {
    let mut h = Hasher::new();
    h.update(b"NONCE");
    h.update(&a.0);
    h.finalize().as_bytes().to_vec()
}

// ---- storage keys ----
// "STO" + owner32 + key32
fn k_storage(owner: &Address, key: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 + 32 + 32);
    out.extend_from_slice(b"STO");
    out.extend_from_slice(&owner.0);
    out.extend_from_slice(key);
    out
}

// ---- account index ----
// "ACCT" + addr32
fn k_account_index(a: &Address) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 32);
    out.extend_from_slice(b"ACCT");
    out.extend_from_slice(&a.0);
    out
}

fn parse_account_index_key(k: &[u8]) -> Option<Address> {
    if k.len() == 36 && &k[..4] == b"ACCT" {
        let mut a = [0u8; 32];
        a.copy_from_slice(&k[4..]);
        Some(Address(a))
    } else {
        None
    }
}

// ---- receipt key ----
// "RCP" + txhash32
fn k_receipt(tx_hash: &Hash) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 + 32);
    out.extend_from_slice(b"RCP");
    out.extend_from_slice(tx_hash);
    out
}

/// =======================
/// State
/// =======================
pub struct State {
    db: Db,
    path: String,
}

impl State {
    pub fn new(path: &str) -> Self {
        let db = sled::open(path).expect("open state db");
        let s = Self {
            db,
            path: path.to_string(),
        };
        s.init_genesis();
        s
    }
    // =======================

    // ✅ Chain head (persistent)
    // =======================
    pub fn get_chain_height(&self) -> u64 {
        self.db
            .get(KEY_CHAIN_HEIGHT)
            .unwrap()
            .map(|v| bytes_to_u64(&v))
            .unwrap_or(0)
    }

    pub fn set_chain_height(&self, h: u64) {
        self.db.insert(KEY_CHAIN_HEIGHT, &u64_to_bytes(h)).unwrap();
    }

    pub fn get_chain_head(&self) -> Hash {
        self.db
            .get(KEY_CHAIN_HEAD)
            .unwrap()
            .map(|v| {
                let b = v.as_ref();
                let mut h = [0u8; 32];
                if b.len() == 32 {
                    h.copy_from_slice(b);
                }
                h
            })
            .unwrap_or([0u8; 32])
    }
    pub fn set_chain_head(&self, h: Hash) {
        self.db.insert(KEY_CHAIN_HEAD, h.to_vec()).unwrap();
    }

    fn mark_account(&self, a: &Address) {
        let _ = self.db.insert(k_account_index(a), &[1u8]);
    }

    pub fn credit(&self, addr: &Address, amount: u64) {
        let b = self.get_balance(addr);
        self.set_balance(addr, b.saturating_add(amount));
    }

    /// =======================
    /// Genesis
    /// =======================
    fn init_genesis(&self) {
        if self.db.get(KEY_GENESIS_DONE).unwrap().is_some() {
            return;
        }

        let addr = Address::from_hex(GENESIS_ADDRESS_HEX).expect("bad genesis address");
        self.set_balance(&addr, GENESIS_SUPPLY);
        self.set_nonce(&addr, 0);

        self.db.insert(KEY_GENESIS_DONE, &[1u8]).unwrap();
        self.flush();
    }

    /// =======================
    /// Balance / Nonce
    /// =======================
    pub fn get_balance(&self, a: &Address) -> u64 {
        self.db
            .get(k_balance(a))
            .unwrap()
            .map(|v| bytes_to_u64(&v))
            .unwrap_or(0)
    }

    pub fn set_balance(&self, a: &Address, v: u64) {
        self.mark_account(a);
        self.db.insert(k_balance(a), &u64_to_bytes(v)).unwrap();
    }

    pub fn get_nonce(&self, a: &Address) -> u64 {
        self.db
            .get(k_nonce(a))
            .unwrap()
            .map(|v| bytes_to_u64(&v))
            .unwrap_or(0)
    }

    pub fn set_nonce(&self, a: &Address, v: u64) {
        self.mark_account(a);
        self.db.insert(k_nonce(a), &u64_to_bytes(v)).unwrap();
    }

    /// =======================
    /// Storage
    /// =======================
    pub fn get_storage(&self, owner: &Address, key: &[u8; 32]) -> [u8; 32] {
        self.db
            .get(k_storage(owner, key))
            .unwrap()
            .map(|v| {
                let mut out = [0u8; 32];
                let b = v.as_ref();
                out[..b.len().min(32)].copy_from_slice(&b[..b.len().min(32)]);
                out
            })
            .unwrap_or([0u8; 32])
    }

    pub fn set_storage(&self, owner: &Address, key: &[u8; 32], val: &[u8; 32]) {
        self.mark_account(owner);
        self.db.insert(k_storage(owner, key), val).unwrap();
    }

    pub fn get_storage_u64(&self, owner: &Address, key: &[u8; 32]) -> u64 {
        bytes_to_u64(&self.get_storage(owner, key))
    }

    pub fn set_storage_u64(&self, owner: &Address, key: &[u8; 32], v: u64) {
        let mut buf = [0u8; 32];
        buf[..8].copy_from_slice(&v.to_le_bytes());
        self.set_storage(owner, key, &buf);
    }

    /// =======================
    /// Receipts
    /// =======================
    pub fn put_receipt(&self, r: &Receipt) {
        let key = k_receipt(&r.tx_hash);
        let val = serde_json::to_vec(r).unwrap();
        self.db.insert(key, val).unwrap();
    }

    pub fn get_receipt(&self, h: &Hash) -> Option<Receipt> {
        self.db
            .get(k_receipt(h))
            .unwrap()
            .map(|v| serde_json::from_slice(&v).unwrap())
    }

    /// =======================
    /// Accounts
    /// =======================
    pub fn all_known_accounts(&self) -> Vec<Address> {
        self.db
            .scan_prefix(b"ACCT")
            .filter_map(|kv| kv.ok().and_then(|(k, _)| parse_account_index_key(&k)))
            .collect()
    }

    /// =======================
    /// State Root
    /// =======================
    pub fn state_root(&self) -> Hash {
        let mut h = Hasher::new();
        h.update(b"DAHB_STATE_ROOT_V1");

        for item in self.db.iter() {
            let (k, v) = match item {
                Ok(x) => x,
                Err(_) => continue,
            };

            let kb = k.as_ref();
            if kb == KEY_GENESIS_DONE || kb.starts_with(b"ACCT") || kb.starts_with(b"RCP") {
                continue;
            }
            // chain head meta (NOT execution state)
            if kb == KEY_CHAIN_HEIGHT || kb == KEY_CHAIN_HEAD {
                continue;
            }

            h.update(&(kb.len() as u32).to_le_bytes());
            h.update(kb);
            h.update(&(v.len() as u32).to_le_bytes());
            h.update(&v);
        }

        *h.finalize().as_bytes()
    }

    /// =======================
    /// Snapshot
    /// =======================
    pub fn snapshot_to(&self, dst: &str) -> Result<(), String> {
        self.flush();
        let src = Path::new(&self.path);
        let dst = Path::new(dst);

        if dst.exists() {
            fs::remove_dir_all(dst).map_err(|e| e.to_string())?;
        }
        copy_dir_all(src, dst).map_err(|e| e.to_string())
    }

    pub fn flush(&self) {
        let _ = self.db.flush();
    }
}

/// =======================
/// Restore
/// =======================
pub fn restore_from_snapshot(state_path: &str, snap: &str) -> Result<(), String> {
    let dst = Path::new(state_path);
    let src = Path::new(snap);

    if dst.exists() {
        fs::remove_dir_all(dst).map_err(|e| e.to_string())?;
    }
    copy_dir_all(src, dst).map_err(|e| e.to_string())
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let from = e.path();
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}
