// src/genesis_lock.rs
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenesisLock {
    pub chain_id: String,
    pub validators_sha256: String,
    pub created_at_unix: u64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// Ensures all nodes are on the same network.
/// - chain_id must match
/// - validators.json sha256 must match
/// Writes/reads a json lock file (genesis.lock) under data_dir.
pub fn ensure_genesis_lock(
    data_dir: &str,
    chain_id: &str,
    validators_file: &str,
) -> Result<(), String> {
    let data_dir = PathBuf::from(data_dir);
    if !data_dir.exists() {
        fs::create_dir_all(&data_dir).map_err(|e| format!("create data_dir: {e}"))?;
    }

    let lock_path = data_dir.join("genesis.lock");
    let vbytes =
        fs::read(validators_file).map_err(|e| format!("read validators_file: {e}"))?;
    let vhash = sha256_hex(&vbytes);

    // If no lock exists → create it (first boot of this node)
    if !lock_path.exists() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| format!("time: {e}"))?
            .as_secs();

        let lock = GenesisLock {
            chain_id: chain_id.to_string(),
            validators_sha256: vhash,
            created_at_unix: now,
        };

        let s = serde_json::to_string_pretty(&lock).map_err(|e| format!("json: {e}"))?;
        fs::write(&lock_path, s).map_err(|e| format!("write genesis.lock: {e}"))?;
        return Ok(());
    }

    // lock exists → must match
    let s = fs::read_to_string(&lock_path).map_err(|e| format!("read genesis.lock: {e}"))?;
    let lock: GenesisLock = serde_json::from_str(&s).map_err(|e| format!("parse genesis.lock: {e}"))?;

    if lock.chain_id != chain_id {
        return Err(format!(
            "GENESIS LOCK mismatch: chain_id lock={} != env={}",
            lock.chain_id, chain_id
        ));
    }

    if lock.validators_sha256 != vhash {
        return Err(format!(
            "GENESIS LOCK mismatch: validators_sha256 lock={} != local={}",
            lock.validators_sha256, vhash
        ));
    }

    Ok(())
}
