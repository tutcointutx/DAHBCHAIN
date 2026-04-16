// src/abi.rs
use blake3::Hasher;

/// =======================================================
/// ABI SELECTOR
/// selector = blake3("signature")[0..4]
/// =======================================================
pub fn selector4(sig: &str) -> [u8; 4] {
    let mut h = Hasher::new();
    h.update(sig.as_bytes());
    let out = h.finalize();
    let b = out.as_bytes();
    [b[0], b[1], b[2], b[3]]
}

/// =======================================================
/// Encode u64 arguments as Little Endian (DAHB-30 STANDARD)
/// =======================================================
pub fn encode_u64_args(args: &[u64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(args.len() * 8);
    for v in args {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// =======================================================
/// ABI DISPATCH FRAME
///
/// Layout:
/// [DISPATCH:1]
/// [selector:4]
/// [calldata_len:u16 LE]
/// [calldata...]
/// [func_count:u8]
///   repeated:
///     [func_selector:4]
///     [code_len:u16 LE]
///     [bytecode...]
/// =======================================================
pub fn encode_dispatch(
    selector: [u8; 4],
    calldata: &[u8],
    funcs: &Vec<([u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    let mut out = Vec::new();

    // opcode
    out.push(crate::instr::DISPATCH);

    // selector
    out.extend_from_slice(&selector);

    // calldata
    let len = calldata.len() as u16;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(calldata);

    // function table
    out.push(funcs.len() as u8);
    for (sel, code) in funcs {
        out.extend_from_slice(sel);
        let clen = code.len() as u16;
        out.extend_from_slice(&clen.to_le_bytes());
        out.extend_from_slice(code);
    }

    out
}

/// =======================================================
/// DISPATCH WITH SLOT
///
/// calldata (inside VM):
///   offset 0  -> slot_id (u64 LE)
///   offset 8  -> arg0
///   offset 16 -> arg1
///   offset 24 -> arg2
/// =======================================================
pub fn encode_dispatch_slot(
    selector: [u8; 4],
    slot_id: u64,
    user_calldata: &[u8],
    funcs: &Vec<([u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    let mut calldata = Vec::with_capacity(8 + user_calldata.len());
    calldata.extend_from_slice(&slot_id.to_le_bytes());
    calldata.extend_from_slice(user_calldata);

    encode_dispatch(selector, &calldata, funcs)
}
