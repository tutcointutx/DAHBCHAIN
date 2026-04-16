// src/token_factory.rs
// DAHB Token Factory (State-backed) – SAFE V1
//
// ✅ Uses State::get_storage/set_storage (owner + key32 + val32)
// ✅ Deterministic keys (blake3 hash)
// ✅ Token create / mint / transfer / balance / metadata
// ✅ All data participates in state_root() + snapshots
//
// Storage model:
// - All token-factory data is stored under a single system owner address TOKEN_FACTORY_ADDR
// - Keys are hashed to [u8;32] using blake3 over structured bytes
// - Values are always [u8;32]; u64 stored in first 8 bytes LE

use crate::state::State;
use crate::types::Address;

use blake3;
use serde::{Deserialize, Serialize};

pub type TokenId = u64;

// ------------------------------------------------------------
// System owner address for token factory storage
// (must be constant and never used as normal account)
// ------------------------------------------------------------
pub const TOKEN_FACTORY_ADDR: Address = Address([
    0x54, 0x46, 0x41, 0x43, 0x54, 0x4f, 0x52, 0x59, // "TFACTORY"
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
]);

// ------------------------------------------------------------
// Metadata
// ------------------------------------------------------------
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenMeta {
    pub name: String,
    pub symbol: String,
    pub decimals: u8,
    // optional fields for platform UI:
    pub website: Option<String>,
    pub telegram: Option<String>,
    pub image: Option<String>, // URL or IPFS later
}

// ------------------------------------------------------------
// Errors
// ------------------------------------------------------------
#[derive(Debug)]
pub enum TfError {
    InvalidName,
    InvalidSymbol,
    InvalidDecimals,
    AmountZero,
    Overflow,
    InsufficientBalance,
    NotAuthorized,
    TokenNotFound,
}

impl std::fmt::Display for TfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use TfError::*;
        match self {
            InvalidName => write!(f, "invalid name"),
            InvalidSymbol => write!(f, "invalid symbol"),
            InvalidDecimals => write!(f, "invalid decimals"),
            AmountZero => write!(f, "amount must be > 0"),
            Overflow => write!(f, "overflow"),
            InsufficientBalance => write!(f, "insufficient balance"),
            NotAuthorized => write!(f, "not authorized"),
            TokenNotFound => write!(f, "token not found"),
        }
    }
}

// ------------------------------------------------------------
// Low-level helpers (key/value encoding)
// ------------------------------------------------------------
fn key32(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

fn u64_to_val32(v: u64) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..8].copy_from_slice(&v.to_le_bytes());
    out
}

fn val32_to_u64(v: &[u8; 32]) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&v[..8]);
    u64::from_le_bytes(b)
}

fn u8_to_val32(v: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[0] = v;
    out
}

fn val32_to_u8(v: &[u8; 32]) -> u8 {
    v[0]
}

fn addr_to_val32(a: &Address) -> [u8; 32] {
    a.0
}

fn val32_to_addr(v: &[u8; 32]) -> Address {
    Address(*v)
}

// store short strings (<=32 bytes) directly; otherwise store hash of string (still deterministic)
fn str_to_val32(s: &str) -> [u8; 32] {
    let b = s.as_bytes();
    if b.len() <= 32 {
        let mut out = [0u8; 32];
        out[..b.len()].copy_from_slice(b);
        out
    } else {
        *blake3::hash(b).as_bytes()
    }
}

// returns trimmed string if stored inline, otherwise returns hex-hash marker
fn val32_to_str_hint(v: &[u8; 32]) -> String {
    // try interpret as utf8 trimmed
    if let Ok(s) = std::str::from_utf8(v) {
        let s = s.trim_matches(char::from(0)).trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    format!("0x{}", hex::encode(v))
}

// ------------------------------------------------------------
// Key schema
// ------------------------------------------------------------
//
// Global:
//   TF|NEXT_ID -> u64
//
// Per token:
//   TF|TOK|{id}|EXISTS -> u64(1)
//   TF|TOK|{id}|CREATOR -> Address32
//   TF|TOK|{id}|TOTAL_SUPPLY -> u64
//   TF|TOK|{id}|DECIMALS -> u8
//   TF|TOK|{id}|NAME -> val32 (inline or hash)
//   TF|TOK|{id}|SYMBOL -> val32 (inline or hash)
//
// Balances:
//   TF|BAL|{id}|{addr32} -> u64
//
// Mint authority (v1):
//   TF|TOK|{id}|MINT_AUTH -> Address32   (defaults to creator)
// ------------------------------------------------------------

fn k_next_id() -> [u8; 32] {
    key32(b"TF|NEXT_ID")
}

fn k_tok_exists(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::with_capacity(32);
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|EXISTS");
    key32(&buf)
}

fn k_tok_creator(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|CREATOR");
    key32(&buf)
}

fn k_tok_mint_auth(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|MINT_AUTH");
    key32(&buf)
}

fn k_tok_total_supply(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|TOTAL_SUPPLY");
    key32(&buf)
}

fn k_tok_decimals(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|DECIMALS");
    key32(&buf)
}

fn k_tok_name(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|NAME");
    key32(&buf)
}

fn k_tok_symbol(id: TokenId) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"TF|TOK|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(b"|SYMBOL");
    key32(&buf)
}

fn k_bal(id: TokenId, who: &Address) -> [u8; 32] {
    let mut buf = Vec::with_capacity(3 + 8 + 32 + 8);
    buf.extend_from_slice(b"TF|BAL|");
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&who.0);
    key32(&buf)
}

// ------------------------------------------------------------
// Internal read/write wrappers (State storage)
// ------------------------------------------------------------
fn s_get(state: &State, key: &[u8; 32]) -> [u8; 32] {
    state.get_storage(&TOKEN_FACTORY_ADDR, key)
}

fn s_set(state: &State, key: &[u8; 32], val: &[u8; 32]) {
    state.set_storage(&TOKEN_FACTORY_ADDR, key, val)
}

// ------------------------------------------------------------
// Public API
// ------------------------------------------------------------
pub fn token_exists(state: &State, id: TokenId) -> bool {
    val32_to_u64(&s_get(state, &k_tok_exists(id))) == 1
}

pub fn get_balance(state: &State, id: TokenId, who: &Address) -> Result<u64, TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    Ok(val32_to_u64(&s_get(state, &k_bal(id, who))))
}

pub fn get_total_supply(state: &State, id: TokenId) -> Result<u64, TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    Ok(val32_to_u64(&s_get(state, &k_tok_total_supply(id))))
}

pub fn get_creator(state: &State, id: TokenId) -> Result<Address, TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    Ok(val32_to_addr(&s_get(state, &k_tok_creator(id))))
}

pub fn get_mint_auth(state: &State, id: TokenId) -> Result<Address, TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    Ok(val32_to_addr(&s_get(state, &k_tok_mint_auth(id))))
}

pub fn get_meta(state: &State, id: TokenId) -> Result<TokenMeta, TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    let name = val32_to_str_hint(&s_get(state, &k_tok_name(id)));
    let symbol = val32_to_str_hint(&s_get(state, &k_tok_symbol(id)));
    let decimals = val32_to_u8(&s_get(state, &k_tok_decimals(id)));

    Ok(TokenMeta {
        name,
        symbol,
        decimals,
        website: None,
        telegram: None,
        image: None,
    })
}

// Create a new token (creator gets initial_supply)
pub fn create_token(
    state: &State,
    creator: &Address,
    meta: TokenMeta,
    initial_supply: u64,
) -> Result<TokenId, TfError> {
    // validate
    let name = meta.name.trim();
    let symbol = meta.symbol.trim();

    if name.is_empty() || name.len() > 64 {
        return Err(TfError::InvalidName);
    }
    if symbol.is_empty() || symbol.len() > 16 {
        return Err(TfError::InvalidSymbol);
    }
    if meta.decimals > 18 {
        return Err(TfError::InvalidDecimals);
    }
    if initial_supply == 0 {
        return Err(TfError::AmountZero);
    }

    // next id
    let next = val32_to_u64(&s_get(state, &k_next_id()));
    let id = next;

    // mark exists
    s_set(state, &k_tok_exists(id), &u64_to_val32(1));
    // creator + mint auth
    s_set(state, &k_tok_creator(id), &addr_to_val32(creator));
    s_set(state, &k_tok_mint_auth(id), &addr_to_val32(creator));
    // supply + decimals
    s_set(state, &k_tok_total_supply(id), &u64_to_val32(initial_supply));
    s_set(state, &k_tok_decimals(id), &u8_to_val32(meta.decimals));
    // name + symbol
    s_set(state, &k_tok_name(id), &str_to_val32(name));
    s_set(state, &k_tok_symbol(id), &str_to_val32(symbol));
    // creator balance
    s_set(state, &k_bal(id, creator), &u64_to_val32(initial_supply));

    // bump next id
    let bumped = next.checked_add(1).ok_or(TfError::Overflow)?;
    s_set(state, &k_next_id(), &u64_to_val32(bumped));

    Ok(id)
}

// Transfer tokens between accounts
pub fn transfer(
    state: &State,
    id: TokenId,
    from: &Address,
    to: &Address,
    amount: u64,
) -> Result<(), TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    if amount == 0 {
        return Err(TfError::AmountZero);
    }

    let from_key = k_bal(id, from);
    let to_key = k_bal(id, to);

    let from_bal = val32_to_u64(&s_get(state, &from_key));
    if from_bal < amount {
        return Err(TfError::InsufficientBalance);
    }

    let new_from = from_bal.checked_sub(amount).ok_or(TfError::Overflow)?;
    let to_bal = val32_to_u64(&s_get(state, &to_key));
    let new_to = to_bal.checked_add(amount).ok_or(TfError::Overflow)?;

    s_set(state, &from_key, &u64_to_val32(new_from));
    s_set(state, &to_key, &u64_to_val32(new_to));

    Ok(())
}

// Mint more tokens (only mint authority)
pub fn mint(
    state: &State,
    id: TokenId,
    caller: &Address,
    to: &Address,
    amount: u64,
) -> Result<(), TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    if amount == 0 {
        return Err(TfError::AmountZero);
    }

    let auth = get_mint_auth(state, id)?;
    if auth.0 != caller.0 {
        return Err(TfError::NotAuthorized);
    }

    let supply_key = k_tok_total_supply(id);
    let cur_supply = val32_to_u64(&s_get(state, &supply_key));
    let new_supply = cur_supply.checked_add(amount).ok_or(TfError::Overflow)?;

    let bal_key = k_bal(id, to);
    let cur_bal = val32_to_u64(&s_get(state, &bal_key));
    let new_bal = cur_bal.checked_add(amount).ok_or(TfError::Overflow)?;

    s_set(state, &supply_key, &u64_to_val32(new_supply));
    s_set(state, &bal_key, &u64_to_val32(new_bal));

    Ok(())
}

// Change mint authority (only current mint auth)
pub fn set_mint_auth(
    state: &State,
    id: TokenId,
    caller: &Address,
    new_auth: &Address,
) -> Result<(), TfError> {
    if !token_exists(state, id) {
        return Err(TfError::TokenNotFound);
    }
    let auth = get_mint_auth(state, id)?;
    if auth.0 != caller.0 {
        return Err(TfError::NotAuthorized);
    }
    s_set(state, &k_tok_mint_auth(id), &addr_to_val32(new_auth));
    Ok(())
}
