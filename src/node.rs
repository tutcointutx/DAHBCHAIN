// src/node.rs

use crate::block_builder::BlockBuilder;
use crate::block_store::BlockStore;
use crate::crypto::{block_header_hash, generate_keypair, tx_hash};
use crate::state::State;
use crate::txpool::TxPool;
use crate::types::{Address, Block, Hash, Receipt, Transaction};

use k256::ecdsa::{signature::Verifier, Signature, SigningKey, VerifyingKey};
use k256::elliptic_curve::sec1::ToEncodedPoint;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

// =========================
// Proposer key (persistent)
// =========================
const PROPOSER_KEY_FILE: &str = "proposer_keypair.hex";

pub struct Node {
    pub(crate) state: State,
    pub(crate) txpool: TxPool,
    pub(crate) blocks: BlockStore,

    height: u64,
    parent_hash: Hash,

    proposer_sk: SigningKey,
    proposer_pubkey: Vec<u8>, // compressed (33 bytes)

    // =========================
    // Tx index (hash -> tx)
    // =========================
    pub(crate) tx_index: HashMap<Hash, Transaction>,
}

impl Node {
    // =========================
    // Constructor
    // =========================

    pub(crate) fn set_head(&mut self, h: u64, hash: Hash) {
        self.height = h;
        self.parent_hash = hash;
    }

    pub fn new(state: State, txpool: TxPool, state_dir: &str) -> Self {
        let (sk, pk) = load_or_create_proposer(PROPOSER_KEY_FILE);

        // ✅ block DB inside STATE_DIR (per-node, no conflict)
        let block_db_path = format!("{}/blocks_db", state_dir);
        let blocks = BlockStore::new(&block_db_path);

        let height = state.get_chain_height();
        let parent_hash = state.get_chain_head();

        Self {
            state,
            txpool,
            blocks,
            height,
            parent_hash,
            proposer_sk: sk,
            proposer_pubkey: pk,
            tx_index: HashMap::new(),
        }
    }

    // =========================
    // Getters (used by consensus)
    // =========================
    pub fn height(&self) -> u64 {
        self.height
    }

    pub fn parent_hash(&self) -> Hash {
        self.parent_hash
    }

    pub(crate) fn proposer_sk(&self) -> &SigningKey {
        &self.proposer_sk
    }

    pub(crate) fn proposer_pubkey(&self) -> &Vec<u8> {
        &self.proposer_pubkey
    }

    // =========================
    // Faucet / balance
    // =========================
    pub fn faucet_credit(&mut self, to: Address, amount: u64) {
        let b = self.state.get_balance(&to);
        self.state.set_balance(&to, b.saturating_add(amount));
    }

    pub fn get_balance(&self, a: &Address) -> u64 {
        self.state.get_balance(a)
    }

    pub fn get_nonce(&self, a: &Address) -> u64 {
        self.state.get_nonce(a)
    }

    pub fn get_receipt(&self, h: &Hash) -> Option<Receipt> {
        self.state.get_receipt(h)
    }

    // =========================
    // Block / Tx readers
    // =========================
    pub fn get_block_by_number(&self, height: u64) -> Option<Block> {
        self.blocks.get_block(height)
    }

    pub fn get_tx(&self, h: &Hash) -> Option<&Transaction> {
        self.tx_index.get(h)
    }

    // =========================
    // Commit block from consensus
    // =========================
    pub fn commit_external_block(&mut self, block: Block) {
        let next_height = block.header.height;

        if next_height != self.height + 1 {
            eprintln!(
                "commit_external_block: bad height {}, expected {}",
                next_height,
                self.height + 1
            );
            return;
        }

        let hash = block_header_hash(&block.header);

        self.blocks.put_block(next_height, &hash, &block);
        self.blocks.flush();

        for tx in &block.transactions {
            let th = tx_hash(tx);
            self.tx_index.insert(th, tx.clone());
        }

        for r in &block.receipts {
            self.state.put_receipt(r);
        }

        self.height = next_height;
        self.parent_hash = hash;

        self.state.set_chain_height(self.height);
        self.state.set_chain_head(self.parent_hash);
        self.state.flush();
    }

    // =========================
    // Tx validation
    // =========================
    fn verify_tx_sig(tx: &Transaction) -> Result<(), String> {
        tx.require_sig_fields()?;

        let vk = VerifyingKey::from_sec1_bytes(&tx.pubkey).map_err(|_| "bad pubkey")?;

        let derived = Address::from_pubkey_sec1(&tx.pubkey)?;
        if derived != tx.from {
            return Err("from != pubkey".into());
        }

        let sig = Signature::from_slice(&tx.signature).map_err(|_| "bad sig")?;

        vk.verify(&tx.signing_bytes(), &sig)
            .map_err(|_| "sig verify failed")?;

        Ok(())
    }

    pub fn add_tx(&mut self, tx: Transaction) -> bool {
        if Self::verify_tx_sig(&tx).is_err() {
            return false;
        }

        if self.state.get_nonce(&tx.from) != tx.nonce {
            return false;
        }

        let need = tx.amount.saturating_add(tx.max_fee());
        if self.state.get_balance(&tx.from) < need {
            return false;
        }

        self.txpool.add_tx(tx);
        true
    }

    // =========================
    // Solo block production (DEV only)
    // =========================
    pub fn tick(&mut self, timestamp: u64) {
        let builder = BlockBuilder::new(1024);

        let next_height = self.height + 1;
        let parent = self.parent_hash;

        let block = builder.build_block(
            &self.state,
            &self.txpool,
            parent,
            next_height,
            timestamp,
            &self.proposer_sk,
            self.proposer_pubkey.clone(),
        );

        let hash = block_header_hash(&block.header);

        self.blocks.put_block(next_height, &hash, &block);
        self.blocks.flush();

        for tx in &block.transactions {
            let th = tx_hash(tx);
            self.tx_index.insert(th, tx.clone());
        }

        for r in &block.receipts {
            self.state.put_receipt(r);
        }

        self.height = next_height;
        self.parent_hash = hash;

        self.state.set_chain_height(self.height);
        self.state.set_chain_head(self.parent_hash);
        self.state.flush();
    }
}

// ============================
// Proposer key persistence
// ============================
fn load_or_create_proposer(path: &str) -> (SigningKey, Vec<u8>) {
    if Path::new(path).exists() {
        if let Ok(s) = fs::read_to_string(path) {
            let mut lines = s.lines();
            let sk_hex = lines.next().unwrap_or("").trim();
            let pk_hex = lines.next().unwrap_or("").trim();

            if let (Ok(sk_bytes), Ok(pk_bytes)) = (hex::decode(sk_hex), hex::decode(pk_hex)) {
                if sk_bytes.len() == 32 && pk_bytes.len() == 33 {
                    if let Ok(sk) = SigningKey::from_slice(&sk_bytes) {
                        return (sk, pk_bytes);
                    }
                }
            }
        }
    }

    let (sk, vk) = generate_keypair();
    let pk = vk.to_encoded_point(true).as_bytes().to_vec();

    let _ = fs::write(
        path,
        format!("{}\n{}\n", hex::encode(sk.to_bytes()), hex::encode(&pk)),
    );

    (sk, pk)
}
