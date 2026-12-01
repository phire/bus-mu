
#[derive(Clone, PartialEq)]
pub struct RegFile {
    pub(crate) regs: [u64; 32],
    pub(crate) ex_bypass: Bypass,
    pub(crate) dc_bypass: Bypass,
}

impl RegFile {
    pub(super) fn new() -> RegFile {
        RegFile {
            regs: [0; 32],
            ex_bypass: Bypass::new(),
            dc_bypass: Bypass::new(),
        }
    }

    pub(super) fn read(&self, reg: u8) -> u64 {
        if let Some(val) = self.ex_bypass.check(reg) {
            val
        } else if let Some(val) = self.dc_bypass.check(reg) {
            val
        } else {
            self.regs[reg as usize]
        }
    }
    pub(super) fn write(&mut self, reg: u8, val: u64) {
        if reg != 0 {
            //println!("Writing {} = {:#08x}", MIPS_REG_NAMES[reg as usize], val);
            self.regs[reg as usize] = val;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Bypass {
    reg: u8,
    val: u64,
}

impl Bypass {
    fn new() -> Bypass {
        Bypass {
            reg: 0xff,
            val: 0,
        }
    }

    pub fn check(&self, reg: u8) -> Option<u64> {
        if self.reg == reg {
            Some(self.val)
        } else {
            None
        }
    }

    pub fn set(&mut self, reg: u8, val: u64) {
        if reg == 0 {
            self.reg = 0xff;
        } else {
            self.reg = reg;
            self.val = val;
        }
    }
}