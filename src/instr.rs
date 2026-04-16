// src/instr.rs
// DAHB VM opcodes (custom, non-EVM). Keep these UNIQUE.

pub const STOP: u8 = 0x00;
pub const REVERT: u8 = 0x01;

// ABI dispatch frame prefix
pub const DISPATCH: u8 = 0x07;

// Load / move
pub const LOAD_U64: u8 = 0x10;
pub const MOV: u8 = 0x11;

// Arithmetic
pub const ADD: u8 = 0x12;
pub const SUB: u8 = 0x13;
pub const MUL: u8 = 0x14;
pub const DIV: u8 = 0x15;

// Comparisons
pub const EQ: u8 = 0x20;
pub const LT: u8 = 0x21;
pub const GT: u8 = 0x22;

// Control flow
pub const JUMP: u8 = 0x30;
pub const JUMP_IF: u8 = 0x31;

// Calldata/returndata
pub const CALLDATALOAD: u8 = 0x40;
pub const RETURNDATALOAD: u8 = 0x41;
pub const RETURN_U64: u8 = 0x42;

// Memory
pub const MSTORE: u8 = 0x50;
pub const MLOAD: u8 = 0x51;

// Namespaced storage (container+slot)
pub const SLOAD: u8 = 0x60;
pub const SSTORE: u8 = 0x61;

// Container+Slot contract operations
pub const DEPLOY_SLOT: u8 = 0x70;
pub const CALL_SLOT: u8 = 0x71;
pub const STATIC_CALL_SLOT: u8 = 0x72;

// Events
pub const EMIT_R: u8 = 0x80;
pub const CALLER_KEY: u8 = 0x81; // ✅ unique (بعد EMIT_R = 0x80)
