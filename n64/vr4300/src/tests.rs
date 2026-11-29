

use super::*;

#[test]
fn test_assemble_instruction() {
    let opcode = instructions::assemble("addi", &["$t0", "$t1", "0x10"], 0).unwrap();
    let (inst, _) = instructions::decode(opcode);

    assert_eq!(inst.disassemble(0), "ADDI    $t0, $t1, 0x10");
}