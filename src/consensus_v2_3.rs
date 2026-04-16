// src/consensus_v2_3.rs
// DAHB BFT Consensus v2.3.2 (WIRE-COMPATIBLE, SAFE, TUNED)
//
// ✅ Round + Timeout (wire-safe)
// ✅ Grace window to avoid "false timeouts"
// ✅ Vote Signature Verification (PROPOSE / PREVOTE / PRECOMMIT)
// ✅ Light Slashing (double-sign jail) — never jails self
// ✅ Dynamic Validators via validators_dynamic.json (fork-ready)
// ✅ Rebroadcast protection (less spam)
// ✅ Commit applied in Commit handler (duplicate-safe)
// ✅ RPC helpers for DahbScan: validators / jailed / consensus state
//
// ✅ PROD FIXES (IMPORTANT):
// ✅ Anti-double vote cache pruning + correct clearing on round/height transitions
// ✅ Deadlock breaker that resets round state safely (round resets to 0)
// ✅ Prevent “stuck round spam” after resync/restart (cleans local caches safely)

use crate::block_builder::BlockBuilder;
use crate::block_codec::{block_to_json, json_to_block};
use crate::crypto::block_header_hash;
use crate::node::Node;
use crate::p2p::{send_msg, start_listener, P2PMsg};
use crate::types::{Address, Block};

use hex;
use k256::ecdsa::{
    signature::{Signer, Verifier},
    Signature, SigningKey, VerifyingKey,
};
use k256::elliptic_curve::sec1::ToEncodedPoint;

use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// =====================
// Security knobs
// =====================

const VERIFY_VOTES: bool = true;

// ✅ VPS-friendly
const ROUND_TIMEOUT_MS: u64 = 6500;

// ✅ less spam
const REBROADCAST_INTERVAL_MS: u64 = 2500;
const MAX_REBROADCASTS_PER_ROUND: u32 = 1;

// Light slashing jail length (heights)
const JAIL_LEN: u64 = 200;

// Dynamic validators fork height
const DYNAMIC_VALIDATORS_FORK_HEIGHT: u64 = 3900;
const DYNAMIC_VALIDATORS_FILE: &str = "validators_dynamic.json";

// =====================
// Liveness knobs (PROD)
// =====================

// if one height gets too many rounds -> reset safely
const MAX_ROUNDS_BEFORE_DEADLOCK_RESET: u64 = 25;

// keep anti-double cache small
const ANTI_DOUBLE_PRUNE_BELOW_HEIGHTS: u64 = 2;

// =====================
// Types
// =====================

#[derive(Clone, Serialize, Deserialize)]
pub struct Validator {
    pub addr32: Address,
    pub p2p: String,
    pub pubkey33: Vec<u8>, // compressed 33 bytes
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
struct RoundState {
    proposed_block: Option<Block>,
    proposed_hash: Option<String>,

    prevotes: HashSet<String>,
    precommits: HashSet<String>,

    // double-sign tracking: voter -> block_hash
    seen_prevotes: HashMap<String, String>,
    seen_precommits: HashMap<String, String>,

    precommit_sent: bool,
    committed: bool,

    // rebroadcast guard
    last_broadcast_ms: u64,
    rebroadcasts: u32,

    // grace only once per round
    grace_used: bool,
}

#[derive(Default, Clone)]
struct HeightState {
    current_round: u64,
    last_progress_ms: u64,
    rounds: HashMap<u64, RoundState>,
}

// Anti-double vote (prevents accidental duplicate self vote in same height+round)
#[derive(Default, Clone)]
struct AntiDoubleVote {
    prevote_sent: HashSet<(u64, u64)>,
    precommit_sent: HashSet<(u64, u64)>,
}

impl AntiDoubleVote {
    fn prune_below_height(&mut self, min_height: u64) {
        self.prevote_sent.retain(|(h, _)| *h >= min_height);
        self.precommit_sent.retain(|(h, _)| *h >= min_height);
    }

    fn clear_height(&mut self, height: u64) {
        self.prevote_sent.retain(|(h, _)| *h != height);
        self.precommit_sent.retain(|(h, _)| *h != height);
    }

    fn clear_height_upto_round(&mut self, height: u64, upto_round_inclusive: u64) {
        self.prevote_sent
            .retain(|(h, r)| !(*h == height && *r <= upto_round_inclusive));
        self.precommit_sent
            .retain(|(h, r)| !(*h == height && *r <= upto_round_inclusive));
    }
}

pub struct Bft {
    cfg: ConsensusConfig,
    sk: SigningKey,
    my_addr: Address,

    heights: Mutex<HashMap<u64, HeightState>>,
    jail: Mutex<HashMap<String, u64>>, // voter -> jailed_until_height

    anti_double_vote: Mutex<AntiDoubleVote>,
}

// =====================
// Helpers
// =====================

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn quorum(n: usize) -> usize {
    (2 * n / 3) + 1
}

fn proposer_index(height: u64, round: u64, n: usize) -> usize {
    if n == 0 {
        0
    } else {
        (((height.saturating_sub(1)) + round) as usize) % n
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

    let sk = SigningKey::random(&mut OsRng);
    let _ = fs::write(path, hex::encode(sk.to_bytes()));
    sk
}

pub fn addr_from_sk(sk: &SigningKey) -> Address {
    let pk = sk.verifying_key().to_encoded_point(true);
    Address::from_pubkey_sec1(pk.as_bytes()).expect("addr_from_sk")
}

// include kind + round -> prevents replay across rounds/phases
fn vote_msg(kind: &str, h: u64, r: u64, bh: &str) -> Vec<u8> {
    format!("DAHB|{kind}|{h}|{r}|{bh}").into_bytes()
}

fn sign_vote(sk: &SigningKey, kind: &str, h: u64, r: u64, bh: &str) -> String {
    let sig: Signature = sk.sign(vote_msg(kind, h, r, bh).as_slice());
    hex::encode(sig.to_bytes())
}

fn verify_vote_sig(
    vk: &VerifyingKey,
    kind: &str,
    h: u64,
    r: u64,
    bh: &str,
    sig_hex: &str,
) -> bool {
    let Ok(sig_bytes) = hex::decode(sig_hex) else { return false };
    let Ok(sig) = Signature::from_slice(&sig_bytes) else { return false };
    vk.verify(vote_msg(kind, h, r, bh).as_slice(), &sig).is_ok()
}

// =====================
// Impl
// =====================

impl Bft {
    pub fn new(cfg: ConsensusConfig) -> Arc<Self> {
        let sk = load_or_create_sk(&cfg.validator_key_file);
        let my_addr = addr_from_sk(&sk);

        Arc::new(Self {
            cfg,
            sk,
            my_addr,
            heights: Mutex::new(HashMap::new()),
            jail: Mutex::new(HashMap::new()),
            anti_double_vote: Mutex::new(AntiDoubleVote::default()),
        })
    }

    pub fn my_address(&self) -> Address {
        self.my_addr
    }

    pub fn start_p2p(self: &Arc<Self>, node: Arc<Mutex<Node>>) {
        let me = Arc::clone(self);
        start_listener(me.cfg.p2p_bind.clone(), move |_peer, msg| {
            me.on_p2p(node.clone(), msg);
        });
    }

    fn broadcast(&self, msg: &P2PMsg) {
        for p in &self.cfg.peers {
            let _ = send_msg(p, msg);
        }
    }

    // =====================
    // Validator helpers
    // =====================

    fn validators_for_height(&self, height: u64) -> Vec<Validator> {
        if height < DYNAMIC_VALIDATORS_FORK_HEIGHT {
            return self.cfg.validators.clone();
        }

        if let Ok(s) = fs::read_to_string(DYNAMIC_VALIDATORS_FILE) {
            if let Ok(v) = serde_json::from_str::<Vec<Validator>>(&s) {
                if !v.is_empty() && v.iter().all(|x| x.pubkey33.len() == 33) {
                    return v;
                }
            }
        }

        self.cfg.validators.clone()
    }

    fn is_validator(&self, validators: &[Validator], addr_hex0x: &str) -> bool {
        validators.iter().any(|v| v.addr32.to_hex0x() == addr_hex0x)
    }

    fn validator_vk(&self, validators: &[Validator], addr_hex0x: &str) -> Option<VerifyingKey> {
        let v = validators
            .iter()
            .find(|v| v.addr32.to_hex0x() == addr_hex0x)?;
        VerifyingKey::from_sec1_bytes(&v.pubkey33).ok()
    }

    // =====================
    // Jail (slashing)
    // =====================

    fn is_jailed(&self, addr_hex0x: &str, height: u64) -> bool {
        self.jail
            .lock()
            .unwrap()
            .get(addr_hex0x)
            .copied()
            .unwrap_or(0)
            >= height
    }

    fn jail_addr(&self, addr_hex0x: &str, height: u64, reason: &str) {
        let mut j = self.jail.lock().unwrap();

        // ✅ APPLY JAIL FROM NEXT HEIGHT
        let apply_from = height + 1;
        let until = apply_from + JAIL_LEN;

        let prev = j.get(addr_hex0x).copied().unwrap_or(0);
        if until > prev {
            j.insert(addr_hex0x.to_string(), until);
            eprintln!(
                "⛔ JAIL {} from_h={} until_h={} ({})",
                addr_hex0x, apply_from, until, reason
            );
        }
    }

    fn cleanup_jail(&self, current_height: u64) {
        let mut j = self.jail.lock().unwrap();
        j.retain(|addr, until| {
            if *until < current_height {
                println!("🔓 AUTO-UNJAIL {}", addr);
                false
            } else {
                true
            }
        });
    }

    // =====================
    // State helpers
    // =====================

    fn ensure_height_state(&self, height: u64) {
        let mut g = self.heights.lock().unwrap();
        g.entry(height).or_insert_with(|| HeightState {
            current_round: 0,
            last_progress_ms: now_ms(),
            rounds: HashMap::new(),
        });
    }

    fn touch_progress(&self, height: u64) {
        let mut g = self.heights.lock().unwrap();
        if let Some(hs) = g.get_mut(&height) {
            hs.last_progress_ms = now_ms();
        }
    }

    fn current_round(&self, height: u64) -> u64 {
        let mut g = self.heights.lock().unwrap();
        g.entry(height).or_default().current_round
    }

    fn ensure_round_state<F>(&self, height: u64, round: u64, f: F)
    where
        F: FnOnce(&mut RoundState),
    {
        let mut g = self.heights.lock().unwrap();
        let hs = g.entry(height).or_insert_with(|| HeightState {
            current_round: 0,
            last_progress_ms: now_ms(),
            rounds: HashMap::new(),
        });

        if round > hs.current_round {
            hs.current_round = round;
            hs.last_progress_ms = now_ms();
            let cur = hs.current_round;
            hs.rounds.retain(|r, _| *r + 2 >= cur);
        }

        let rs = hs.rounds.entry(round).or_default();
        f(rs);
    }

    // =====================
    // PROD liveness helpers
    // =====================

    fn prune_anti_double_cache(&self, current_height: u64) {
        let min_h = current_height.saturating_sub(ANTI_DOUBLE_PRUNE_BELOW_HEIGHTS);
        let mut adv = self.anti_double_vote.lock().unwrap();
        adv.prune_below_height(min_h);
    }

    fn clear_anti_double_for_height_round_upto(&self, height: u64, upto_round_inclusive: u64) {
        let mut adv = self.anti_double_vote.lock().unwrap();
        adv.clear_height_upto_round(height, upto_round_inclusive);
    }

    fn deadlock_reset_height_state(&self, height: u64) {
        // 1) clear anti-double for this height
        {
            let mut adv = self.anti_double_vote.lock().unwrap();
            adv.clear_height(height);
        }

        // 2) clear round state safely (IMPORTANT: reset round to 0)
        {
            let mut g = self.heights.lock().unwrap();
            if let Some(hs) = g.get_mut(&height) {
                hs.last_progress_ms = now_ms();
                hs.rounds.clear();
                hs.current_round = 0; // ✅ FIX: do NOT keep a huge round after reset
            }
        }

        eprintln!("🧯 DEADLOCK-RESET h={} (round reset to 0)", height);
    }

    // =====================
    // RPC helpers (DahbScan)
    // =====================

    pub fn rpc_get_validators_for_height(&self, height: u64) -> Vec<JsonValue> {
        self.validators_for_height(height)
            .into_iter()
            .map(|v| {
                serde_json::json!({
                    "addr32": v.addr32.to_hex0x(),
                    "p2p": v.p2p,
                    "pubkey33": hex::encode(v.pubkey33),
                })
            })
            .collect()
    }

    pub fn rpc_get_jailed(&self) -> Vec<JsonValue> {
        let j = self.jail.lock().unwrap();
        let mut out: Vec<_> = j
            .iter()
            .map(|(k, until)| {
                serde_json::json!({
                    "voter": k,
                    "jailed_until_height": until
                })
            })
            .collect();

        out.sort_by(|a, b| {
            let aa = a["jailed_until_height"].as_u64().unwrap_or(0);
            let bb = b["jailed_until_height"].as_u64().unwrap_or(0);
            bb.cmp(&aa)
        });

        out
    }

    pub fn rpc_get_consensus_state(&self, height_next: u64) -> JsonValue {
        let round = self.current_round(height_next);

        let validators = self.validators_for_height(height_next);
        let vcount = validators.len();

        let expected_proposer = if vcount == 0 {
            None
        } else {
            let idx = proposer_index(height_next, round, vcount);
            Some(validators[idx].addr32.to_hex0x())
        };

        let me = self.my_addr.to_hex0x();
        let is_me_expected_proposer = matches!(&expected_proposer, Some(p) if *p == me);

        let jailed = self.rpc_get_jailed();
        let dynamic_enabled = height_next >= DYNAMIC_VALIDATORS_FORK_HEIGHT;

        serde_json::json!({
            "for_height": height_next,
            "round": round,

            "me": me,
            "is_me_expected_proposer": is_me_expected_proposer,

            "validators_count": vcount,
            "validators": validators.iter().map(|v| {
                serde_json::json!({
                    "addr32": v.addr32.to_hex0x(),
                    "p2p": v.p2p,
                    "pubkey33": hex::encode(&v.pubkey33)
                })
            }).collect::<Vec<_>>(),

            "expected_proposer": expected_proposer,

            "dynamic_validators_enabled": dynamic_enabled,
            "dynamic_validators_fork_height": DYNAMIC_VALIDATORS_FORK_HEIGHT,

            "jailed_count": jailed.len(),
            "jailed": jailed,

            // camelCase aliases
            "expectedProposer": expected_proposer,
            "isMeExpectedProposer": is_me_expected_proposer,
            "validatorsCount": vcount,
            "jailedCount": jailed.len(),
            "dynamicValidatorsEnabled": dynamic_enabled,
            "dynamicValidatorsForkHeight": DYNAMIC_VALIDATORS_FORK_HEIGHT
        })
    }

    // =====================
    // P2P handler
    // =====================

    fn on_p2p(&self, node: Arc<Mutex<Node>>, msg: P2PMsg) {
        match msg {
            // ---------- PROPOSE ----------
            P2PMsg::Propose {
                height,
                round,
                block_json,
                proposer,
                sig_hex,
                block_hash,
            } => {
                let validators = self.validators_for_height(height);
                if !self.is_validator(&validators, &proposer) {
                    return;
                }
                if self.is_jailed(&proposer, height) {
                    return;
                }

                if VERIFY_VOTES {
                    let Some(vk) = self.validator_vk(&validators, &proposer) else { return };
                    if !verify_vote_sig(&vk, "PROPOSE", height, round, &block_hash, &sig_hex) {
                        eprintln!("❌ bad PROPOSE sig from={}", proposer);
                        return;
                    }
                }

                let block = match json_to_block(&block_json) {
                    Ok(b) => b,
                    Err(_) => return,
                };

                // hash sanity
                let computed = format!("0x{}", hex::encode(block_header_hash(&block.header)));
                if computed != block_hash {
                    eprintln!("❌ PROPOSE bad hash");
                    return;
                }

                // ignore old rounds
                if round < self.current_round(height) {
                    return;
                }

                // accept proposal only once per (h, round)
                self.ensure_round_state(height, round, |rs| {
                    if rs.proposed_hash.is_none() {
                        rs.proposed_block = Some(block);
                        rs.proposed_hash = Some(block_hash.clone());
                        rs.last_broadcast_ms = now_ms();
                        rs.rebroadcasts = 0;
                        rs.grace_used = false;
                    }
                });

                self.touch_progress(height);

                // self PREVOTE (anti-double)
                let me = self.my_addr.to_hex0x();
                let mut skip = false;
                {
                    let mut adv = self.anti_double_vote.lock().unwrap();
                    if adv.prevote_sent.contains(&(height, round)) {
                        eprintln!("⚠️ SKIP self PREVOTE (anti-double) h={} r={}", height, round);
                        skip = true;
                    } else {
                        adv.prevote_sent.insert((height, round));
                    }
                }
                if skip {
                    return;
                }

                let sig = sign_vote(&self.sk, "PREVOTE", height, round, &block_hash);

                self.ensure_round_state(height, round, |rs| {
                    rs.prevotes.insert(me.clone());
                    rs.seen_prevotes.insert(me.clone(), block_hash.clone());
                });

                self.broadcast(&P2PMsg::Prevote {
                    height,
                    round,
                    block_hash,
                    voter: me,
                    sig_hex: sig,
                });
            }

            // ---------- PREVOTE ----------
            P2PMsg::Prevote {
                height,
                round,
                block_hash,
                voter,
                sig_hex,
            } => {
                let validators = self.validators_for_height(height);
                if !self.is_validator(&validators, &voter) {
                    return;
                }
                if self.is_jailed(&voter, height) {
                    return;
                }

                if VERIFY_VOTES {
                    let Some(vk) = self.validator_vk(&validators, &voter) else { return };
                    if !verify_vote_sig(&vk, "PREVOTE", height, round, &block_hash, &sig_hex) {
                        eprintln!("❌ bad PREVOTE sig from={}", voter);
                        return;
                    }
                }

                // double-sign detection (same h+round, different hash)
                let mut double = false;
                self.ensure_round_state(height, round, |rs| {
                    if let Some(prev) = rs.seen_prevotes.get(&voter) {
                        if prev != &block_hash {
                            double = true;
                            return;
                        }
                    } else {
                        rs.seen_prevotes.insert(voter.clone(), block_hash.clone());
                    }
                });

                if double {
                    if voter == self.my_addr.to_hex0x() {
                        eprintln!("⚠️ local duplicate prevote ignored (no jail)");
                    } else {
                        self.jail_addr(&voter, height, "double-prevote");
                    }
                    return;
                }

                let mut do_precommit = false;
                self.ensure_round_state(height, round, |rs| {
                    if rs.proposed_hash.as_deref() != Some(block_hash.as_str()) {
                        return;
                    }

                    rs.prevotes.insert(voter.clone());

                    let q = quorum(validators.len());
                    if !rs.precommit_sent && rs.prevotes.len() >= q {
                        rs.precommit_sent = true;
                        do_precommit = true;
                    }
                });

                self.touch_progress(height);

                if do_precommit {
                    // self PRECOMMIT (anti-double)
                    let me = self.my_addr.to_hex0x();
                    let mut skip = false;
                    {
                        let mut adv = self.anti_double_vote.lock().unwrap();
                        if adv.precommit_sent.contains(&(height, round)) {
                            eprintln!(
                                "⚠️ SKIP self PRECOMMIT (anti-double) h={} r={}",
                                height, round
                            );
                            skip = true;
                        } else {
                            adv.precommit_sent.insert((height, round));
                        }
                    }
                    if skip {
                        return;
                    }

                    let sig = sign_vote(&self.sk, "PRECOMMIT", height, round, &block_hash);

                    self.ensure_round_state(height, round, |rs| {
                        rs.precommits.insert(me.clone());
                        rs.seen_precommits.insert(me.clone(), block_hash.clone());
                    });

                    self.broadcast(&P2PMsg::Precommit {
                        height,
                        round,
                        block_hash,
                        voter: me,
                        sig_hex: sig,
                    });
                }
            }

            // ---------- PRECOMMIT ----------
            P2PMsg::Precommit {
                height,
                round,
                block_hash,
                voter,
                sig_hex,
            } => {
                let validators = self.validators_for_height(height);
                if !self.is_validator(&validators, &voter) {
                    return;
                }
                if self.is_jailed(&voter, height) {
                    return;
                }

                if VERIFY_VOTES {
                    let Some(vk) = self.validator_vk(&validators, &voter) else { return };
                    if !verify_vote_sig(&vk, "PRECOMMIT", height, round, &block_hash, &sig_hex) {
                        eprintln!("❌ bad PRECOMMIT sig from={}", voter);
                        return;
                    }
                }

                // double-sign detection
                let mut double = false;
                self.ensure_round_state(height, round, |rs| {
                    if let Some(prev) = rs.seen_precommits.get(&voter) {
                        if prev != &block_hash {
                            double = true;
                            return;
                        }
                    } else {
                        rs.seen_precommits.insert(voter.clone(), block_hash.clone());
                    }
                });

                if double {
                    if voter == self.my_addr.to_hex0x() {
                        eprintln!("⚠️ local duplicate precommit ignored (no jail)");
                    } else {
                        self.jail_addr(&voter, height, "double-precommit");
                    }
                    return;
                }

                let mut commit_now = false;
                let mut block_opt: Option<Block> = None;
                let mut voters_list: Vec<String> = Vec::new();

                self.ensure_round_state(height, round, |rs| {
                    if rs.proposed_hash.as_deref() != Some(block_hash.as_str()) {
                        return;
                    }

                    rs.precommits.insert(voter.clone());

                    let q = quorum(validators.len());
                    if !rs.committed && rs.precommits.len() >= q {
                        rs.committed = true;
                        commit_now = true;
                        block_opt = rs.proposed_block.take();
                        voters_list = rs.precommits.iter().cloned().collect();
                    }
                });

                self.touch_progress(height);

                if commit_now {
                    let Some(block) = block_opt else { return };
                    self.broadcast(&P2PMsg::Commit {
                        height,
                        round,
                        block_json: block_to_json(&block),
                        block_hash,
                        voters: voters_list,
                    });
                }
            }

            // ---------- COMMIT ----------
            P2PMsg::Commit {
                height,
                round,
                block_json,
                block_hash,
                voters,
            } => {
                let validators = self.validators_for_height(height);
                let q = quorum(validators.len());

                let ok = voters
                    .iter()
                    .filter(|v| self.is_validator(&validators, v))
                    .count()
                    >= q;
                if !ok {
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

                let mut n = node.lock().unwrap();
                if height != n.height() + 1 {
                    return;
                }

                let latency = {
                    let g = self.heights.lock().unwrap();
                    g.get(&height)
                        .map(|hs| now_ms().saturating_sub(hs.last_progress_ms))
                        .unwrap_or(0)
                };

                println!("✅ APPLY COMMIT h={} r={} latency={}ms", height, round, latency);
                n.commit_external_block(block);

                // ✅ IMPORTANT: clear anti-double for entire height (not only this round)
                {
                    let mut adv = self.anti_double_vote.lock().unwrap();
                    adv.clear_height(height);
                }

                // forget old height state
                self.heights.lock().unwrap().remove(&height);
                self.touch_progress(height + 1);
            }

            _ => {}
        }
    }

    // =====================
    // Tick (PROD)
    // =====================
    pub fn tick(&self, node: Arc<Mutex<Node>>) {
        let (h, parent) = {
            let n = node.lock().unwrap();
            (n.height() + 1, n.parent_hash())
        };

        // prune anti-double cache early
        self.prune_anti_double_cache(h);

        self.cleanup_jail(h);
        self.ensure_height_state(h);

        let validators = self.validators_for_height(h);
        if validators.is_empty() {
            return;
        }
        let q = quorum(validators.len());

        // ---------- Timeout -> bump round (with GRACE + DEADLOCK SAFE RESET) ----------
        {
            let mut g = self.heights.lock().unwrap();
            let hs = g.get_mut(&h).unwrap();

            // deadlock breaker: too many rounds on same height
            if hs.current_round >= MAX_ROUNDS_BEFORE_DEADLOCK_RESET {
                drop(g);
                self.deadlock_reset_height_state(h);
                return;
            }

            let cur_round = hs.current_round;
            let rs = hs.rounds.entry(cur_round).or_default();

            let idle = now_ms().saturating_sub(hs.last_progress_ms);
            if idle >= ROUND_TIMEOUT_MS {
                // GRACE once per round (only if near-quorum in precommits)
                if rs.precommits.len() + 1 >= q && rs.proposed_hash.is_some() && !rs.committed {
                    if !rs.grace_used {
                        rs.grace_used = true;
                        hs.last_progress_ms = now_ms();
                        println!(
                            "⏳ GRACE h={} r={} precommits={}/{}",
                            h,
                            cur_round,
                            rs.precommits.len(),
                            q
                        );
                        return;
                    }
                }

                // bump round
                hs.current_round = hs.current_round.saturating_add(1);
                hs.last_progress_ms = now_ms();
                let new_r = hs.current_round;

                // keep only recent rounds
                hs.rounds.retain(|r, _| *r + 1 >= new_r);

                // ✅ IMPORTANT: clear anti-double up to previous round for this height
                drop(g);
                self.clear_anti_double_for_height_round_upto(h, new_r.saturating_sub(1));

                println!("⏱ TIMEOUT h={} -> r={}", h, new_r);
            }
        }

        let round = self.current_round(h);

        // proposer check
        let idx = proposer_index(h, round, validators.len());
        let is_me_proposer = validators
            .get(idx)
            .map(|v| v.addr32 == self.my_addr)
            .unwrap_or(false);

        if !is_me_proposer {
            return;
        }

        // decide send vs rebroadcast
        let mut should_send = false;
        let mut is_rebroadcast = false;

        {
            let mut g = self.heights.lock().unwrap();
            let hs = g.get_mut(&h).unwrap();
            let rs = hs.rounds.entry(round).or_default();

            if rs.proposed_hash.is_none() {
                should_send = true;
                rs.last_broadcast_ms = now_ms();
                rs.rebroadcasts = 0;
                rs.grace_used = false;
            } else {
                let since = now_ms().saturating_sub(rs.last_broadcast_ms);
                if rs.rebroadcasts < MAX_REBROADCASTS_PER_ROUND && since >= REBROADCAST_INTERVAL_MS {
                    rs.rebroadcasts += 1;
                    rs.last_broadcast_ms = now_ms();
                    should_send = true;
                    is_rebroadcast = true;
                }
            }
        }

        if !should_send {
            return;
        }

        // build block only once per (h, round)
        let (block, bh) = {
            let mut g = self.heights.lock().unwrap();
            let hs = g.get_mut(&h).unwrap();
            let rs = hs.rounds.entry(round).or_default();

            if let (Some(b), Some(hh)) = (rs.proposed_block.clone(), rs.proposed_hash.clone()) {
                (b, hh)
            } else {
                drop(g);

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

                let mut g = self.heights.lock().unwrap();
                let hs = g.get_mut(&h).unwrap();
                let rs = hs.rounds.entry(round).or_default();

                rs.proposed_block = Some(block.clone());
                rs.proposed_hash = Some(bh.clone());

                // local bookkeeping
                rs.prevotes.insert(me.clone());
                rs.seen_prevotes.insert(me.clone(), bh.clone());

                rs.last_broadcast_ms = now_ms();
                rs.rebroadcasts = 0;
                rs.grace_used = false;

                (block, bh)
            }
        };

        self.touch_progress(h);

        if is_rebroadcast {
            println!("🔁 REBROADCAST PROPOSE h={} r={}", h, round);
        } else {
            println!("🚀 PROPOSE h={} r={}", h, round);
        }

        let me = self.my_addr.to_hex0x();

        // broadcast PROPOSE
        let sig_p = sign_vote(&self.sk, "PROPOSE", h, round, &bh);
        self.broadcast(&P2PMsg::Propose {
            height: h,
            round,
            block_json: block_to_json(&block),
            proposer: me.clone(),
            sig_hex: sig_p,
            block_hash: bh.clone(),
        });

        // ✅ mark self prevote as sent for (h, round)
        {
            let mut adv = self.anti_double_vote.lock().unwrap();
            adv.prevote_sent.insert((h, round));
        }

        // broadcast PREVOTE (self)
        let sig_v = sign_vote(&self.sk, "PREVOTE", h, round, &bh);
        self.broadcast(&P2PMsg::Prevote {
            height: h,
            round,
            block_hash: bh,
            voter: me,
            sig_hex: sig_v,
        });
    }
}
