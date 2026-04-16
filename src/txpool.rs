// src/txpool.rs
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::types::{Hash, Transaction};

#[derive(Clone)]
pub struct TxPool {
    inner: Arc<Mutex<VecDeque<Transaction>>>,
}

impl TxPool {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// Push tx into mempool (no execution here)
    pub fn push(&self, tx: Transaction) {
        let mut g = self.inner.lock().unwrap();
        g.push_back(tx);
    }

    /// Alias used by Node
    pub fn add_tx(&self, tx: Transaction) {
        self.push(tx);
    }

    /// Peek up to `max` txs without removing them
    pub fn peek(&self, max: usize) -> Vec<Transaction> {
        let g = self.inner.lock().unwrap();
        g.iter().take(max).cloned().collect()
    }

    /// Remove tx by hash (after successful execution)
    pub fn remove(&self, tx_hash: &Hash) {
        let mut g = self.inner.lock().unwrap();
        g.retain(|tx| {
            let h = crate::crypto::tx_hash(tx);
            &h != tx_hash
        });
    }

    /// ❌ Deprecated (kept فقط لو فيه كود قديم)
    /// لا تستخدمها في DAHB30
    pub fn drain(&self) -> Vec<Transaction> {
        let mut g = self.inner.lock().unwrap();
        g.drain(..).collect()
    }

    /// Size (debug)
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().len()
    }
}
