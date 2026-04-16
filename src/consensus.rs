// src/consensus.rs
// DAHB BFT Consensus (Tendermint-style MVP) — V2.1
// Propose -> Prevote -> Precommit -> Commit (2/3 finality)
// ✅ proposer rotation fixed
// ✅ BlockHeader fields fixed (tx_root + block_sig)
// ✅ stable JSON encode/decode
// ✅ start_p2p for Arc<Self>
// ✅ IMPORTANT: validator_sk.hex accepts 0x prefix + stable validator matching

use crate::block_builder::BlockBuilder;
use crate::crypto::block_header_hash;
use crate::node::Node;
use crate::p2p::{send_msg, start_listener, P2PMsg};
use crate::types::{Address, Block, BlockHeader};

use hex;
use k256::ecdsa::{signature::Signer, Signature, SigningKey};
use serde_json::json;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct Validator {
    pub addr32: Address, // 32 bytes address
    pub p2p: String,     // "IP:9000"
}

#[derive(Clone)]
pub struct ConsensusConfig {
    pub chain_id: u64,
    pub p2p_bind: String,           // "0.0.0.0:9000"
    pub me_p2p: String,             // my public "IP:9000"
    pub peers: Vec<String>,         // peer list (can include self; we skip it safely)
    pub validators: Vec<Validator>, // validators list
    pub block_time_secs: u64,
    pub validator_key_file: String, // "validator_sk.hex"
}

#[derive(Default)]
struct HeightState {
    round: u64,
    proposed_hash: Option<String>,
    proposed_block: Option<Block>,
    prevotes: HashMap<String, HashSet<String>>, // block_hash -> voters
    precommits: HashMap<String, HashSet<String>>, // block_hash -> voters
    committed: bool,
}

pub struct Bft {
    pub(crate) cfg: ConsensusConfig,
    sk: SigningKey,
    my_addr: Address,
    hs: Mutex<HeightState>,
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn quorum(n: usize) -> usize {
    ((2 * n) / 3) + 1
}

/// proposer rotation
/// height=1 -> idx 0
/// height=2 -> idx 1
/// height=3 -> idx 2
/// height=4 -> idx 0 ...
fn proposer_index(height: u64, n: usize) -> usize {
    if n == 0 {
        0
    } else if height <= 1 {
        0
    } else {
        ((height - 1) as usize) % n
    }
}

// ---- helpers: normalize hex strings (0x + lowercase) ----
fn norm_hex(s: &str) -> String {
    s.trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .to_ascii_lowercase()
}

fn load_or_create_validator_sk(path: &str) -> SigningKey {
    if Path::new(path).exists() {
        if let Ok(s) = fs::read_to_string(path) {
            let sk_hex = s.trim();
            let sk_hex = sk_hex.trim_start_matches("0x").trim_start_matches("0X"); // ✅ V2.1
            if let Ok(b) = hex::decode(sk_hex) {
                if b.len() == 32 {
                    if let Ok(sk) = SigningKey::from_slice(&b) {
                        return sk;
                    }
                }
            }
        }
    }

    let sk = SigningKey::random(&mut rand_core::OsRng);
    // write without 0x
    let _ = fs::write(path, hex::encode(sk.to_bytes()));
    sk
}

fn my_addr_from_sk(sk: &SigningKey) -> Address {
    let vk = sk.verifying_key();
    let pubkey = vk.to_encoded_point(true);
    Address::from_pubkey_sec1(pubkey.as_bytes()).expect("addr from pubkey")
}

fn sign_vote(sk: &SigningKey, height: u64, round: u64, block_hash_hex: &str) -> String {
    let msg = format!("DAHB|{height}|{round}|{block_hash_hex}");
    let sig: Signature = sk.sign(msg.as_bytes());
    hex::encode(sig.to_bytes())
}

// -------------------------
// JSON helpers (stable)
// -------------------------

fn block_to_json(b: &Block) -> serde_json::Value {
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
        "transactions": b.transactions.iter().map(|tx| {
            json!({
                "from": tx.from.to_hex0x(),
                "to": tx.to.to_hex0x(),
                "amount": tx.amount,
                "nonce": tx.nonce,
                "gas_limit": tx.gas_limit,
                "gas_price": tx.gas_price,
                "data": format!("0x{}", hex::encode(&tx.data)),
                "pubkey": format!("0x{}", hex::encode(&tx.pubkey)),
                "signature": format!("0x{}", hex::encode(&tx.signature)),
            })
        }).collect::<Vec<_>>(),
        "receipts": b.receipts.iter().map(|r| {
            json!({
                "tx_hash": format!("0x{}", hex::encode(r.tx_hash)),
                "gas_used": r.gas_used,
                "fee_paid": r.fee_paid,
                "success": r.success,
                "return_data": format!("0x{}", hex::encode(&r.return_data)),
            })
        }).collect::<Vec<_>>()
    })
}

fn hex32(s: &str, field: &str) -> Result<[u8; 32], String> {
    let raw = hex::decode(s.trim_start_matches("0x").trim_start_matches("0X"))
        .map_err(|_| format!("bad {field} hex"))?;
    if raw.len() != 32 {
        return Err(format!("{field} must be 32 bytes"));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&raw);
    Ok(out)
}

fn json_to_block(v: &serde_json::Value) -> Result<Block, String> {
    let h = &v["header"];

    let height = h["height"].as_u64().ok_or("bad header.height")?;
    let parent_hash = hex32(
        h["parent_hash"].as_str().ok_or("bad parent_hash")?,
        "parent_hash",
    )?;
    let state_root = hex32(
        h["state_root"].as_str().ok_or("bad state_root")?,
        "state_root",
    )?;

    let tx_root = match h.get("tx_root").and_then(|x| x.as_str()) {
        Some(s) => hex32(s, "tx_root")?,
        None => [0u8; 32],
    };

    let timestamp = h["timestamp"].as_u64().ok_or("bad timestamp")?;

    let proposer_pubkey = match h.get("proposer_pubkey").and_then(|x| x.as_str()) {
        Some(s) => hex::decode(s.trim_start_matches("0x").trim_start_matches("0X"))
            .map_err(|_| "bad proposer_pubkey")?,
        None => vec![],
    };

    let block_sig = match h.get("block_sig").and_then(|x| x.as_str()) {
        Some(s) => hex::decode(s.trim_start_matches("0x").trim_start_matches("0X"))
            .map_err(|_| "bad block_sig")?,
        None => vec![],
    };

    let mut txs = vec![];
    for t in v["transactions"]
        .as_array()
        .ok_or("bad transactions")?
        .iter()
    {
        txs.push(crate::types::Transaction::from_rpc(t).map_err(|e| e.to_string())?);
    }

    let receipts = vec![];

    let header = BlockHeader {
        height,
        parent_hash,
        state_root,
        tx_root,
        timestamp,
        proposer_pubkey,
        block_sig,
    };

    Ok(Block {
        header,
        transactions: txs,
        receipts,
    })
}

// -------------------------
// BFT impl
// -------------------------

impl Bft {
    pub fn new(cfg: ConsensusConfig) -> Self {
        let sk = load_or_create_validator_sk(&cfg.validator_key_file);
        let my_addr = my_addr_from_sk(&sk);

        // ✅ V2.1: warn early if my_addr isn't in validators.json
        let me_norm = norm_hex(&my_addr.to_hex0x());
        let in_set = cfg
            .validators
            .iter()
            .any(|v| norm_hex(&v.addr32.to_hex0x()) == me_norm);

        if !in_set {
            eprintln!(
                "⚠️  WARNING: my validator address {} is NOT found in validators.json. \
                Consensus will never reach quorum (no precommit/commit).",
                my_addr.to_hex0x()
            );
        }

        Self {
            cfg,
            sk,
            my_addr,
            hs: Mutex::new(HeightState::default()),
        }
    }

    pub fn my_address(&self) -> Address {
        self.my_addr
    }

    // IMPORTANT: keep Arc<Self> alive inside closure
    pub fn start_p2p(self: &Arc<Self>, node: Arc<Mutex<Node>>) {
        let bft = Arc::clone(self);
        let bind = bft.cfg.p2p_bind.clone();

        start_listener(bind, move |peer, msg| {
            bft.on_p2p(node.clone(), peer, msg);
        });
    }

    fn broadcast(&self, msg: &P2PMsg) {
        for p in &self.cfg.peers {
            if p == &self.cfg.me_p2p {
                continue;
            }
            let _ = send_msg(p, msg);
        }
    }

    fn is_validator(&self, addr_hex: &str) -> bool {
        let a = norm_hex(addr_hex);
        self.cfg
            .validators
            .iter()
            .any(|v| norm_hex(&v.addr32.to_hex0x()) == a)
    }

    fn on_p2p(&self, node: Arc<Mutex<Node>>, peer: String, msg: P2PMsg) {
        // log
        match &msg {
            P2PMsg::Propose { .. } => println!("📨 Propose from {peer}"),
            P2PMsg::Prevote { .. } => println!("🗳️ Prevote from {peer}"),
            P2PMsg::Precommit { .. } => println!("🔏 Precommit from {peer}"),
            P2PMsg::Commit { .. } => println!("⛓️ Commit from {peer}"),
            _ => {}
        }

        match msg {
            P2PMsg::Propose {
                height,
                round,
                block_json,
                proposer,
                sig_hex: _,
                block_hash,
            } => {
                if !self.is_validator(&proposer) {
                    return;
                }

                let mut hs = self.hs.lock().unwrap();
                if hs.committed {
                    return;
                }
                hs.round = round;
                hs.proposed_hash = Some(block_hash.clone());

                if let Ok(b) = json_to_block(&block_json) {
                    hs.proposed_block = Some(b);
                }
                drop(hs);

                // send prevote
                let voter = self.my_addr.to_hex0x();
                let sig_hex = sign_vote(&self.sk, height, round, &block_hash);
                let pv = P2PMsg::Prevote {
                    height,
                    round,
                    block_hash,
                    voter,
                    sig_hex,
                };
                self.broadcast(&pv);
            }

            P2PMsg::Prevote {
                height,
                round,
                block_hash,
                voter,
                sig_hex: _,
            } => {
                if !self.is_validator(&voter) {
                    return;
                }

                let mut hs = self.hs.lock().unwrap();
                hs.prevotes
                    .entry(block_hash.clone())
                    .or_default()
                    .insert(voter.clone());

                let q = quorum(self.cfg.validators.len());
                let have = hs
                    .prevotes
                    .get(&block_hash)
                    .map(|set| set.len())
                    .unwrap_or(0);

                if have >= q {
                    drop(hs);
                    let sig_hex = sign_vote(&self.sk, height, round, &block_hash);
                    let pc = P2PMsg::Precommit {
                        height,
                        round,
                        block_hash,
                        voter: self.my_addr.to_hex0x(),
                        sig_hex,
                    };
                    self.broadcast(&pc);
                }
            }

            P2PMsg::Precommit {
                height,
                round,
                block_hash,
                voter,
                sig_hex: _,
            } => {
                if !self.is_validator(&voter) {
                    return;
                }

                let mut hs = self.hs.lock().unwrap();
                hs.precommits
                    .entry(block_hash.clone())
                    .or_default()
                    .insert(voter.clone());

                let q = quorum(self.cfg.validators.len());
                let have = hs
                    .precommits
                    .get(&block_hash)
                    .map(|set| set.len())
                    .unwrap_or(0);

                if have >= q && !hs.committed {
                    let idx = proposer_index(height, self.cfg.validators.len());
                    let proposer_addr = self.cfg.validators[idx].addr32.to_hex0x();

                    if norm_hex(&self.my_addr.to_hex0x()) == norm_hex(&proposer_addr) {
                        if let Some(b) = hs.proposed_block.clone() {
                            let voters = hs
                                .precommits
                                .get(&block_hash)
                                .unwrap()
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>();

                            let commit = P2PMsg::Commit {
                                height,
                                round,
                                block_json: block_to_json(&b),
                                block_hash: block_hash.clone(),
                                voters,
                            };

                            hs.committed = true;
                            drop(hs);

                            self.broadcast(&commit);

                            let mut n = node.lock().unwrap();
                            n.commit_external_block(b);
                        }
                    }
                }
            }

            P2PMsg::Commit {
                height: _,
                round: _,
                block_json,
                block_hash: _,
                voters: _,
            } => {
                if let Ok(b) = json_to_block(&block_json) {
                    let mut hs = self.hs.lock().unwrap();
                    if hs.committed {
                        return;
                    }
                    hs.committed = true;
                    drop(hs);

                    let mut n = node.lock().unwrap();
                    n.commit_external_block(b);
                }
            }

            P2PMsg::Ping { .. } => {}
            P2PMsg::Pong { .. } => {}
        }
    }

    /// called periodically to propose next block if I'm proposer
    pub fn tick_bft(&self, node: &mut Node) {
        let height = node.height();
        let next_height = height.saturating_add(1);
        let round = 0u64;

        // reset HeightState for new height when previous committed
        {
            let mut hs = self.hs.lock().unwrap();
            if hs.committed {
                *hs = HeightState::default();
            }
        }

        let idx = proposer_index(next_height, self.cfg.validators.len());
        let proposer_addr = self.cfg.validators[idx].addr32.to_hex0x();

        if norm_hex(&self.my_addr.to_hex0x()) != norm_hex(&proposer_addr) {
            return;
        }

        let builder = BlockBuilder::new(1024);
        let ts = now_ts();

        let block = builder.build_block(
            &node.state,
            &node.txpool,
            node.parent_hash(),
            next_height,
            ts,
            node.proposer_sk(),
            node.proposer_pubkey().clone(),
        );

        let bh = block_header_hash(&block.header);
        let bh_hex = format!("0x{}", hex::encode(bh));

        {
            let mut hs = self.hs.lock().unwrap();
            hs.round = round;
            hs.proposed_hash = Some(bh_hex.clone());
            hs.proposed_block = Some(block.clone());
        }

        let sig_hex = sign_vote(&self.sk, next_height, round, &bh_hex);

        let msg = P2PMsg::Propose {
            height: next_height,
            round,
            block_json: block_to_json(&block),
            proposer: self.my_addr.to_hex0x(),
            sig_hex,
            block_hash: bh_hex,
        };

        self.broadcast(&msg);
    }
}
