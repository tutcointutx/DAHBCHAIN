// src/consensus_v2_2.rs
// DAHB BFT Consensus v2.2.7 (STABLE: REBROADCAST + DUP COMMIT GUARD + CLEANUP)

use crate::block_builder::BlockBuilder;
use crate::block_codec::{block_to_json, json_to_block};
use crate::crypto::block_header_hash;
use crate::node::Node;
use crate::p2p::{send_msg, start_listener, P2PMsg};
use crate::types::{Address, Block};

use hex;
use k256::ecdsa::{signature::Signer, Signature, SigningKey};
use k256::elliptic_curve::sec1::ToEncodedPoint;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// ================= Types =================

#[derive(Clone)]
pub struct Validator {
    pub addr32: Address,
    pub p2p: String,
}

#[derive(Clone)]
pub struct ConsensusConfig {
    pub p2p_bind: String,
    pub me_p2p: String,
    pub peers: Vec<String>,
    pub validators: Vec<Validator>,
    pub validator_key_file: String,
}

#[derive(Default, Clone)]
struct HeightState {
    proposed_block: Option<Block>,
    proposed_hash: Option<String>,
    prevotes: HashSet<String>,
    precommits: HashSet<String>,
    committed: bool,
    precommit_sent: bool,

    // ✅ NEW: re-broadcast control
    last_broadcast_ts: u64,
}

pub struct Bft {
    cfg: ConsensusConfig,
    sk: SigningKey,
    my_addr: Address,
    heights: Mutex<HashMap<u64, HeightState>>,
}

// ================= Helpers =================

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn quorum(n: usize) -> usize {
    (2 * n / 3) + 1
}

fn proposer_index(height: u64, n: usize) -> usize {
    if n == 0 {
        0
    } else {
        ((height - 1) as usize) % n
    }
}

fn load_or_create_sk(path: &str) -> SigningKey {
    if Path::new(path).exists() {
        if let Ok(s) = fs::read_to_string(path) {
            if let Ok(b) = hex::decode(s.trim()) {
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

pub fn addr_from_sk(sk: &SigningKey) -> Address {
    let pk = sk.verifying_key().to_encoded_point(true);
    Address::from_pubkey_sec1(pk.as_bytes()).expect("addr_from_sk")
}

fn sign_vote(sk: &SigningKey, h: u64, bh: &str) -> String {
    let msg = format!("DAHB|{h}|{bh}");
    let sig: Signature = sk.sign(msg.as_bytes());
    hex::encode(sig.to_bytes())
}

// ================= Impl =================

impl Bft {
    pub fn new(cfg: ConsensusConfig) -> Arc<Self> {
        let sk = load_or_create_sk(&cfg.validator_key_file);
        let my_addr = addr_from_sk(&sk);

        Arc::new(Self {
            cfg,
            sk,
            my_addr,
            heights: Mutex::new(HashMap::new()),
        })
    }

    pub fn my_address(&self) -> Address {
        self.my_addr
    }

    fn is_validator(&self, addr: &str) -> bool {
        self.cfg
            .validators
            .iter()
            .any(|v| v.addr32.to_hex0x() == addr)
    }

    fn state(&self, h: u64) -> std::sync::MutexGuard<'_, HashMap<u64, HeightState>> {
        let mut g = self.heights.lock().unwrap();
        g.entry(h).or_default();
        g
    }

    pub fn start_p2p(self: &Arc<Self>, node: Arc<Mutex<Node>>) {
        let me = Arc::clone(self);
        start_listener(me.cfg.p2p_bind.clone(), move |_p, msg| {
            me.on_p2p(node.clone(), msg);
        });
    }

    fn broadcast(&self, msg: &P2PMsg) {
        for p in &self.cfg.peers {
            if let Err(e) = send_msg(p, msg) {
                eprintln!("❌ send_msg to {p} failed: {e}");
            }
        }
    }

    // ================= P2P =================

    fn on_p2p(&self, node: Arc<Mutex<Node>>, msg: P2PMsg) {
        match msg {
            // ---------- PROPOSE ----------
            P2PMsg::Propose {
                height,
                block_json,
                proposer,
                block_hash,
                ..
            } => {
                if !self.is_validator(&proposer) {
                    return;
                }

                let block = match json_to_block(&block_json) {
                    Ok(b) => b,
                    Err(_) => return,
                };

                let computed = format!("0x{}", hex::encode(block_header_hash(&block.header)));
                if computed != block_hash {
                    return;
                }

                let mut g = self.state(height);
                let st = g.get_mut(&height).unwrap();
                if st.proposed_block.is_some() {
                    return;
                }

                println!("📩 PROPOSE h={} from={}", height, proposer);

                st.proposed_block = Some(block);
                st.proposed_hash = Some(block_hash.clone());
                st.last_broadcast_ts = now_ts();

                // self prevote
                let me = self.my_addr.to_hex0x();
                st.prevotes.insert(me.clone());

                self.broadcast(&P2PMsg::Prevote {
                    height,
                    round: 0,
                    block_hash: block_hash.clone(),
                    voter: me,
                    sig_hex: sign_vote(&self.sk, height, &block_hash),
                });
            }

            // ---------- PREVOTE ----------
            P2PMsg::Prevote {
                height,
                block_hash,
                voter,
                ..
            } => {
                if !self.is_validator(&voter) {
                    return;
                }

                let mut g = self.state(height);
                let st = g.get_mut(&height).unwrap();
                if st.proposed_hash.as_deref() != Some(block_hash.as_str()) {
                    return;
                }

                if st.prevotes.insert(voter.clone()) {
                    println!("📩 PREVOTE h={} cnt={}", height, st.prevotes.len());
                }

                if !st.precommit_sent && st.prevotes.len() >= quorum(self.cfg.validators.len()) {
                    st.precommit_sent = true;

                    let me = self.my_addr.to_hex0x();
                    st.precommits.insert(me.clone());

                    self.broadcast(&P2PMsg::Precommit {
                        height,
                        round: 0,
                        block_hash: block_hash.clone(),
                        voter: me,
                        sig_hex: sign_vote(&self.sk, height, &block_hash),
                    });
                }
            }

            // ---------- PRECOMMIT ----------
            P2PMsg::Precommit {
                height,
                block_hash,
                voter,
                ..
            } => {
                if !self.is_validator(&voter) {
                    return;
                }

                let mut g = self.state(height);
                let st = g.get_mut(&height).unwrap();
                if st.committed {
                    return;
                }

                if st.precommits.insert(voter.clone()) {
                    println!("📩 PRECOMMIT h={} cnt={}", height, st.precommits.len());
                }

                if st.precommits.len() >= quorum(self.cfg.validators.len()) {
                    st.committed = true;
                    let block = st.proposed_block.take().unwrap();

                    println!("✅ COMMIT h={}", height);

                    // ✅ DO NOT commit locally here (prevents double-commit issues)
                    self.broadcast(&P2PMsg::Commit {
                        height,
                        round: 0,
                        block_json: block_to_json(&block),
                        block_hash,
                        voters: st.precommits.iter().cloned().collect(),
                    });
                }
            }

            // ---------- COMMIT ----------
            P2PMsg::Commit {
                height,
                block_json,
                block_hash,
                voters,
                ..
            } => {
                // quorum check
                if voters.iter().filter(|v| self.is_validator(v)).count()
                    < quorum(self.cfg.validators.len())
                {
                    return;
                }

                let block = match json_to_block(&block_json) {
                    Ok(b) => b,
                    Err(_) => return,
                };

                let computed = format!("0x{}", hex::encode(block_header_hash(&block.header)));
                if computed != block_hash {
                    return;
                }

                // ✅ apply only if it's the next expected height (ignore duplicates/stale)
                let mut n = node.lock().unwrap();
                let expected = n.height() + 1;
                if height != expected {
                    println!(
                        "⚠️ IGNORE COMMIT h={} (local height={}, expected={})",
                        height,
                        n.height(),
                        expected
                    );
                    return;
                }

                println!("✅ APPLY COMMIT h={}", height);
                n.commit_external_block(block);

                // 🧹 cleanup consensus state for this height
                self.heights.lock().unwrap().remove(&height);
            }

            _ => {}
        }
    }

    // ================= Tick =================
    pub fn tick(&self, node: Arc<Mutex<Node>>) {
        let (h, parent) = {
            let n = node.lock().unwrap();
            (n.height() + 1, n.parent_hash())
        };

        // only proposer proposes
        let idx = proposer_index(h, self.cfg.validators.len());
        if self.cfg.validators[idx].addr32 != self.my_addr {
            return;
        }

        // ✅ if already proposed for this height but not committed -> re-broadcast periodically
        {
            let mut g = self.heights.lock().unwrap();
            if let Some(st) = g.get_mut(&h) {
                if st.committed {
                    return;
                }
                if let (Some(block), Some(bh)) =
                    (st.proposed_block.clone(), st.proposed_hash.clone())
                {
                    let now = now_ts();
                    if now.saturating_sub(st.last_broadcast_ts) >= 2 {
                        st.last_broadcast_ts = now;

                        let me = self.my_addr.to_hex0x();
                        let sig = sign_vote(&self.sk, h, &bh);

                        println!("🔁 REBROADCAST PROPOSE h={} hash={}", h, bh);

                        self.broadcast(&P2PMsg::Propose {
                            height: h,
                            round: 0,
                            block_json: block_to_json(&block),
                            proposer: me.clone(),
                            sig_hex: sig.clone(),
                            block_hash: bh.clone(),
                        });

                        self.broadcast(&P2PMsg::Prevote {
                            height: h,
                            round: 0,
                            block_hash: bh,
                            voter: me,
                            sig_hex: sig,
                        });
                    }
                    return;
                }
            }
        }

        // build block ONCE
        let block = {
            let n = node.lock().unwrap();
            BlockBuilder::new(1024).build_block(
                &n.state,
                &n.txpool,
                parent,
                h,
                now_ts(),
                n.proposer_sk(),
                n.proposer_pubkey().clone(),
            )
        };

        let bh = format!("0x{}", hex::encode(block_header_hash(&block.header)));
        let me = self.my_addr.to_hex0x();
        let sig = sign_vote(&self.sk, h, &bh);

        // ✅ store proposed block/hash locally so prevotes won't be dropped
        {
            let mut g = self.heights.lock().unwrap();
            let st = g.entry(h).or_default();
            st.proposed_block = Some(block.clone());
            st.proposed_hash = Some(bh.clone());
            st.last_broadcast_ts = now_ts();

            // proposer must prevote (it won't receive its own propose)
            st.prevotes.insert(me.clone());
        }

        println!("🚀 PROPOSE h={} hash={}", h, bh);

        // broadcast PROPOSE
        self.broadcast(&P2PMsg::Propose {
            height: h,
            round: 0,
            block_json: block_to_json(&block),
            proposer: me.clone(),
            sig_hex: sig.clone(),
            block_hash: bh.clone(),
        });

        // broadcast PREVOTE (self prevote)
        self.broadcast(&P2PMsg::Prevote {
            height: h,
            round: 0,
            block_hash: bh,
            voter: me,
            sig_hex: sig,
        });
    }
}
