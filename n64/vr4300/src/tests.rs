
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

fn run_pipeline(insts: &[u32], data: HashMap<u32, u64>) -> Pipeline {
    let mut pipeline = pipeline::create();
    let mut icache = ICache::new();
    let mut dcache = DCache::new();
    let mut itlb = ITlb::new();

    for (addr, _) in data.iter() {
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
                assert!(addr & 0xf == 0, "Address must be 16-byte aligned");
                let data = [*data.get(&addr).unwrap_or(&0), *data.get(&(addr + 8)).unwrap_or(&0)];
                pipeline.dcache_fill_responce( data, 4, &mut dcache);
            },
            Err(ExitReason::Mem(MemoryReq::UncachedDataReadWord(addr))) => {
                let val = *data.get(&(addr & !0x7)).unwrap_or(&0);
                pipeline.uncached_data_responce(Some(val), 1);
            }
            Err(e) => panic!("Unexpected exit reason: {:?}", e),
        }

        // if pipeline.dc.writeback_reg != 0 {
        //     println!("  writing {:x} to ${}", pipeline.dc.alu_out, pipeline.dc.writeback_reg);
        // }
    }
    pipeline
}

#[test]
fn test_bypassing_ex() {
    let code = [
        i("addi $1, $zero, 0x10"),
        i("addi $2, $1, 0x20"),
        0, 0, 0
    ];

    let pipeline = run_pipeline(&code, HashMap::new());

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

    let pipeline = run_pipeline(&code, HashMap::new());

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


    let pipeline = run_pipeline(&code, mem);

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

    let pipeline = run_pipeline(&code, mem);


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
    mem.insert(0, 0x1234_5678_9abc_def0);


    let pipeline = run_pipeline(&code, mem);

    assert_eq_hex!(pipeline.regs.regs[1] as u32, 0x9abc_def0);
    assert_eq_hex!(pipeline.regs.regs[2] as u32, 0x1234_5678);
}
