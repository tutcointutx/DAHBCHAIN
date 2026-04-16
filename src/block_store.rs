// src/block_store.rs

use crate::types::{Block, Hash};
use sled::Db;

// -------------------------
// Keys
// -------------------------

// BLK + height(u64) -> Block
fn k_block(height: u64) -> Vec<u8> {
    let mut v = b"BLK".to_vec();
    v.extend_from_slice(&height.to_le_bytes());
    v
}

// BLKH + hash(32) -> height(u64)
fn k_block_hash(hash: &Hash) -> Vec<u8> {
    let mut v = b"BLKH".to_vec();
    v.extend_from_slice(hash);
    v
}

// -------------------------
// BlockStore
// -------------------------

pub struct BlockStore {
    db: Db,
}

impl BlockStore {
    pub fn new(path: &str) -> Self {
        // تأكد من وجود فولدر مختلف لكل نود (داخل state_dir)
        let db = sled::open(path).expect("open block db");
        Self { db }
    }

    pub fn put_block(&self, height: u64, hash: &Hash, block: &Block) {
        let data = bincode::serialize(block).expect("serialize block");

        self.db.insert(k_block(height), data).unwrap();
        self.db
            .insert(k_block_hash(hash), &height.to_le_bytes())
            .unwrap();
    }

    pub fn get_block(&self, height: u64) -> Option<Block> {
        self.db
            .get(k_block(height))
            .unwrap()
            .map(|v| bincode::deserialize(&v).expect("deserialize block"))
    }

    pub fn get_height_by_hash(&self, hash: &Hash) -> Option<u64> {
        self.db.get(k_block_hash(hash)).unwrap().map(|v| {
            let mut b = [0u8; 8];
            b.copy_from_slice(&v[..8]);
            u64::from_le_bytes(b)
        })
    }

    pub fn flush(&self) {
        let _ = self.db.flush();
    }
}
