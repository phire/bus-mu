
use crate::cache::CacheTag;

use super::*;
use assert_hex::*;

#[test]
fn test_assemble_instruction() {
    let opcode = instructions::assemble("addi", &["$t0", "$t1", "0x10"], 0).unwrap();
    let opcode2 = instructions::assemble_string("addi $t0, $t1, 0x10", 0).unwrap();
    assert_eq!(opcode, opcode2);
    let (inst, _) = instructions::decode(opcode);

    assert_eq!(inst.disassemble(0), "ADDI    $t0, $t1, 0x10");
}

fn i(s: &str) -> u32 {
    instructions::assemble_string(s, 0).unwrap()
}

trait ToDwords {
    fn to_dwords(&self, addr: u64) -> Vec<u64>;
}

impl ToDwords for u32 {
    fn to_dwords(&self, _addr: u64) -> Vec<u64> {
        vec![*self as u64 | (*self as u64) << 32]
    }
}

impl ToDwords for Vec<u32> {
    fn to_dwords(&self, _addr: u64) -> Vec<u64> {
        let mut out = vec![];
        for i in (0..self.len() & !1).step_by(2) {
            out.push(self[i+1] as u64 | (self[i] as u64) << 32);
        }
        if self.len() % 2 != 0 {
            out.push((self[self.len() - 1] as u64) << 32);
        }
        out
    }
}

impl ToDwords for u64 {
    fn to_dwords(&self, _addr: u64) -> Vec<u64> {
        vec![*self]
    }
}

impl ToDwords for &str {
    fn to_dwords(&self, addr: u64) -> Vec<u64> {
        let insts = self
          .split('\n')
          .map(|s| s.split(';').next().unwrap() )
          .map(str::trim)
          .filter(|s| !s.is_empty())
          .enumerate()
          .map(|(i, s)| instructions::assemble_string(s, addr + (i as u64) * 4).unwrap() )
          .collect::<Vec<_>>();

        insts.to_dwords(addr)
    }
}

trait MemoryWriter {
    fn write(&mut self, addr: u32, data: impl ToDwords);
    fn open(&mut self, addr: u32) -> &mut u64;
}

impl MemoryWriter for HashMap<u32, u64> {
    fn write(&mut self, addr: u32, data: impl ToDwords) {
        let dwords = data.to_dwords(addr as u64);
        for (i, dword) in dwords.iter().enumerate() {
            self.insert(addr + (i as u32) * 8, *dword);
        }
    }
    fn open(&mut self, addr: u32) -> &mut u64 {
        assert!(addr & 0x7 == 0, "Address must be 8-byte aligned");
        self.entry(addr).or_insert(0)
    }
}

struct RunResult {
    pub pipeline: Pipeline,
    pub icache: ICache,
    pub dcache: DCache,
    pub itlb: ITlb,
    pub mem: HashMap<u32, u64>,
}

fn run_pipeline(insts: &[u32], mut mem: HashMap<u32, u64>) -> RunResult {
    let mut pipeline = pipeline::create();
    let mut icache = ICache::new();
    let mut dcache = DCache::new();
    let mut itlb = ITlb::new();

    for (addr, _) in mem.iter() {
        assert!(addr & 0x7 == 0, "Address must be 8-byte aligned");
    }

    loop {
        let result = pipeline.cycle(&mut icache, &mut dcache, &mut itlb);

        match result {
            Ok(()) => continue,
            Err(ExitReason::Stalled) => continue,
            Err(ExitReason::Mem(MemoryReq::UncachedInstructionRead(pc))) => {
                let index = ((pc >> 2) & 0xfff) as usize;
                if index >= insts.len() {
                    break;
                }
                let inst = insts[index] as u64;
                pipeline.uncached_instruction_responce(inst | inst << 32);
            },
            Err(ExitReason::Mem(MemoryReq::DCacheFill(addr))) => {
                assert_eq!(addr & 0xf, 0, "Address must be 16-byte aligned");
                let data = [*mem.open(addr), *mem.open(addr + 8)];
                pipeline.dcache_fill_responce( data, 4, &mut dcache);
            },
            Err(ExitReason::Mem(MemoryReq::DCacheReplace(addr, old_addr, old_data))) => {
                assert!(addr != old_addr, "New address must not be the same as the old address");
                assert_eq!(old_addr & 0xf, 0, "Old address must be 16-byte aligned");
                [*mem.open(old_addr), *mem.open(old_addr + 8)] = old_data;

                assert_eq!(addr & 0xf, 0, "Address must be 16-byte aligned");
                let data = [*mem.open(addr), *mem.open(addr + 8)];
                pipeline.dcache_fill_responce( data, 4, &mut dcache);
            },
            Err(ExitReason::Mem(MemoryReq::UncachedDataReadWord(addr))) => {
                let val = *mem.get(&(addr & !0x7)).unwrap_or(&0);
                pipeline.uncached_data_responce(Some(val), 1);
            },
            Err(ExitReason::Mem(MemoryReq::UncachedDataWriteDouble(addr, val, mask))) => {
                mask.masked_insert(mem.open(addr), val);

                pipeline.uncached_data_responce(None, 2);
            },
            Err(ExitReason::Mem(MemoryReq::UncachedDataWriteWord(addr, val, mask))) => {
                assert_eq!(addr & 0x3, 0, "Address must be 4-byte aligned");
                mask.masked_insert(mem.open(addr & !0x7), val);
                pipeline.uncached_data_responce(None, 1);
            },
            Err(ExitReason::Mem(MemoryReq::ICacheFill(addr))) => {
                assert_eq!(addr & 0x1f, 0, "Address must be 32-byte aligned");
                let data = [
                    *mem.open(addr),
                    *mem.open(addr + 8),
                    *mem.open(addr + 16),
                    *mem.open(addr + 24),
                ];
                pipeline.icache_fill_responce(data, &mut icache);
            }

            Err(e) => panic!("Unexpected exit reason: {:?}", e),
        }

        // if pipeline.dc.writeback_reg != 0 {
        //     println!("  writing {:x} to ${}", pipeline.dc.alu_out, pipeline.dc.writeback_reg);
        // }
    }

    RunResult {
        pipeline,
        icache,
        dcache,
        itlb,
        mem,
    }

}

#[test]
fn test_bypassing_ex() {
    let code = [
        i("addi $1, $zero, 0x10"),
        i("addi $2, $1, 0x20"),
        0, 0, 0
    ];

    let RunResult { pipeline, ..} = run_pipeline(&code, HashMap::new());

    assert_eq_hex!(pipeline.regs.regs[1], 0x10);
    assert_eq_hex!(pipeline.regs.regs[2], 0x30);
}

#[test]
fn test_bypassing_dc() {
    let code = [
        i("addi $1, $zero, 0x10"),
        0,
        i("addi $2, $1, 0x20"),
        0, 0, 0, 0, 0,
    ];

    let RunResult { pipeline, ..} = run_pipeline(&code, HashMap::new());

    assert_eq_hex!(pipeline.regs.regs[1], 0x10);
    assert_eq_hex!(pipeline.regs.regs[2], 0x30);

}

#[test]
fn load_uncached() {
    let code = [
        i("lw $1, 4($0)"),
        i("lw $2, 0($0)"),
        0, 0, 0, 0,
    ];

    let mut mem = HashMap::new();
    mem.insert(0, 0x1234_5678_9abc_def0);


    let RunResult { pipeline, ..} = run_pipeline(&code, mem);

    assert_eq_hex!(pipeline.regs.regs[1] as u32, 0x9abc_def0);
    assert_eq_hex!(pipeline.regs.regs[2] as u32, 0x1234_5678);
}

#[test]
fn load_interlock() {
    let code = [
        i("lw $1, 0($0)"),
        i("addi $2, $1, 0x20"),
        i("addi $3, $1, 0x50"),
        0, 0, 0, 0,
    ];

    let mut mem = HashMap::new();
    mem.insert(0, 0x0000_0f00_0000_0000);
    mem.write(0, 0xf00u32);

    let RunResult { pipeline, ..} = run_pipeline(&code, mem);


    assert_eq_hex!(pipeline.regs.regs[1], 0xf00, "load failed");
    assert_eq_hex!(pipeline.regs.regs[3], 0xf50, "no interlock needed for $3");
    assert_eq_hex!(pipeline.regs.regs[2], 0xf20, "load interlock failed");
}

#[test]
fn load_cached() {
    let code = [
        i("lui $8, 0x8000"),
        i("lw $1, 4($8)"),
        i("lw $2, 0($8)"),
        0, 0, 0, 0,
    ];

    let mut mem = HashMap::new();
    mem.write(0, 0x1234_5678_9abc_def0_u64);


    let RunResult { pipeline, ..} = run_pipeline(&code, mem);

    assert_eq_hex!(pipeline.regs.regs[1] as u32, 0x9abc_def0);
    assert_eq_hex!(pipeline.regs.regs[2] as u32, 0x1234_5678);
}

fn reset_stub() -> [u32; 8] {
    return [
        i("lui $8, 0x8001"),
        i("jalr $8"),
        i("nop"),
        i("li $9, 0xef"),
        0, 0, 0, 0,
    ];
}

#[test]
fn execute_cached() {
    let mut mem = HashMap::new();
    mem.write(0x10000, "
        li $1, 0x20\n
        nop\n
        nop\n
        nop\n
        nop\n
        jr $ra\n
        nop\n
    ");

    let RunResult { pipeline, icache, ..} = run_pipeline(&reset_stub(), mem);

    assert_eq_hex!(pipeline.regs.regs[1], 0x20);
    assert_eq_hex!(pipeline.regs.regs[9], 0xef);
    assert_eq!(icache.tag[0], CacheTag::new(0x1_0000), "ICache tag mismatch");
}

#[test]
fn store_uncached() {
    let mut mem = HashMap::new();
    mem.write(0x10000, "
        lui $8, 0xc000\n ; Uncached mirror
        li $1, 0x20\n
        jr $ra\n
        sw $1, 20($8)\n
    ");

    let RunResult { pipeline, mem, ..} = run_pipeline(&reset_stub(), mem);

    assert_eq_hex!(pipeline.regs.regs[9], 0xef, "failed to return");
    assert_eq_hex!(mem.get(&(0x10)), Some(&0x20), "store failed");
}

#[test]
fn store_cached() {
    let mut mem = HashMap::new();
    mem.write(0x10000, "
        lui $8, 0x8000\n ; Cached mirror
        li $1, 0x20\n
        sw $1, 0x1014($8)\n
        sw $1, 0x40($8)\n
        jr $ra\n
        lw $0, 0x3010($8)\n ; This should trigger a cache write-back
    ");

    let RunResult { pipeline, mem, dcache, ..} = run_pipeline(&reset_stub(), mem);

    assert_eq_hex!(pipeline.regs.regs[9], 0xef, "failed to return");
    assert_eq_hex!(mem.get(&(0x1010)), Some(&0x20), "store failed");
    assert_eq!(dcache.dirty[4], true, "Line 4 should be dirty due to store");
    assert_eq!(dcache.tag[4], CacheTag::new(0x0000_0040), "Line 4 tag mismatch");
    assert_eq_hex!(dcache.dirty[0x101], false, "Line 257 should be clean after write-back");
    assert_eq_hex!(dcache.tag[0x101], CacheTag::new(0x0000_3010), "Line 257 tag mismatch");
}
