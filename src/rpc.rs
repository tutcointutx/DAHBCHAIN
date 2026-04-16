// src/rpc.rs
// DAHB OFFICIAL RPC – STABLE & CLEAN

use crate::consensus_v2_3::Bft;
use crate::node::Node;
use crate::types::{Address, Hash};

use crate::token_factory as tf;
use crate::token_factory::TokenMeta;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// =========================
// Time helper
// =========================
fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

// =========================
// Faucet v1
// =========================
struct FaucetV1 {
    max_amount: u64,
}

impl FaucetV1 {
    fn new(max_amount: u64) -> Self {
        Self { max_amount }
    }

    fn fund<F>(&self, addr: Address, amount: u64, mut credit: F) -> Result<Value, String>
    where
        F: FnMut(Address, u64),
    {
        if amount == 0 {
            return Err("amount must be > 0".into());
        }
        if amount > self.max_amount {
            return Err("amount exceeds faucet limit".into());
        }

        credit(addr, amount);
        Ok(json!({ "address": addr.to_hex0x(), "amount": amount }))
    }
}

// =========================
// Faucet v2 (optional)
// =========================
struct FaucetV2 {
    max_amount: u64,
    cooldown_secs: u64,
    last_call: HashMap<String, u64>,
}

impl FaucetV2 {
    fn new(max_amount: u64, cooldown_secs: u64) -> Self {
        Self {
            max_amount,
            cooldown_secs,
            last_call: HashMap::new(),
        }
    }

    #[allow(dead_code)]
    fn challenge(&self, ip: &str) -> Value {
        json!({ "ip": ip, "cooldown": self.cooldown_secs })
    }

    #[allow(dead_code)]
    fn fund<F>(
        &mut self,
        ip: &str,
        addr: Address,
        amount: u64,
        mut credit: F,
    ) -> Result<Value, String>
    where
        F: FnMut(Address, u64),
    {
        let now = now_ts();
        if let Some(last) = self.last_call.get(ip) {
            if now - last < self.cooldown_secs {
                return Err("cooldown active".into());
            }
        }

        if amount == 0 {
            return Err("amount must be > 0".into());
        }
        if amount > self.max_amount {
            return Err("amount exceeds faucet limit".into());
        }

        self.last_call.insert(ip.to_string(), now);
        credit(addr, amount);
        Ok(json!({ "address": addr.to_hex0x(), "amount": amount }))
    }
}

// =========================
// RPC server
// =========================
pub fn start_rpc(bind: &str, node: Arc<Mutex<Node>>, consensus: Arc<Bft>) {
    let listener = TcpListener::bind(bind).expect("RPC bind failed");
    println!("🌐 RPC listening on http://{bind}/rpc");

    let faucet_v1 = Arc::new(FaucetV1::new(100));
    let faucet_v2 = Arc::new(Mutex::new(FaucetV2::new(50, 60)));

    for stream in listener.incoming() {
        if let Ok(stream) = stream {
            let node = node.clone();
            let f1 = faucet_v1.clone();
            let f2 = faucet_v2.clone();
            let cons = consensus.clone();
            std::thread::spawn(move || handle_conn(stream, node, cons, f1, f2));
        }
    }
}

fn handle_conn(
    mut stream: TcpStream,
    node: Arc<Mutex<Node>>,
    consensus: Arc<Bft>,
    faucet_v1: Arc<FaucetV1>,
    _faucet_v2: Arc<Mutex<FaucetV2>>, // keep for future
) {
    let mut buf = [0u8; 16384];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };

    let req = String::from_utf8_lossy(&buf[..n]);
    let body = match req.split_once("\r\n\r\n") {
        Some((_, b)) => b,
        None => return,
    };

    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return,
    };

    let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(1);
    let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("");
    let params = v.get("params").cloned().unwrap_or(Value::Null);

    let reply = match method {
        // =========================
        // BASIC
        // =========================
        "dahb_chainId" => rpc_ok(id, json!(1)),

        "dahb_blockNumber" => {
            let n = node.lock().unwrap();
            rpc_ok(id, json!(n.height()))
        }

        "dahb_getBalance" => {
            let addr = parse_addr(&params).unwrap();
            let n = node.lock().unwrap();
            rpc_ok(id, json!(n.get_balance(&addr)))
        }

        // =========================
        // CONSENSUS / VALIDATORS
        // =========================
        "dahb_getConsensusState" => {
            let (next_h, cur_h) = {
                let n = node.lock().unwrap();
                (n.height() + 1, n.height())
            };

            let state = consensus.rpc_get_consensus_state(next_h);
            rpc_ok(
                id,
                json!({
                    "chain_height": cur_h,
                    "state": state
                }),
            )
        }

        "dahb_getValidators" => {
            let h = node.lock().unwrap().height() + 1;
            let v = consensus.rpc_get_validators_for_height(h);
            rpc_ok(id, json!(v))
        }

        "dahb_getJailedValidators" => {
            let jailed = consensus.rpc_get_jailed();
            rpc_ok(
                id,
                json!({
                    "count": jailed.len(),
                    "jailed": jailed
                }),
            )
        }

        // =========================
        // FAUCET
        // =========================
        "dahb_faucet" => {
            let (addr, amt) = parse_addr_amount(&params).unwrap();
            let mut n = node.lock().unwrap();

            match faucet_v1.fund(addr, amt, |a, v| n.faucet_credit(a, v)) {
                Ok(v) => rpc_ok(id, v),
                Err(e) => rpc_error(id, e),
            }
        }

        // =========================
        // TOKEN FACTORY
        // =========================
        "dahb_tokenCreate" => {
            let p = params.as_array().ok_or("params must be array").unwrap();

            // params:
            // [creator_addr_hex, name, symbol, decimals_u64, supply_u64]
            let creator = Address::from_hex(p[0].as_str().unwrap()).unwrap();
            let name = p[1].as_str().unwrap().to_string();
            let symbol = p[2].as_str().unwrap().to_string();
            let decimals = p[3].as_u64().unwrap() as u8;
            let supply = p[4].as_u64().unwrap();

            let meta = TokenMeta {
                name,
                symbol,
                decimals,
                website: None,
                telegram: None,
                image: None,
            };

            let n = node.lock().unwrap();
            match tf::create_token(&n.state, &creator, meta, supply) {
                Ok(token_id) => rpc_ok(id, json!({ "token_id": token_id })),
                Err(e) => rpc_error(id, e.to_string()),
            }
        }

        "dahb_tokenMeta" => {
            // params: [token_id]
            let token_id = params
                .get(0)
                .and_then(|v| v.as_u64())
                .ok_or("missing token_id")
                .unwrap();

            let n = node.lock().unwrap();
            match tf::get_meta(&n.state, token_id) {
                Ok(m) => rpc_ok(id, serde_json::to_value(m).unwrap()),
                Err(e) => rpc_error(id, e.to_string()),
            }
        }

        "dahb_tokenBalanceOf" => {
            // params: [token_id, addr_hex]
            let p = params.as_array().ok_or("params must be array").unwrap();
            let token_id = p[0].as_u64().unwrap();
            let addr = Address::from_hex(p[1].as_str().unwrap()).unwrap();

            let n = node.lock().unwrap();
            match tf::get_balance(&n.state, token_id, &addr) {
                Ok(bal) => rpc_ok(id, json!(bal)),
                Err(e) => rpc_error(id, e.to_string()),
            }
        }

        "dahb_tokenTransfer" => {
            // params: [token_id, from_hex, to_hex, amount_u64]
            let p = params.as_array().ok_or("params must be array").unwrap();
            let token_id = p[0].as_u64().unwrap();
            let from = Address::from_hex(p[1].as_str().unwrap()).unwrap();
            let to = Address::from_hex(p[2].as_str().unwrap()).unwrap();
            let amount = p[3].as_u64().unwrap();

            let n = node.lock().unwrap();
            match tf::transfer(&n.state, token_id, &from, &to, amount) {
                Ok(_) => rpc_ok(id, json!({ "ok": true })),
                Err(e) => rpc_error(id, e.to_string()),
            }
        }

        "dahb_tokenMint" => {
            // params: [token_id, caller_hex, to_hex, amount_u64]
            let p = params.as_array().ok_or("params must be array").unwrap();
            let token_id = p[0].as_u64().unwrap();
            let caller = Address::from_hex(p[1].as_str().unwrap()).unwrap();
            let to = Address::from_hex(p[2].as_str().unwrap()).unwrap();
            let amount = p[3].as_u64().unwrap();

            let n = node.lock().unwrap();
            match tf::mint(&n.state, token_id, &caller, &to, amount) {
                Ok(_) => rpc_ok(id, json!({ "ok": true })),
                Err(e) => rpc_error(id, e.to_string()),
            }
        }

        _ => rpc_error(id, "method not found".into()),
    };

    send(&mut stream, reply);
}

// =========================
// Helpers
// =========================
fn parse_addr(params: &Value) -> Result<Address, String> {
    let s = params
        .get(0)
        .and_then(|v| v.as_str())
        .ok_or("missing addr")?;
    Address::from_hex(s)
}

fn parse_addr_amount(params: &Value) -> Result<(Address, u64), String> {
    let a = params.as_array().ok_or("params must be array")?;
    Ok((
        Address::from_hex(a[0].as_str().ok_or("missing addr")?)?,
        a[1].as_u64().ok_or("missing amount")?,
    ))
}

fn rpc_ok(id: u64, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn rpc_error(id: u64, msg: String) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": msg }).to_string()
}

fn send(stream: &mut TcpStream, body: String) {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
}
