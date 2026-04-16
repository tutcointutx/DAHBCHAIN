// src/p2p.rs
// DAHB P2P — Stable length-prefixed TCP JSON

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum P2PMsg {
    Propose {
        height: u64,
        round: u64,
        block_json: serde_json::Value,
        proposer: String,
        sig_hex: String,
        block_hash: String,
    },
    Prevote {
        height: u64,
        round: u64,
        block_hash: String,
        voter: String,
        sig_hex: String,
    },
    Precommit {
        height: u64,
        round: u64,
        block_hash: String,
        voter: String,
        sig_hex: String,
    },
    Commit {
        height: u64,
        round: u64,
        block_json: serde_json::Value,
        block_hash: String,
        voters: Vec<String>,
    },
    Ping,
    Pong,
}

// ---------------- SEND ----------------
pub fn send_msg(addr: &str, msg: &P2PMsg) -> Result<(), String> {
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;

    stream.set_write_timeout(Some(Duration::from_secs(2))).ok();

    let data = serde_json::to_vec(msg).map_err(|e| format!("encode: {e}"))?;
    let len = (data.len() as u32).to_be_bytes();

    stream.write_all(&len).map_err(|e| e.to_string())?;
    stream.write_all(&data).map_err(|e| e.to_string())?;

    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

// ---------------- LISTENER ----------------
pub fn start_listener<F>(bind: String, on_msg: F)
where
    F: Fn(String, P2PMsg) + Send + Sync + 'static,
{
    let listener =
        TcpListener::bind(&bind).unwrap_or_else(|e| panic!("P2P bind failed {bind}: {e}"));

    println!("🤝 P2P listening on {bind}");

    let on_msg = std::sync::Arc::new(on_msg);

    thread::spawn(move || {
        for incoming in listener.incoming() {
            if let Ok(mut stream) = incoming {
                let peer = stream
                    .peer_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|_| "unknown".into());

                let on_msg = on_msg.clone();

                thread::spawn(move || {
                    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();

                    let mut len_buf = [0u8; 4];
                    if stream.read_exact(&mut len_buf).is_err() {
                        return;
                    }

                    let len = u32::from_be_bytes(len_buf) as usize;
                    let mut buf = vec![0u8; len];

                    if stream.read_exact(&mut buf).is_err() {
                        return;
                    }

                    if let Ok(msg) = serde_json::from_slice::<P2PMsg>(&buf) {
                        on_msg(peer, msg);
                    }
                });
            }
        }
    });
}
