// src/block_codec.rs

use crate::types::{Block, BlockHeader};
use serde_json::json;

fn hex0x_to_bytes(s: &str) -> Result<Vec<u8>, String> {
    let ss = s.trim();
    let ss = ss.strip_prefix("0x").unwrap_or(ss);
    hex::decode(ss).map_err(|_| "bad hex".to_string())
}

fn hex0x_to_32(s: &str) -> Result<[u8; 32], String> {
    let v = hex0x_to_bytes(s)?;
    if v.len() != 32 {
        return Err("bad 32-byte hex".into());
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&v);
    Ok(out)
}

pub fn block_to_json(b: &Block) -> serde_json::Value {
    json!({
        "header": {
            "height": b.header.height,
            "parent_hash": format!("0x{}", hex::encode(b.header.parent_hash)),
            "state_root": format!("0x{}", hex::encode(b.header.state_root)),
            "tx_root": format!("0x{}", hex::encode(b.header.tx_root)),
            "timestamp": b.header.timestamp,
            "proposer_pubkey": format!("0x{}", hex::encode(&b.header.proposer_pubkey)),
            "block_sig": format!("0x{}", hex::encode(&b.header.block_sig)),
        },
        "transactions": b.transactions, // لو Transaction عندك Serialize شغال
        "receipts": b.receipts,         // لو Receipt عندك Serialize شغال
    })
}

pub fn json_to_block(v: &serde_json::Value) -> Result<Block, String> {
    let h = &v["header"];

    let height = h["height"].as_u64().ok_or("bad height")?;
    let parent_hash = hex0x_to_32(h["parent_hash"].as_str().ok_or("bad parent_hash")?)?;
    let state_root = hex0x_to_32(h["state_root"].as_str().ok_or("bad state_root")?)?;
    let tx_root = hex0x_to_32(h["tx_root"].as_str().ok_or("bad tx_root")?)?;

    let timestamp = h["timestamp"].as_u64().ok_or("bad timestamp")?;

    let proposer_pubkey =
        hex0x_to_bytes(h["proposer_pubkey"].as_str().ok_or("bad proposer_pubkey")?)?;
    let block_sig = hex0x_to_bytes(h["block_sig"].as_str().ok_or("bad block_sig")?)?;

    // لو عندك Transactions/Receipts بتتسيريالايز بالفعل:
    let transactions: Vec<crate::types::Transaction> =
        serde_json::from_value(v["transactions"].clone()).map_err(|e| format!("tx decode: {e}"))?;
    let receipts: Vec<crate::types::Receipt> =
        serde_json::from_value(v["receipts"].clone()).map_err(|e| format!("rcpt decode: {e}"))?;

    Ok(Block {
        header: BlockHeader {
            height,
            parent_hash,
            state_root,
            tx_root,
            timestamp,
            proposer_pubkey,
            block_sig,
        },
        transactions,
        receipts,
    })
}
