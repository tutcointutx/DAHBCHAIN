// src/consensus_v2.rs
// DAHB BFT Consensus V2 (Tendermint-style MVP but state-machine based)
// هدف V2:
// - منع spam propose/prevote
// - height/round/step واضحين
// - timeout + round bump
// - quorum logic مضبوط
// - commit once per height (ثم ينتقل للي بعده)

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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Propose,
    Prevote,
    Precommit,
    Commit,
}

#[derive(Default)]
struct Votes {
    prevotes: HashMap<String, HashSet<String>>, // block_hash -> voters
    precommits: HashMap<String, HashSet<String>>, // block_hash -> voters
}

impl Votes {
    fn clear(&mut self) {
        self.prevotes.clear();
        self.precommits.clear();
    }
}

struct RoundState {
    height: u64, // next height we are working on
    round: u64,
    step: Step,

    proposed_hash: Option<String>,
    proposed_block: Option<Block>,

    // simplified lock (we allow unlocking on timeout)
    locked_hash: Option<String>,

    votes: Votes,

    // anti-spam flags
    sent_propose: bool,
    sent_prevote_for: Option<String>,
    sent_precommit_for: Option<String>,
    committed: bool,

    // timing
    step_started: Instant,
    last_propose_at: Option<Instant>,
}

impl RoundState {
    fn new(height: u64) -> Self {
        Self {
            height,
            round: 0,
            step: Step::Propose,
            proposed_hash: None,
            proposed_block: None,
            locked_hash: None,
            votes: Votes::default(),
            sent_propose: false,
            sent_prevote_for: None,
            sent_precommit_for: None,
            committed: false,
            step_started: Instant::now(),
            last_propose_at: None,
        }
    }

    fn reset_for_height(&mut self, height: u64) {
        *self = RoundState::new(height);
    }

    fn bump_round(&mut self) {
        self.round = self.round.saturating_add(1);
        self.step = Step::Propose;
        self.proposed_hash = None;
        self.proposed_block = None;
        self.votes.clear();

        self.sent_propose = false;
        self.sent_prevote_for = None;
        self.sent_precommit_for = None;

        // V2 simplification: unlock on round bump to avoid deadlock
        self.locked_hash = None;

        self.step_started = Instant::now();
    }
}

pub struct BftV2 {
    pub(crate) cfg: ConsensusConfig,
    sk: SigningKey,
    my_addr: Address,
    rs: Mutex<RoundState>,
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

fn proposer_index(height: u64, n: usize) -> usize {
    if n == 0 {
        0
    } else if height <= 1 {
        0
    } else {
        ((height - 1) as usize) % n
    }
}

fn load_or_create_validator_sk(path: &str) -> SigningKey {
    if Path::new(path).exists() {
        if let Ok(s) = fs::read_to_string(path) {
            let sk_hex = s.trim();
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
    let raw = hex::decode(s.trim_start_matches("0x")).map_err(|_| format!("bad {field} hex"))?;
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
        Some(s) => hex::decode(s.trim_start_matches("0x")).map_err(|_| "bad proposer_pubkey")?,
        None => vec![],
    };

    let block_sig = match h.get("block_sig").and_then(|x| x.as_str()) {
        Some(s) => hex::decode(s.trim_start_matches("0x")).map_err(|_| "bad block_sig")?,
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
// BFT V2
// -------------------------

impl BftV2 {
    pub fn new(cfg: ConsensusConfig, initial_height: u64) -> Self {
        let sk = load_or_create_validator_sk(&cfg.validator_key_file);
        let my_addr = my_addr_from_sk(&sk);

        Self {
            cfg,
            sk,
            my_addr,
            rs: Mutex::new(RoundState::new(initial_height)),
        }
    }

    pub fn my_address(&self) -> Address {
        self.my_addr
    }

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
        self.cfg
            .validators
            .iter()
            .any(|v| v.addr32.to_hex0x() == addr_hex)
    }

    fn proposer_addr_hex(&self, height: u64) -> String {
        let idx = proposer_index(height, self.cfg.validators.len());
        self.cfg.validators[idx].addr32.to_hex0x()
    }

    fn ensure_height_synced(&self, node: &Node, rs: &mut RoundState) {
        let node_h = node.height().saturating_add(1);
        if rs.height != node_h {
            rs.reset_for_height(node_h);
        }
    }

    fn maybe_timeout_bump_round(&self, rs: &mut RoundState) {
        // timeout بسيط: لو عدى 2x block_time بدون commit -> round++
        let timeout = Duration::from_secs(self.cfg.block_time_secs.saturating_mul(2).max(2));
        if rs.step_started.elapsed() >= timeout && !rs.committed {
            rs.bump_round();
        }
    }

    fn record_prevote(&self, rs: &mut RoundState, block_hash: &str, voter: &str) -> usize {
        rs.votes
            .prevotes
            .entry(block_hash.to_string())
            .or_default()
            .insert(voter.to_string());
        rs.votes
            .prevotes
            .get(block_hash)
            .map(|s| s.len())
            .unwrap_or(0)
    }

    fn record_precommit(&self, rs: &mut RoundState, block_hash: &str, voter: &str) -> usize {
        rs.votes
            .precommits
            .entry(block_hash.to_string())
            .or_default()
            .insert(voter.to_string());
        rs.votes
            .precommits
            .get(block_hash)
            .map(|s| s.len())
            .unwrap_or(0)
    }

    fn send_prevote_if_needed(
        &self,
        rs: &mut RoundState,
        height: u64,
        round: u64,
        block_hash: &str,
    ) {
        if rs.sent_prevote_for.as_deref() == Some(block_hash) {
            return;
        }
        rs.sent_prevote_for = Some(block_hash.to_string());

        let voter = self.my_addr.to_hex0x();
        let sig_hex = sign_vote(&self.sk, height, round, block_hash);

        let pv = P2PMsg::Prevote {
            height,
            round,
            block_hash: block_hash.to_string(),
            voter,
            sig_hex,
        };
        self.broadcast(&pv);
    }

    fn send_precommit_if_needed(
        &self,
        rs: &mut RoundState,
        height: u64,
        round: u64,
        block_hash: &str,
    ) {
        if rs.sent_precommit_for.as_deref() == Some(block_hash) {
            return;
        }
        rs.sent_precommit_for = Some(block_hash.to_string());

        let sig_hex = sign_vote(&self.sk, height, round, block_hash);
        let pc = P2PMsg::Precommit {
            height,
            round,
            block_hash: block_hash.to_string(),
            voter: self.my_addr.to_hex0x(),
            sig_hex,
        };
        self.broadcast(&pc);
    }

    fn try_commit_from_precommits(
        &self,
        node: &mut Node,
        rs: &mut RoundState,
        height: u64,
        round: u64,
        block_hash: &str,
    ) {
        if rs.committed {
            return;
        }

        let q = quorum(self.cfg.validators.len());
        let have = rs
            .votes
            .precommits
            .get(block_hash)
            .map(|s| s.len())
            .unwrap_or(0);

        if have < q {
            return;
        }

        // لازم يكون عندنا block
        let Some(b) = rs.proposed_block.clone() else {
            return;
        };

        // commit locally
        node.commit_external_block(b.clone());

        // broadcast commit (حتى لو مش proposer، عادي في الـ MVP)
        let voters = rs
            .votes
            .precommits
            .get(block_hash)
            .unwrap()
            .iter()
            .cloned()
            .collect::<Vec<_>>();

        let commit = P2PMsg::Commit {
            height,
            round,
            block_json: block_to_json(&b),
            block_hash: block_hash.to_string(),
            voters,
        };

        rs.committed = true;
        rs.step = Step::Commit;
        self.broadcast(&commit);
    }

    fn on_p2p(&self, node: Arc<Mutex<Node>>, peer: String, msg: P2PMsg) {
        // log مختصر
        match &msg {
            P2PMsg::Propose { .. } => println!("📨 Propose from {peer}"),
            P2PMsg::Prevote { .. } => println!("🗳️ Prevote from {peer}"),
            P2PMsg::Precommit { .. } => println!("🔏 Precommit from {peer}"),
            P2PMsg::Commit { .. } => println!("⛓️ Commit from {peer}"),
            _ => {}
        }

        // نقرأ node height بسرعة
        let node_h_next = {
            let n = node.lock().unwrap();
            n.height().saturating_add(1)
        };

        let mut rs = self.rs.lock().unwrap();
        if rs.height != node_h_next {
            rs.reset_for_height(node_h_next);
        }

        // timeout handler
        self.maybe_timeout_bump_round(&mut rs);

        match msg {
            P2PMsg::Propose {
                height,
                round,
                block_json,
                proposer,
                sig_hex: _,
                block_hash,
            } => {
                if height != rs.height {
                    return;
                }
                if round < rs.round {
                    return;
                }
                if !self.is_validator(&proposer) {
                    return;
                }

                // optional: enforce correct proposer
                let expected = self.proposer_addr_hex(height);
                if proposer != expected {
                    // ignore wrong proposer in V2
                    return;
                }

                // accept propose
                rs.round = round;
                rs.step = Step::Prevote;
                rs.step_started = Instant::now();

                rs.proposed_hash = Some(block_hash.clone());
                if let Ok(b) = json_to_block(&block_json) {
                    rs.proposed_block = Some(b);
                }

                // if locked exists and differs -> ignore propose (MVP)
                if let Some(lock) = rs.locked_hash.clone() {
                    if lock != block_hash {
                        return;
                    }
                }

                // send prevote once
                self.send_prevote_if_needed(&mut rs, height, round, &block_hash);
            }

            P2PMsg::Prevote {
                height,
                round,
                block_hash,
                voter,
                sig_hex: _,
            } => {
                if height != rs.height {
                    return;
                }
                if round != rs.round {
                    return;
                }
                if !self.is_validator(&voter) {
                    return;
                }

                let have = self.record_prevote(&mut rs, &block_hash, &voter);
                let q = quorum(self.cfg.validators.len());

                // if quorum prevote -> lock + precommit
                if have >= q {
                    rs.locked_hash = Some(block_hash.clone());
                    rs.step = Step::Precommit;
                    rs.step_started = Instant::now();
                    self.send_precommit_if_needed(&mut rs, height, round, &block_hash);
                }
            }

            P2PMsg::Precommit {
                height,
                round,
                block_hash,
                voter,
                sig_hex: _,
            } => {
                if height != rs.height {
                    return;
                }
                if round != rs.round {
                    return;
                }
                if !self.is_validator(&voter) {
                    return;
                }

                let _have = self.record_precommit(&mut rs, &block_hash, &voter);

                // لو عندنا block فعلاً و quorum تحقق -> commit
                drop(rs);
                let mut n = node.lock().unwrap();
                let mut rs = self.rs.lock().unwrap();

                // ensure still same height
                if height != rs.height || round != rs.round {
                    return;
                }

                self.try_commit_from_precommits(&mut n, &mut rs, height, round, &block_hash);

                // بعد commit: نجهز للـ height التالي (node.height() اتغير)
                if rs.committed {
                    let next = n.height().saturating_add(1);
                    rs.reset_for_height(next);
                }
            }

            P2PMsg::Commit {
                height,
                round,
                block_json,
                block_hash,
                voters: _,
            } => {
                if height != rs.height {
                    return;
                }
                if round < rs.round {
                    return;
                }

                if let Ok(b) = json_to_block(&block_json) {
                    drop(rs);
                    let mut n = node.lock().unwrap();
                    n.commit_external_block(b);

                    let mut rs = self.rs.lock().unwrap();
                    rs.committed = true;
                    rs.step = Step::Commit;

                    let next = n.height().saturating_add(1);
                    rs.reset_for_height(next);
                } else {
                    // لو parse فشل: ignore
                    let _ = block_hash;
                }
            }

            P2PMsg::Ping { .. } => {}
            P2PMsg::Pong { .. } => {}
        }
    }

    /// tick: يُنادى باستمرار من main loop
    pub fn tick_bft(&self, node: &mut Node) {
        let mut rs = self.rs.lock().unwrap();
        self.ensure_height_synced(node, &mut rs);
        self.maybe_timeout_bump_round(&mut rs);

        if rs.step != Step::Propose {
            return;
        }

        let height = rs.height;
        let round = rs.round;

        // proposer only
        let proposer = self.proposer_addr_hex(height);
        if self.my_addr.to_hex0x() != proposer {
            return;
        }

        // rate limit propose
        let min_gap = Duration::from_secs(self.cfg.block_time_secs.max(1));
        if let Some(last) = rs.last_propose_at {
            if last.elapsed() < min_gap {
                return;
            }
        }

        // do not re-propose in same round unless timeout bumped
        if rs.sent_propose {
            return;
        }

        // build + propose
        let builder = BlockBuilder::new(1024);
        let ts = now_ts();

        let block = builder.build_block(
            &node.state,
            &node.txpool,
            node.parent_hash(),
            height,
            ts,
            node.proposer_sk(),
            node.proposer_pubkey().clone(),
        );

        let bh = block_header_hash(&block.header);
        let bh_hex = format!("0x{}", hex::encode(bh));

        rs.proposed_hash = Some(bh_hex.clone());
        rs.proposed_block = Some(block.clone());
        rs.sent_propose = true;
        rs.last_propose_at = Some(Instant::now());
        rs.step_started = Instant::now();

        let sig_hex = sign_vote(&self.sk, height, round, &bh_hex);

        let msg = P2PMsg::Propose {
            height,
            round,
            block_json: block_to_json(&block),
            proposer: self.my_addr.to_hex0x(),
            sig_hex,
            block_hash: bh_hex.clone(),
        };

        self.broadcast(&msg);

        // proposer نفسه يبعت prevote لنفس البلوك (مرة واحدة)
        rs.step = Step::Prevote;
        self.send_prevote_if_needed(&mut rs, height, round, &bh_hex);
    }
}
