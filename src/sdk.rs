// src/sdk.rs
use crate::instr;

pub struct Program {
    code: Vec<u8>,
}

impl Program {
    pub fn new() -> Self {
        Self { code: Vec::new() }
    }

    fn push_u8(&mut self, b: u8) -> &mut Self {
        self.code.push(b);
        self
    }

    fn push_u16(&mut self, v: u16) -> &mut Self {
        self.code.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn push_u64(&mut self, v: u64) -> &mut Self {
        self.code.extend_from_slice(&v.to_le_bytes());
        self
    }

    // -------- Core --------
    pub fn stop(mut self) -> Self {
        self.push_u8(instr::STOP);
        self
    }

    pub fn revert(mut self) -> Self {
        self.push_u8(instr::REVERT);
        self
    }

    pub fn load_u64(mut self, reg: u8, imm: u64) -> Self {
        self.push_u8(instr::LOAD_U64).push_u8(reg).push_u64(imm);
        self
    }

    pub fn mov(mut self, dst: u8, src: u8) -> Self {
        self.push_u8(instr::MOV).push_u8(dst).push_u8(src);
        self
    }

    // -------- Arithmetic --------
    pub fn add(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::ADD).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    pub fn sub(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::SUB).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    pub fn mul(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::MUL).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    pub fn div(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::DIV).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    // -------- Compare --------
    pub fn eq(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::EQ).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    pub fn lt(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::LT).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    pub fn gt(mut self, d: u8, a: u8, b: u8) -> Self {
        self.push_u8(instr::GT).push_u8(d).push_u8(a).push_u8(b);
        self
    }

    // -------- Flow --------
    pub fn jump(mut self, target: u16) -> Self {
        self.push_u8(instr::JUMP).push_u16(target);
        self
    }

    pub fn jump_if(mut self, reg: u8, target: u16) -> Self {
        self.push_u8(instr::JUMP_IF).push_u8(reg).push_u16(target);
        self
    }

    // -------- Calldata / returndata --------
    pub fn calldataload(mut self, dst: u8, off_reg: u8) -> Self {
        self.push_u8(instr::CALLDATALOAD)
            .push_u8(dst)
            .push_u8(off_reg);
        self
    }

    pub fn returndataload(mut self, dst: u8, off_reg: u8) -> Self {
        self.push_u8(instr::RETURNDATALOAD)
            .push_u8(dst)
            .push_u8(off_reg);
        self
    }

    pub fn return_u64(mut self, reg: u8) -> Self {
        self.push_u8(instr::RETURN_U64).push_u8(reg);
        self
    }

    // -------- Memory --------
    pub fn mstore(mut self, src: u8, off_reg: u8) -> Self {
        self.push_u8(instr::MSTORE).push_u8(src).push_u8(off_reg);
        self
    }

    pub fn mload(mut self, dst: u8, off_reg: u8) -> Self {
        self.push_u8(instr::MLOAD).push_u8(dst).push_u8(off_reg);
        self
    }

    // -------- Storage --------
    pub fn sload(mut self, dst: u8, key_reg: u8) -> Self {
        self.push_u8(instr::SLOAD).push_u8(dst).push_u8(key_reg);
        self
    }

    pub fn sstore(mut self, key_reg: u8, val_reg: u8) -> Self {
        self.push_u8(instr::SSTORE)
            .push_u8(key_reg)
            .push_u8(val_reg);
        self
    }

    // -------- Container+Slot contracts --------
    pub fn deploy_slot(mut self, slot_reg: u8, off_reg: u8, len_reg: u8) -> Self {
        self.push_u8(instr::DEPLOY_SLOT)
            .push_u8(slot_reg)
            .push_u8(off_reg)
            .push_u8(len_reg);
        self
    }

    pub fn call_slot(mut self, slot_reg: u8) -> Self {
        self.push_u8(instr::CALL_SLOT).push_u8(slot_reg);
        self
    }

    pub fn static_call_slot(mut self, slot_reg: u8) -> Self {
        self.push_u8(instr::STATIC_CALL_SLOT).push_u8(slot_reg);
        self
    }

    // -------- Events --------
    pub fn emit_r(mut self, reg: u8) -> Self {
        self.push_u8(instr::EMIT_R).push_u8(reg);
        self
    }

    // -------- Build --------
    pub fn build(self) -> Vec<u8> {
        self.code
    }
}
