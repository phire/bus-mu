
pub mod instruction_cache;
pub mod register_file;
pub mod execute;
pub mod data_cache;
pub mod writeback;

use common::util::ByteMask8;

use crate::{
    DCache, cache::{CacheTag, DataCacheAttempt, ICache}, instructions::{self, RType}, microtlb::ITlb, regfile::RegFile
};

use self::{instruction_cache::InstructionCache, register_file::RegisterFile, execute::{Execute, ExMode}, data_cache::{DataCache, MemMode}, writeback::WriteBack};

#[derive(Clone, PartialEq)]
pub struct Pipeline {
    pub ic: InstructionCache,
    pub rf: RegisterFile,
    pub ex: Execute,
    pub dc: DataCache,
    pub wb: WriteBack,
    pub(crate) regs: RegFile,
    pub blocked: bool,
}


#[derive(Debug)]
pub enum MemoryReq
{
    ICacheFill(u32),
    DCacheFill(u32),
    DCacheReplace(u32, u32, [u64; 2]),
    UncachedInstructionRead(u32),
    UncachedDataReadWord(u32),
    UncachedDataReadDouble(u32),
    UncachedDataWriteWord(u32, u64, ByteMask8), // one transfer
    UncachedDataWriteDouble(u32, u64, ByteMask8), // two transfers
}

#[derive(Debug)]
pub enum ExitReason
{
    Blocked, // All stages are stalled until a memory request is completed
    Stalled,
    Breakpoint,
    CachelineBreakpoint,
    //Stall(u8),
    Mem(MemoryReq),
}


impl Pipeline {

    pub fn pc(&self) -> u64 {
        self.rf.next_pc
    }

    pub fn inst(&self) -> String {
        let word : u32 = self.rf.inst.into();
        let (inst, _info) = instructions::decode(word);
        inst.disassemble(self.pc())
    }

    /// The pipeline is blocked if (given the current state) there is no possible
    // pub fn blocked(&self) -> bool {
    //     if self.wb.stalled {
    //         // Easy case, WB is stalled, so the entire pipeline is blocked
    //         return true;
    //     }
    //     let wb_has_work = self.dc.mem_mode.is_some() || self.dc.writeback_reg != 0;
    //     let dc_has_work = self.ex.mem_mode.is_some() || self.ex.writeback_reg != 0;
    //     let ex_has_work = match self.rf.ex_mode { ExMode::Nop => false, _ => true };

    //     // Otherwise we are blocked if ic is stalled and nothing else has work
    //     return self.ic.stalled && !(wb_has_work || dc_has_work || ex_has_work);
    // }
    pub fn blocked(&self) -> bool {
        self.blocked
    }

    pub fn cycle(
        &mut self,
        icache: &mut ICache,
        dcache: &mut DCache,
        itlb: &mut ITlb,
    ) -> Result<(), ExitReason> {
        // We evaluate the pipeline in reverse order.
        // So each stage can use the previous stage's output before it's overwritten

        // But before we proceed with the rest, we need to be sure they will all succeed

        if let Some(reason) = self.rf.check_ic(&mut self.ic) {
            return Err(reason);
        }
        if self.ex.subinstruction_cycle != 0 {
            self.ex.subinstruction_cycle -= 1;
            return Err(ExitReason::Stalled);
        }

        // Stage 5: WriteBack
        if self.dc.has_work {
            self.wb.cycle(&self.dc, dcache, &mut self.regs)?;
            self.dc.has_work = false;
        }

        // Stage 4: DataCache
        if self.ex.load_interlock {
            self.regs.ex_bypass.set(self.ex.writeback_reg, self.wb.out_value);
            self.rf.fixup_cycle(&mut self.regs);
        } else {
            self.dc.cycle(&self.ex, dcache);

            // Check for memory read hazards
            if self.ex.mem_mode.is_some() && self.ex.writeback_reg != 0 {
                if self.ex.writeback_reg == self.rf.inst.rs() || self.ex.writeback_reg == self.rf.inst.rt() {
                    self.ex.load_interlock = true;
                    return Err(ExitReason::Stalled);
                }
            }
        }

        // Stage 3: Execute
        self.ex.cycle(&self.rf)?;

        self.regs.dc_bypass.set(self.dc.writeback_reg, self.dc.alu_out);
        self.regs.ex_bypass.set(self.ex.writeback_reg, self.ex.alu_out);

        // Stage 2: Register File read
        self.rf.cycle(&self.ic, &self.ex, &mut self.regs);

        // Stage 1: Instruction Cache
        self.ic.cycle(icache, itlb, &self.rf);

        Ok(())
    }


    #[inline]
    pub fn dcache_fill_responce(&mut self, data: [u64; 2], transfers: usize,
        dcache: &mut DCache) {
        assert!(transfers == 4, "Bus state machine stalled");
        // TODO: critical word first timings
        self.dc.cache_attempt.finish_fill(dcache, self.dc.tlb_tag, data);
        self.wb.stalled = false;
    }

    #[inline]
    pub fn uncached_instruction_responce(&mut self, data: u64) {
        let shift = 8 * (!self.pc() & 0x4);
        self.ic.cache_data = (data >> shift) as u32;
        self.ic.cache_tag = self.ic.expected_tag;
        self.blocked = false;
    }

    #[inline]
    pub fn icache_fill_responce(&mut self, data: [u64; 4], icache: &mut ICache) -> u64 {
        // Reconstruct line/offset from program counter
        let pc = self.pc();
        let line = (pc as usize >> 5) & 0x1ff;
        let new_tag = self.ic.expected_tag;

        icache.finish_fill(line, new_tag, data);

        self.ic.cache_data = icache.fetch(self.pc()).0;
        self.ic.cache_tag = new_tag;
        self.blocked = false;

        pc & !0xf
    }

    pub fn uncached_data_responce(&mut self, read_value: Option<u64>, transfers: usize) {
        self.blocked = false;
        if let Some(value) = read_value {
             if self.dc.mem_size == 8 {
                assert!(transfers == 2, "Bus state machine stalled");
            }
            let value = match self.dc.mem_mode {
                Some(MemMode::LoadSignExtend(up, down)) => {
                    (value.wrapping_shl(up as u32) as i64 >> down) as u64
                }
                Some(MemMode::LoadZeroExtend(up, down)) => {
                    value.wrapping_shl(up as u32) >> down
                }
                Some(MemMode::LoadMergeWord(align)) => {
                    let mut temp = self.dc.alu_out;
                    self.dc.mem_mask.masked_insert(&mut temp, value >> align);

                    temp as i32 as u64 // sign extend
                }
                Some(MemMode::LoadMergeDouble(align)) => {
                    assert!(transfers == 2, "Bus state machine stalled");
                    let mut temp = self.dc.alu_out;
                    self.dc.mem_mask.masked_insert(&mut temp, value >> align);

                    temp
                }
                _ => unreachable!()
            };

            self.regs.write(self.dc.writeback_reg, value);
            self.dc.alu_out = value;
            self.dc.has_work = false;
            self.wb.out_value = value;
        } else {
            // Write
            assert!(transfers == self.dc.mem_size as usize / 4 , "Bus state machine stalled");
            self.dc.mem_mode = None;
        }
    }

    pub fn bp_continue(&mut self) {
        self.ic.cache_tag.clear_breakpoint();
    }

}

pub const RESET_PC : u64 = 0xffff_ffff_bfc0_0000;

pub fn create() -> Pipeline {
    Pipeline{
        ic: Default::default(),
        rf: Default::default(),
        ex: Default::default(),
        dc: DataCache{
            cache_attempt: DataCacheAttempt::empty(),
            tlb_tag: CacheTag::empty(),
            writeback_reg: 0,
            alu_out: 0,
            mem_mode: None,
            mem_size: 0,
            mem_mask: Default::default(),
            has_work: false,
        },
        wb: WriteBack{
            stalled: false,
            out_value: 0,
        },
        regs: RegFile::new(),
        blocked: false,
    }
}
