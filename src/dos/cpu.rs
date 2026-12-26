//! An 80386 in real mode, as an interpreter.
//!
//! Protected mode is not implemented: switching to it stops the machine with a message.
//! There is no floating point unit, which programs find out by the usual test.

use super::bus::Bus;

pub const CF: u32 = 0x001;
pub const PF: u32 = 0x004;
pub const AF: u32 = 0x010;
pub const ZF: u32 = 0x040;
pub const SF: u32 = 0x080;
pub const TF: u32 = 0x100;
pub const IF: u32 = 0x200;
pub const DF: u32 = 0x400;
pub const OF: u32 = 0x800;
const AC: u32 = 0x4_0000;

pub const AX: usize = 0;
pub const CX: usize = 1;
pub const DX: usize = 2;
pub const BX: usize = 3;
pub const SP: usize = 4;
pub const BP: usize = 5;
pub const SI: usize = 6;
pub const DI: usize = 7;

pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;
const FS: usize = 4;
const GS: usize = 5;

/// First two bytes of the instruction, invalid on real processors, by which our BIOS and DOS
/// entry points call into Rust. The third byte is the number of the service.
pub const TRAP: [u8; 2] = [0xFE, 0x38];

/// Iterations of a repeated string instruction before interrupts are looked at again.
const REP_CHUNK: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// The program called service `.0`; `ip` is behind the call.
    Trap(u8),
    /// Something that this processor cannot do.
    Unsupported(&'static str),
}

enum Fault {
    /// An exception; the instruction is to be restarted by its handler.
    Exception(u8),
    Unsupported(&'static str),
}

type Exec<T = ()> = Result<T, Fault>;

/// What the ModR/M byte refers to.
#[derive(Clone, Copy)]
enum Place {
    Register(usize),
    /// Segment base and offset.
    Memory(u32, u32),
}

#[derive(Clone)]
pub struct Cpu {
    /// EAX, ECX, EDX, EBX, ESP, EBP, ESI, EDI.
    pub r: [u32; 8],
    /// ES, CS, SS, DS, FS, GS.
    pub s: [u16; 6],
    pub ip: u32,
    pub flags: u32,
    /// Waiting for an interrupt.
    pub halted: bool,
    /// Interrupts wait until after the next instruction (after STI and loading SS).
    shadow: bool,
    /// Instructions so far, counting each round of a repeated one.
    pub count: u64,

    // Of the current instruction:
    start: u32,
    segment: Option<usize>,
    /// Operand and address size prefixes.
    wide: bool,
    far: bool,
    /// 0, or the prefix 0xF2 or 0xF3.
    repeat: u8,
}

fn mask(size: u32) -> u32 {
    u32::MAX >> (32 - 8 * size)
}

fn sign(size: u32) -> u32 {
    1 << (8 * size - 1)
}

/// Sign-extends a value of `size` bytes.
fn extend(v: u32, size: u32) -> i32 {
    let shift = 32 - 8 * size;
    ((v << shift) as i32) >> shift
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            r: [0; 8],
            s: [0; 6],
            ip: 0,
            flags: 2,
            halted: false,
            shadow: false,
            count: 0,
            start: 0,
            segment: None,
            wide: false,
            far: false,
            repeat: 0,
        }
    }

    // --- Registers and flags ------------------------------------------------------------

    pub fn w(&self, i: usize) -> u16 {
        self.r[i] as u16
    }

    pub fn set_w(&mut self, i: usize, v: u16) {
        self.r[i] = self.r[i] & 0xFFFF_0000 | u32::from(v);
    }

    pub fn low(&self, i: usize) -> u8 {
        self.r[i] as u8
    }

    pub fn high(&self, i: usize) -> u8 {
        (self.r[i] >> 8) as u8
    }

    pub fn set_low(&mut self, i: usize, v: u8) {
        self.r[i] = self.r[i] & !0xFF | u32::from(v);
    }

    pub fn set_high(&mut self, i: usize, v: u8) {
        self.r[i] = self.r[i] & !0xFF00 | u32::from(v) << 8;
    }

    /// Register as encoded in instructions: byte registers 4 to 7 are AH, CH, DH and BH.
    fn reg(&self, i: usize, size: u32) -> u32 {
        match size {
            1 if i >= 4 => u32::from(self.high(i - 4)),
            _ => self.r[i] & mask(size),
        }
    }

    fn set_reg(&mut self, i: usize, size: u32, v: u32) {
        match size {
            1 if i >= 4 => self.set_high(i - 4, v as u8),
            1 => self.set_low(i, v as u8),
            2 => self.set_w(i, v as u16),
            _ => self.r[i] = v,
        }
    }

    pub fn flag(&self, f: u32) -> bool {
        self.flags & f != 0
    }

    pub fn set_flag(&mut self, f: u32, on: bool) {
        self.flags = if on { self.flags | f } else { self.flags & !f };
    }

    fn set_flags(&mut self, v: u32, size: u32) {
        let writable = if size == 2 { 0x7FD5 } else { 0x7FD5 | AC };
        self.flags = self.flags & !writable | v & writable | 2;
    }

    fn base(&self, s: usize) -> u32 {
        u32::from(self.s[s]) << 4
    }

    // --- Memory -------------------------------------------------------------------------

    fn load(&self, b: &mut Bus, base: u32, at: u32, size: u32) -> u32 {
        let wrap = if self.far { u32::MAX } else { 0xFFFF };
        if at & wrap <= wrap - (size - 1) {
            let a = base.wrapping_add(at & wrap);
            return match size {
                1 => b.read8(a).into(),
                2 => b.read16(a).into(),
                _ => b.read32(a),
            };
        }
        (0..size).fold(0, |v, i| {
            let a = base.wrapping_add(at.wrapping_add(i) & wrap);
            v | u32::from(b.read8(a)) << (8 * i)
        })
    }

    fn store(&self, b: &mut Bus, base: u32, at: u32, size: u32, v: u32) {
        let wrap = if self.far { u32::MAX } else { 0xFFFF };
        if at & wrap <= wrap - (size - 1) {
            let a = base.wrapping_add(at & wrap);
            return match size {
                1 => b.write8(a, v as u8),
                2 => b.write16(a, v as u16),
                _ => b.write32(a, v),
            };
        }
        for i in 0..size {
            b.write8(base.wrapping_add(at.wrapping_add(i) & wrap), (v >> (8 * i)) as u8);
        }
    }

    fn fetch(&mut self, b: &mut Bus, size: u32) -> u32 {
        let base = self.base(CS);
        let v = if self.ip <= 0x10000 - size {
            let a = base + self.ip;
            match size {
                1 => b.read8(a).into(),
                2 => b.read16(a).into(),
                _ => b.read32(a),
            }
        } else {
            (0..size)
                .fold(0, |v, i| v | u32::from(b.read8(base + ((self.ip + i) & 0xFFFF))) << (8 * i))
        };
        self.ip = (self.ip + size) & 0xFFFF;
        v
    }

    /// A sign-extended byte.
    fn fetch_short(&mut self, b: &mut Bus) -> u32 {
        extend(self.fetch(b, 1), 1) as u32
    }

    pub fn push(&mut self, b: &mut Bus, size: u32, v: u32) {
        let sp = self.w(SP).wrapping_sub(size as u16);
        self.set_w(SP, sp);
        for i in 0..size {
            let at = sp.wrapping_add(i as u16);
            b.write8(self.base(SS) + u32::from(at), (v >> (8 * i)) as u8);
        }
    }

    pub fn pop(&mut self, b: &mut Bus, size: u32) -> u32 {
        let sp = self.w(SP);
        let v = (0..size).fold(0, |v, i| {
            let at = sp.wrapping_add(i as u16);
            v | u32::from(b.read8(self.base(SS) + u32::from(at))) << (8 * i)
        });
        self.set_w(SP, sp.wrapping_add(size as u16));
        v
    }

    /// Reads the ModR/M byte and what belongs to it. Returns the register field as well.
    fn modrm(&mut self, b: &mut Bus) -> (usize, Place) {
        let m = self.fetch(b, 1) as usize;
        let (mode, reg, rm) = (m >> 6, m >> 3 & 7, m & 7);
        if mode == 3 {
            return (reg, Place::Register(rm));
        }
        let mut segment = DS;
        let at = if self.far {
            let mut base = rm;
            let mut at = 0;
            if rm == 4 {
                let sib = self.fetch(b, 1) as usize;
                base = sib & 7;
                let index = sib >> 3 & 7;
                if index != 4 {
                    at = self.r[index] << (sib >> 6);
                }
            }
            if base == 5 && mode == 0 {
                at = at.wrapping_add(self.fetch(b, 4));
            } else {
                at = at.wrapping_add(self.r[base]);
                if base == SP || base == BP {
                    segment = SS;
                }
            }
            match mode {
                1 => at.wrapping_add(self.fetch_short(b)),
                2 => at.wrapping_add(self.fetch(b, 4)),
                _ => at,
            }
        } else {
            let w = |i: usize| self.r[i];
            let at = match rm {
                0 => w(BX).wrapping_add(w(SI)),
                1 => w(BX).wrapping_add(w(DI)),
                2 => w(BP).wrapping_add(w(SI)),
                3 => w(BP).wrapping_add(w(DI)),
                4 => w(SI),
                5 => w(DI),
                6 if mode == 0 => 0,
                6 => w(BP),
                _ => w(BX),
            };
            if matches!(rm, 2 | 3) || rm == 6 && mode != 0 {
                segment = SS;
            }
            let displacement = match mode {
                0 if rm == 6 => self.fetch(b, 2),
                1 => self.fetch_short(b),
                2 => self.fetch(b, 2),
                _ => 0,
            };
            at.wrapping_add(displacement) & 0xFFFF
        };
        (reg, Place::Memory(self.base(self.segment.unwrap_or(segment)), at))
    }

    fn get(&self, b: &mut Bus, p: Place, size: u32) -> u32 {
        match p {
            Place::Register(i) => self.reg(i, size),
            Place::Memory(base, at) => self.load(b, base, at, size),
        }
    }

    fn put(&mut self, b: &mut Bus, p: Place, size: u32, v: u32) {
        match p {
            Place::Register(i) => self.set_reg(i, size, v),
            Place::Memory(base, at) => self.store(b, base, at, size, v),
        }
    }

    // --- Arithmetic ---------------------------------------------------------------------

    fn result_flags(&mut self, v: u32, size: u32) {
        self.set_flag(ZF, v & mask(size) == 0);
        self.set_flag(SF, v & sign(size) != 0);
        self.set_flag(PF, (v as u8).count_ones().is_multiple_of(2));
    }

    fn add(&mut self, x: u32, y: u32, carry: u32, size: u32) -> u32 {
        let sum = u64::from(x) + u64::from(y) + u64::from(carry);
        let v = sum as u32 & mask(size);
        self.set_flag(CF, sum > u64::from(mask(size)));
        self.set_flag(AF, (x ^ y ^ v) & 0x10 != 0);
        self.set_flag(OF, (x ^ v) & (y ^ v) & sign(size) != 0);
        self.result_flags(v, size);
        v
    }

    fn sub(&mut self, x: u32, y: u32, borrow: u32, size: u32) -> u32 {
        let v = x.wrapping_sub(y).wrapping_sub(borrow) & mask(size);
        self.set_flag(CF, u64::from(x) < u64::from(y) + u64::from(borrow));
        self.set_flag(AF, (x ^ y ^ v) & 0x10 != 0);
        self.set_flag(OF, (x ^ y) & (x ^ v) & sign(size) != 0);
        self.result_flags(v, size);
        v
    }

    fn logic(&mut self, v: u32, size: u32) -> u32 {
        self.flags &= !(CF | OF | AF);
        self.result_flags(v, size);
        v
    }

    /// ADD, OR, ADC, SBB, AND, SUB, XOR or CMP. None for CMP, which stores nothing.
    fn alu(&mut self, op: usize, x: u32, y: u32, size: u32) -> Option<u32> {
        let carry = self.flags & CF;
        Some(match op {
            0 => self.add(x, y, 0, size),
            1 => self.logic(x | y, size),
            2 => self.add(x, y, carry, size),
            3 => self.sub(x, y, carry, size),
            4 => self.logic(x & y, size),
            5 => self.sub(x, y, 0, size),
            6 => self.logic(x ^ y, size),
            _ => {
                self.sub(x, y, 0, size);
                return None;
            }
        })
    }

    fn increment(&mut self, x: u32, down: bool, size: u32) -> u32 {
        let carry = self.flags & CF;
        let v = if down { self.sub(x, 1, 0, size) } else { self.add(x, 1, 0, size) };
        self.flags = self.flags & !CF | carry;
        v
    }

    /// ROL, ROR, RCL, RCR, SHL, SHR, SHL, SAR.
    fn shift(&mut self, op: usize, x: u32, count: u32, size: u32) -> u32 {
        let (bits, count) = (8 * size, count & 31);
        if count == 0 {
            return x;
        }
        let (m, top) = (mask(size), sign(size));
        let wide = u64::from(x);
        match op {
            0 | 1 => {
                let n = if op == 0 { count % bits } else { (bits - count % bits) % bits };
                let v = if n == 0 { x } else { (x << n | x >> (bits - n)) & m };
                if op == 0 {
                    self.set_flag(CF, v & 1 != 0);
                    self.set_flag(OF, (v & top != 0) != (v & 1 != 0));
                } else {
                    self.set_flag(CF, v & top != 0);
                    self.set_flag(OF, (v ^ v << 1) & top != 0);
                }
                v
            }
            2 | 3 => {
                // The carry is one more bit, on top.
                let n = count % (bits + 1);
                let all = wide | u64::from(self.flags & CF) << bits;
                let n = if op == 2 { n } else { (bits + 1 - n) % (bits + 1) };
                let full = (1u64 << (bits + 1)) - 1;
                let turned = if n == 0 { all } else { (all << n | all >> (bits + 1 - n)) & full };
                let v = turned as u32 & m;
                let carry = turned >> bits & 1 != 0;
                self.set_flag(CF, carry);
                let of = if op == 2 { (v & top != 0) != carry } else { (v ^ v << 1) & top != 0 };
                self.set_flag(OF, of);
                v
            }
            5 | 7 => {
                let v = if op == 5 {
                    self.set_flag(CF, wide >> (count - 1) & 1 != 0);
                    self.set_flag(OF, x & top != 0);
                    (wide >> count) as u32
                } else {
                    let x = extend(x, size);
                    self.set_flag(CF, x >> (count - 1) & 1 != 0);
                    self.set_flag(OF, false);
                    (x >> count) as u32 & m
                };
                self.result_flags(v, size);
                v
            }
            _ => {
                let shifted = wide << count;
                let v = shifted as u32 & m;
                let carry = shifted >> bits & 1 != 0;
                self.set_flag(CF, carry);
                self.set_flag(OF, (v & top != 0) != carry);
                self.result_flags(v, size);
                v
            }
        }
    }

    /// SHLD or SHRD: shifts `x`, filling up with bits of `y`.
    fn double_shift(&mut self, right: bool, x: u32, y: u32, count: u32, size: u32) -> u32 {
        let (bits, count) = (8 * size, count & 31);
        if count == 0 || count > bits {
            return x;
        }
        let (x64, y64) = (u64::from(x), u64::from(y));
        let (v, carry) = if right {
            let all = y64 << bits | x64;
            ((all >> count) as u32 & mask(size), all >> (count - 1) & 1)
        } else {
            let all = x64 << bits | y64;
            ((all >> (bits - count)) as u32 & mask(size), x64 >> (bits - count) & 1)
        };
        self.set_flag(CF, carry != 0);
        self.set_flag(OF, (v ^ x) & sign(size) != 0);
        self.result_flags(v, size);
        v
    }

    fn signed_multiply(&mut self, x: u32, y: u32, size: u32) -> u32 {
        let product = i64::from(extend(x, size)) * i64::from(extend(y, size));
        let v = product as u32 & mask(size);
        let lost = product != i64::from(extend(v, size));
        self.set_flag(CF, lost);
        self.set_flag(OF, lost);
        v
    }

    /// MUL, IMUL, DIV or IDIV (4 to 7) of the accumulator.
    fn multiply_divide(&mut self, op: usize, y: u32, size: u32) -> Exec {
        let bits = 8 * size;
        let m = u64::from(mask(size));
        // AX, DX:AX or EDX:EAX.
        let double = if size == 1 {
            u64::from(self.w(AX))
        } else {
            u64::from(self.reg(DX, size)) << bits | u64::from(self.reg(AX, size))
        };
        let (low, high) = match op {
            4 | 5 => {
                let x = self.reg(AX, size);
                let product = if op == 4 {
                    u64::from(x) * u64::from(y)
                } else {
                    (i64::from(extend(x, size)) * i64::from(extend(y, size))) as u64
                };
                let (low, high) = (product & m, product >> bits & m);
                let lost = if op == 4 {
                    high != 0
                } else {
                    product as i64 != i64::from(extend(low as u32, size))
                };
                self.set_flag(CF, lost);
                self.set_flag(OF, lost);
                (low, high)
            }
            _ if y == 0 => return Err(Fault::Exception(0)),
            6 => {
                let (q, r) = (double / u64::from(y), double % u64::from(y));
                if q > m {
                    return Err(Fault::Exception(0));
                }
                (q, r)
            }
            _ => {
                let shift = 64 - 2 * bits;
                let x = ((double << shift) as i64) >> shift;
                let y = i64::from(extend(y, size));
                let (Some(q), Some(r)) = (x.checked_div(y), x.checked_rem(y)) else {
                    return Err(Fault::Exception(0));
                };
                if q != i64::from(extend(q as u32, size)) {
                    return Err(Fault::Exception(0));
                }
                (q as u64 & m, r as u64 & m)
            }
        };
        if size == 1 {
            self.set_w(AX, (low | high << 8) as u16);
        } else {
            self.set_reg(AX, size, low as u32);
            self.set_reg(DX, size, high as u32);
        }
        Ok(())
    }

    fn condition(&self, code: u32) -> bool {
        let f = |f| self.flag(f);
        let yes = match code >> 1 {
            0 => f(OF),
            1 => f(CF),
            2 => f(ZF),
            3 => f(CF) || f(ZF),
            4 => f(SF),
            5 => f(PF),
            6 => f(SF) != f(OF),
            _ => f(ZF) || f(SF) != f(OF),
        };
        yes != (code & 1 != 0)
    }

    /// Decimal adjustments: DAA, DAS, AAA, AAS (0x27, 0x2F, 0x37, 0x3F).
    fn adjust(&mut self, op: u32) {
        let (al, cf) = (self.low(AX), self.flag(CF));
        let low = al & 15 > 9 || self.flag(AF);
        if op >= 0x37 {
            if low {
                let ax = self.w(AX);
                self.set_w(
                    AX,
                    if op == 0x37 { ax.wrapping_add(0x106) } else { ax.wrapping_sub(0x106) },
                );
            }
            self.set_flag(AF, low);
            self.set_flag(CF, low);
            self.set_low(AX, self.low(AX) & 15);
            return;
        }
        let high = al > 0x99 || cf;
        let mut carry = high;
        let mut by = 0;
        if low {
            by += 6;
            if op == 0x2F {
                carry |= al < 6;
            }
        }
        if high {
            by += 0x60;
        }
        let v = if op == 0x27 { al.wrapping_add(by) } else { al.wrapping_sub(by) };
        self.set_low(AX, v);
        self.set_flag(AF, low);
        self.set_flag(CF, carry);
        self.result_flags(v.into(), 1);
    }

    // --- Control flow -------------------------------------------------------------------

    fn jump(&mut self, by: u32) {
        self.ip = self.ip.wrapping_add(by) & 0xFFFF;
    }

    /// Address of a byte of the current instruction.
    fn linear_start(&self, offset: u32) -> u32 {
        u32::from(self.s[CS]) * 16 + ((self.start + offset) & 0xFFFF)
    }

    fn far_jump(&mut self, cs: u32, ip: u32) {
        self.s[CS] = cs as u16;
        self.ip = ip & 0xFFFF;
    }

    /// Enters the handler of interrupt `n`.
    pub fn interrupt(&mut self, b: &mut Bus, n: u8) {
        self.push(b, 2, self.flags);
        self.push(b, 2, self.s[CS].into());
        self.push(b, 2, self.ip);
        self.flags &= !(IF | TF | AC);
        let at = u32::from(n) * 4;
        self.far_jump(b.read16(at + 2).into(), b.read16(at).into());
        self.halted = false;
    }

    pub fn accepts_interrupts(&self) -> bool {
        self.flag(IF) && !self.shadow
    }

    /// Runs one instruction.
    pub fn step(&mut self, b: &mut Bus) -> Event {
        self.start = self.ip;
        self.shadow = false;
        (self.segment, self.wide, self.far, self.repeat) = (None, false, false, 0);
        self.count += 1;
        let trace = self.flag(TF);
        match self.execute(b) {
            Ok(event) => {
                if trace && !self.shadow {
                    self.interrupt(b, 1);
                }
                event
            }
            Err(Fault::Exception(n)) => {
                self.ip = self.start;
                self.interrupt(b, n);
                Event::None
            }
            Err(Fault::Unsupported(what)) => {
                self.ip = self.start;
                Event::Unsupported(what)
            }
        }
    }

    fn execute(&mut self, b: &mut Bus) -> Exec<Event> {
        let mut prefixes = 0;
        let op = loop {
            let op = self.fetch(b, 1);
            match op {
                0x26 => self.segment = Some(ES),
                0x2E => self.segment = Some(CS),
                0x36 => self.segment = Some(SS),
                0x3E => self.segment = Some(DS),
                0x64 => self.segment = Some(FS),
                0x65 => self.segment = Some(GS),
                0x66 => self.wide = true,
                0x67 => self.far = true,
                0xF0 => {}
                0xF2 | 0xF3 => self.repeat = op as u8,
                _ => break op,
            }
            prefixes += 1;
            if prefixes > 14 {
                return Err(Fault::Exception(13));
            }
        };
        let word = if self.wide { 4 } else { 2 };
        // For most instructions the lowest bit tells bytes from words.
        let size = if op & 1 == 0 { 1 } else { word };
        let i = op as usize & 7;
        match op {
            0x00..=0x3F if op & 7 < 6 => {
                let alu = op as usize >> 3;
                match op & 7 {
                    0 | 1 => {
                        let (reg, place) = self.modrm(b);
                        let (x, y) = (self.get(b, place, size), self.reg(reg, size));
                        if let Some(v) = self.alu(alu, x, y, size) {
                            self.put(b, place, size, v);
                        }
                    }
                    2 | 3 => {
                        let (reg, place) = self.modrm(b);
                        let (x, y) = (self.reg(reg, size), self.get(b, place, size));
                        if let Some(v) = self.alu(alu, x, y, size) {
                            self.set_reg(reg, size, v);
                        }
                    }
                    _ => {
                        let (x, y) = (self.reg(AX, size), self.fetch(b, size));
                        if let Some(v) = self.alu(alu, x, y, size) {
                            self.set_reg(AX, size, v);
                        }
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                let v = self.s[op as usize >> 3].into();
                self.push(b, word, v);
            }
            0x07 | 0x17 | 0x1F => {
                let s = op as usize >> 3;
                self.s[s] = self.pop(b, word) as u16;
                self.shadow = s == SS;
            }
            0x0F => return self.extended(b, word),
            0x27 | 0x2F | 0x37 | 0x3F => self.adjust(op),
            0x40..=0x4F => {
                let v = self.increment(self.reg(i, word), op >= 0x48, word);
                self.set_reg(i, word, v);
            }
            0x50..=0x57 => self.push(b, word, self.r[i]),
            0x58..=0x5F => {
                let v = self.pop(b, word);
                self.set_reg(i, word, v);
            }
            0x60 => {
                let r = self.r;
                r.iter().for_each(|v| self.push(b, word, *v));
            }
            0x61 => {
                for i in (0..8).rev() {
                    let v = self.pop(b, word);
                    if i != SP {
                        self.set_reg(i, word, v);
                    }
                }
            }
            0x62 => {
                let (reg, place) = self.modrm(b);
                let Place::Memory(base, at) = place else { return Err(Fault::Exception(6)) };
                let low = extend(self.load(b, base, at, word), word);
                let high = extend(self.load(b, base, at.wrapping_add(word), word), word);
                if !(low..=high).contains(&extend(self.reg(reg, word), word)) {
                    return Err(Fault::Exception(5));
                }
            }
            0x68 => {
                let v = self.fetch(b, word);
                self.push(b, word, v);
            }
            0x6A => {
                let v = self.fetch_short(b);
                self.push(b, word, v);
            }
            0x69 | 0x6B => {
                let (reg, place) = self.modrm(b);
                let x = self.get(b, place, word);
                let y = if op == 0x69 { self.fetch(b, word) } else { self.fetch_short(b) };
                let v = self.signed_multiply(x, y & mask(word), word);
                self.set_reg(reg, word, v);
            }
            0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF => self.string(b, op, size),
            0x70..=0x7F => {
                let by = self.fetch_short(b);
                if self.condition(op & 15) {
                    self.jump(by);
                }
            }
            0x80..=0x83 => {
                let (alu, place) = self.modrm(b);
                let x = self.get(b, place, size);
                let y = match op {
                    0x83 => self.fetch_short(b) & mask(size),
                    _ => self.fetch(b, size),
                };
                if let Some(v) = self.alu(alu, x, y, size) {
                    self.put(b, place, size, v);
                }
            }
            0x84 | 0x85 => {
                let (reg, place) = self.modrm(b);
                let v = self.get(b, place, size) & self.reg(reg, size);
                self.logic(v, size);
            }
            0x86 | 0x87 => {
                let (reg, place) = self.modrm(b);
                let (x, y) = (self.get(b, place, size), self.reg(reg, size));
                self.put(b, place, size, y);
                self.set_reg(reg, size, x);
            }
            0x88 | 0x89 => {
                let (reg, place) = self.modrm(b);
                self.put(b, place, size, self.reg(reg, size));
            }
            0x8A | 0x8B => {
                let (reg, place) = self.modrm(b);
                let v = self.get(b, place, size);
                self.set_reg(reg, size, v);
            }
            0x8C => {
                let (reg, place) = self.modrm(b);
                let v = u32::from(*self.s.get(reg).ok_or(Fault::Exception(6))?);
                // Memory always gets 16 bits.
                let size = if matches!(place, Place::Register(_)) { word } else { 2 };
                self.put(b, place, size, v);
            }
            0x8D => {
                let (reg, place) = self.modrm(b);
                let Place::Memory(_, at) = place else { return Err(Fault::Exception(6)) };
                self.set_reg(reg, word, at);
            }
            0x8E => {
                let (reg, place) = self.modrm(b);
                if reg == CS || reg > GS {
                    return Err(Fault::Exception(6));
                }
                self.s[reg] = self.get(b, place, 2) as u16;
                self.shadow = reg == SS;
            }
            0x8F => {
                // An address based on ESP uses its value after the pop.
                let (before, v) = (self.r[SP], self.pop(b, word));
                let (what, place) = self.modrm(b);
                if what != 0 {
                    self.r[SP] = before;
                    return Err(Fault::Exception(6));
                }
                self.put(b, place, word, v);
            }
            0x90..=0x97 => {
                let (x, y) = (self.reg(AX, word), self.reg(i, word));
                self.set_reg(AX, word, y);
                self.set_reg(i, word, x);
            }
            0x98 => {
                let v = extend(self.reg(AX, word / 2), word / 2) as u32;
                self.set_reg(AX, word, v);
            }
            0x99 => {
                let v = if self.reg(AX, word) & sign(word) != 0 { u32::MAX } else { 0 };
                self.set_reg(DX, word, v);
            }
            0x9A => {
                let (ip, cs) = (self.fetch(b, word), self.fetch(b, 2));
                self.push(b, word, self.s[CS].into());
                self.push(b, word, self.ip);
                self.far_jump(cs, ip);
            }
            0x9B => {}
            0x9C => self.push(b, word, self.flags & 0xFC_FFFF),
            0x9D => {
                let v = self.pop(b, word);
                self.set_flags(v, word);
            }
            0x9E => {
                let kept = SF | ZF | AF | PF | CF;
                self.flags = self.flags & !kept | u32::from(self.high(AX)) & kept;
            }
            0x9F => self.set_high(AX, self.flags as u8),
            0xA0..=0xA3 => {
                let at = self.fetch(b, if self.far { 4 } else { 2 });
                let base = self.base(self.segment.unwrap_or(DS));
                if op < 0xA2 {
                    let v = self.load(b, base, at, size);
                    self.set_reg(AX, size, v);
                } else {
                    self.store(b, base, at, size, self.reg(AX, size));
                }
            }
            0xA8 | 0xA9 => {
                let v = self.fetch(b, size) & self.reg(AX, size);
                self.logic(v, size);
            }
            0xB0..=0xB7 => {
                let v = self.fetch(b, 1);
                self.set_reg(i, 1, v);
            }
            0xB8..=0xBF => {
                let v = self.fetch(b, word);
                self.set_reg(i, word, v);
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                let (shift, place) = self.modrm(b);
                let count = match op {
                    0xC0 | 0xC1 => self.fetch(b, 1),
                    0xD0 | 0xD1 => 1,
                    _ => self.reg(CX, 1),
                };
                let x = self.get(b, place, size);
                let v = self.shift(shift, x, count, size);
                self.put(b, place, size, v);
            }
            0xC2 | 0xC3 | 0xCA | 0xCB => {
                let release = if op & 1 == 0 { self.fetch(b, 2) as u16 } else { 0 };
                let ip = self.pop(b, word);
                let cs = if op >= 0xCA { self.pop(b, word) } else { self.s[CS].into() };
                self.far_jump(cs, ip);
                self.set_w(SP, self.w(SP).wrapping_add(release));
            }
            0xC4 | 0xC5 => self.load_far(b, if op == 0xC4 { ES } else { DS }, word)?,
            0xC6 | 0xC7 => {
                let (what, place) = self.modrm(b);
                if what != 0 {
                    return Err(Fault::Exception(6));
                }
                let v = self.fetch(b, size);
                self.put(b, place, size, v);
            }
            0xC8 => {
                let (space, level) = (self.fetch(b, 2) as u16, self.fetch(b, 1) & 31);
                self.push(b, word, self.r[BP]);
                let frame = self.r[SP];
                if level > 0 {
                    for _ in 1..level {
                        self.set_w(BP, self.w(BP).wrapping_sub(word as u16));
                        let v = self.load(b, self.base(SS), self.w(BP).into(), word);
                        self.push(b, word, v);
                    }
                    self.push(b, word, frame);
                }
                self.set_reg(BP, word, frame);
                self.set_w(SP, self.w(SP).wrapping_sub(space));
            }
            0xC9 => {
                self.set_w(SP, self.w(BP));
                let v = self.pop(b, word);
                self.set_reg(BP, word, v);
            }
            0xCC => self.interrupt(b, 3),
            0xCD => {
                let n = self.fetch(b, 1) as u8;
                self.interrupt(b, n);
            }
            0xCE => {
                if self.flag(OF) {
                    self.interrupt(b, 4);
                }
            }
            0xCF => {
                let ip = self.pop(b, word);
                let cs = self.pop(b, word);
                let flags = self.pop(b, word);
                self.far_jump(cs, ip);
                self.set_flags(flags, word);
            }
            0xD4 => {
                let base = self.fetch(b, 1) as u8;
                if base == 0 {
                    return Err(Fault::Exception(0));
                }
                let al = self.low(AX);
                self.set_high(AX, al / base);
                self.set_low(AX, al % base);
                self.result_flags((al % base).into(), 1);
            }
            0xD5 => {
                let base = self.fetch(b, 1) as u8;
                let v = self.high(AX).wrapping_mul(base).wrapping_add(self.low(AX));
                self.set_w(AX, v.into());
                self.result_flags(v.into(), 1);
            }
            0xD6 => {
                let v = if self.flag(CF) { 0xFF } else { 0 };
                self.set_low(AX, v);
            }
            0xD7 => {
                let base = self.base(self.segment.unwrap_or(DS));
                let at = self.r[BX].wrapping_add(self.low(AX).into());
                let v = self.load(b, base, at, 1);
                self.set_low(AX, v as u8);
            }
            // Floating point instructions do nothing without the unit.
            0xD8..=0xDF => {
                self.modrm(b);
            }
            0xE0..=0xE3 => {
                let by = self.fetch_short(b);
                let counter = if self.far { 4 } else { 2 };
                if op != 0xE3 {
                    let v = self.r[CX].wrapping_sub(1);
                    self.set_reg(CX, counter, v);
                }
                let zero = self.reg(CX, counter) == 0;
                let go = match op {
                    0xE0 => !zero && !self.flag(ZF),
                    0xE1 => !zero && self.flag(ZF),
                    0xE2 => !zero,
                    _ => zero,
                };
                if go {
                    self.jump(by);
                }
            }
            0xE4 | 0xE5 | 0xEC | 0xED => {
                let port = if op < 0xE8 { self.fetch(b, 1) as u16 } else { self.w(DX) };
                let v = b.port_in(port, size, self.count);
                self.set_reg(AX, size, v);
            }
            0xE6 | 0xE7 | 0xEE | 0xEF => {
                let port = if op < 0xE8 { self.fetch(b, 1) as u16 } else { self.w(DX) };
                b.port_out(port, size, self.reg(AX, size));
            }
            0xE8 => {
                let by = self.fetch(b, word);
                self.push(b, word, self.ip);
                self.jump(by);
            }
            0xE9 => {
                let by = self.fetch(b, word);
                self.jump(by);
            }
            0xEA => {
                let (ip, cs) = (self.fetch(b, word), self.fetch(b, 2));
                self.far_jump(cs, ip);
            }
            0xEB => {
                let by = self.fetch_short(b);
                self.jump(by);
            }
            0xF1 => self.interrupt(b, 1),
            0xF4 => self.halted = true,
            0xF5 => self.flags ^= CF,
            0xF6 | 0xF7 => {
                let (op, place) = self.modrm(b);
                let x = self.get(b, place, size);
                match op {
                    0 | 1 => {
                        let y = self.fetch(b, size);
                        self.logic(x & y, size);
                    }
                    2 => self.put(b, place, size, !x),
                    3 => {
                        let v = self.sub(0, x, 0, size);
                        self.put(b, place, size, v);
                    }
                    _ => self.multiply_divide(op, x, size)?,
                }
            }
            0xF8 | 0xF9 => self.set_flag(CF, op == 0xF9),
            0xFA => self.set_flag(IF, false),
            0xFB => {
                self.shadow = !self.flag(IF);
                self.set_flag(IF, true);
            }
            0xFC | 0xFD => self.set_flag(DF, op == 0xFD),
            0xFE | 0xFF => {
                let (what, place) = self.modrm(b);
                match (what, place) {
                    (0 | 1, _) => {
                        let x = self.get(b, place, size);
                        let v = self.increment(x, what == 1, size);
                        self.put(b, place, size, v);
                    }
                    (7, Place::Memory(..))
                        if op == 0xFE && b.read8(self.linear_start(1)) == 0x38 =>
                    {
                        // `TRAP`: the addressing form has no displacement, so its number is next.
                        return Ok(Event::Trap(self.fetch(b, 1) as u8));
                    }
                    _ if op == 0xFE => return Err(Fault::Exception(6)),
                    (2 | 4, _) => {
                        let to = self.get(b, place, word);
                        if what == 2 {
                            self.push(b, word, self.ip);
                        }
                        self.ip = to & 0xFFFF;
                    }
                    (3 | 5, Place::Memory(base, at)) => {
                        let ip = self.load(b, base, at, word);
                        let cs = self.load(b, base, at.wrapping_add(word), 2);
                        if what == 3 {
                            self.push(b, word, self.s[CS].into());
                            self.push(b, word, self.ip);
                        }
                        self.far_jump(cs, ip);
                    }
                    (6, _) => {
                        let v = self.get(b, place, word);
                        self.push(b, word, v);
                    }
                    _ => return Err(Fault::Exception(6)),
                }
            }
            _ => return Err(Fault::Exception(6)),
        }
        Ok(Event::None)
    }

    /// LES and its relatives.
    fn load_far(&mut self, b: &mut Bus, segment: usize, word: u32) -> Exec {
        let (reg, place) = self.modrm(b);
        let Place::Memory(base, at) = place else { return Err(Fault::Exception(6)) };
        let v = self.load(b, base, at, word);
        self.s[segment] = self.load(b, base, at.wrapping_add(word), 2) as u16;
        self.set_reg(reg, word, v);
        self.shadow = segment == SS;
        Ok(())
    }

    /// INS, OUTS, MOVS, CMPS, STOS, LODS and SCAS, once or repeated.
    fn string(&mut self, b: &mut Bus, op: u32, size: u32) {
        let counter = if self.far { 4 } else { 2 };
        let step = if self.flag(DF) { size.wrapping_neg() } else { size };
        let (from, to) = (self.base(self.segment.unwrap_or(DS)), self.base(ES));
        let mut rounds = 0;
        loop {
            if self.repeat != 0 {
                let left = self.reg(CX, counter);
                if left == 0 {
                    return;
                }
                if rounds == REP_CHUNK {
                    // Come back to it after looking at interrupts.
                    self.ip = self.start;
                    return;
                }
                self.set_reg(CX, counter, left.wrapping_sub(1));
                self.count += u64::from(rounds & 3 == 3);
            }
            rounds += 1;
            let (si, di) = (self.r[SI], self.r[DI]);
            let (mut read, mut wrote) = (false, false);
            match op & !1 {
                0x6C => {
                    let v = b.port_in(self.w(DX), size, self.count);
                    self.store(b, to, di, size, v);
                    wrote = true;
                }
                0x6E => {
                    let v = self.load(b, from, si, size);
                    b.port_out(self.w(DX), size, v);
                    read = true;
                }
                0xA4 => {
                    let v = self.load(b, from, si, size);
                    self.store(b, to, di, size, v);
                    (read, wrote) = (true, true);
                }
                0xA6 => {
                    let (x, y) = (self.load(b, from, si, size), self.load(b, to, di, size));
                    self.sub(x, y, 0, size);
                    (read, wrote) = (true, true);
                }
                0xAA => {
                    self.store(b, to, di, size, self.reg(AX, size));
                    wrote = true;
                }
                0xAC => {
                    let v = self.load(b, from, si, size);
                    self.set_reg(AX, size, v);
                    read = true;
                }
                _ => {
                    let y = self.load(b, to, di, size);
                    self.sub(self.reg(AX, size), y, 0, size);
                    wrote = true;
                }
            }
            if read {
                self.set_reg(SI, counter, si.wrapping_add(step));
            }
            if wrote {
                self.set_reg(DI, counter, di.wrapping_add(step));
            }
            let compares = matches!(op & !1, 0xA6 | 0xAE);
            if self.repeat == 0 || compares && self.flag(ZF) != (self.repeat == 0xF3) {
                return;
            }
        }
    }

    /// Instructions that start with 0x0F.
    fn extended(&mut self, b: &mut Bus, word: u32) -> Exec<Event> {
        let op = self.fetch(b, 1);
        let size = if op & 1 == 0 { 1 } else { word };
        match op {
            0x01 => {
                let (what, place) = self.modrm(b);
                match (what, place) {
                    // The descriptor tables matter only to protected mode.
                    (0 | 1, Place::Memory(base, at)) => {
                        self.store(b, base, at, 2, if what == 1 { 0x3FF } else { 0 });
                        self.store(b, base, at.wrapping_add(2), 4, 0);
                    }
                    (2 | 3, Place::Memory(..)) => {}
                    (4, _) => self.put(b, place, 2, 0x10),
                    (6, _) => {
                        if self.get(b, place, 2) & 1 != 0 {
                            return Err(Fault::Unsupported("protected mode"));
                        }
                    }
                    _ => return Err(Fault::Exception(6)),
                }
            }
            0x06 | 0x08 | 0x09 => {}
            0x20..=0x23 => {
                let (_, place) = self.modrm(b);
                let Place::Register(rm) = place else { return Err(Fault::Exception(6)) };
                match op {
                    0x20 => self.r[rm] = 0x10,
                    0x21 => self.r[rm] = 0,
                    0x22 if self.r[rm] & 1 != 0 => {
                        return Err(Fault::Unsupported("protected mode"));
                    }
                    _ => {}
                }
            }
            0x80..=0x8F => {
                let by = self.fetch(b, word);
                if self.condition(op & 15) {
                    self.jump(by);
                }
            }
            0x90..=0x9F => {
                let (_, place) = self.modrm(b);
                let v = self.condition(op & 15).into();
                self.put(b, place, 1, v);
            }
            0xA0 | 0xA8 => self.push(b, word, self.s[if op == 0xA0 { FS } else { GS }].into()),
            0xA1 | 0xA9 => {
                self.s[if op == 0xA1 { FS } else { GS }] = self.pop(b, word) as u16;
            }
            0xA3 | 0xAB | 0xB3 | 0xBB | 0xBA => {
                let (reg, mut place) = self.modrm(b);
                let (what, bit) = if op == 0xBA {
                    if reg < 4 {
                        return Err(Fault::Exception(6));
                    }
                    (reg & 3, self.fetch(b, 1))
                } else {
                    let bit = self.reg(reg, word);
                    // Memory operands are strings of bits of any length.
                    if let Place::Memory(base, at) = place {
                        let units = extend(bit, word) >> if word == 4 { 5 } else { 4 };
                        let at = at.wrapping_add((units * word as i32) as u32);
                        place = Place::Memory(base, at);
                    }
                    (op as usize >> 3 & 3, bit)
                };
                let bit = 1 << (bit & (8 * word - 1));
                let x = self.get(b, place, word);
                self.set_flag(CF, x & bit != 0);
                match what {
                    0 => {}
                    1 => self.put(b, place, word, x | bit),
                    2 => self.put(b, place, word, x & !bit),
                    _ => self.put(b, place, word, x ^ bit),
                }
            }
            0xA4 | 0xA5 | 0xAC | 0xAD => {
                let (reg, place) = self.modrm(b);
                let count = if op & 1 == 0 { self.fetch(b, 1) } else { self.reg(CX, 1) };
                let (x, y) = (self.get(b, place, word), self.reg(reg, word));
                let v = self.double_shift(op >= 0xAC, x, y, count, word);
                self.put(b, place, word, v);
            }
            0xAF => {
                let (reg, place) = self.modrm(b);
                let y = self.get(b, place, word);
                let v = self.signed_multiply(self.reg(reg, word), y, word);
                self.set_reg(reg, word, v);
            }
            0xB0 | 0xB1 => {
                let (reg, place) = self.modrm(b);
                let (x, old) = (self.reg(AX, size), self.get(b, place, size));
                self.sub(x, old, 0, size);
                if x == old {
                    self.put(b, place, size, self.reg(reg, size));
                } else {
                    self.set_reg(AX, size, old);
                }
            }
            0xB2 => self.load_far(b, SS, word)?,
            0xB4 => self.load_far(b, FS, word)?,
            0xB5 => self.load_far(b, GS, word)?,
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                let (reg, place) = self.modrm(b);
                let from = 1 + (op & 1);
                let x = self.get(b, place, from);
                let v = if op < 0xB8 { x } else { extend(x, from) as u32 };
                self.set_reg(reg, word, v);
            }
            0xBC | 0xBD => {
                let (reg, place) = self.modrm(b);
                let x = self.get(b, place, word);
                self.set_flag(ZF, x == 0);
                if x != 0 {
                    let v = if op == 0xBC { x.trailing_zeros() } else { x.ilog2() };
                    self.set_reg(reg, word, v);
                }
            }
            0xC0 | 0xC1 => {
                let (reg, place) = self.modrm(b);
                let (x, y) = (self.get(b, place, size), self.reg(reg, size));
                let v = self.add(x, y, 0, size);
                self.set_reg(reg, size, x);
                self.put(b, place, size, v);
            }
            0xC8..=0xCF => {
                let i = op as usize & 7;
                // Of 16 bits it is undefined; real processors clear them.
                match word {
                    4 => self.r[i] = self.r[i].swap_bytes(),
                    _ => self.set_w(i, 0),
                }
            }
            _ => return Err(Fault::Exception(6)),
        }
        Ok(Event::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Instructions with random operands, run on a real processor (an AMD Ryzen, in 16-bit
    /// segments). Each record: 16 bytes of code, 8 registers and the flags before, the same
    /// after, IP, the signal (5: none, 4: invalid instruction, 8: division) with a flag for how
    /// memory was filled, a hash of memory afterwards, the flags that are defined, and the
    /// number that memory was filled from.
    const RECORDED: &[u8] = include_bytes!("cpu_recorded.bin");
    const SIZE: usize = 16 + 23 * 4;

    #[test]
    fn like_a_real_processor() {
        const BASE: usize = 0x2_0000;
        const START: usize = BASE + 0x9000;
        let mut b = Bus::new();
        for (n, record) in RECORDED.as_chunks::<SIZE>().0.iter().enumerate() {
            let (code, values) = record.split_at(16);
            let v: Vec<u32> =
                values.as_chunks::<4>().0.iter().map(|v| u32::from_le_bytes(*v)).collect();
            let [ref before @ .., _, _] = v[..11] else { unreachable!() };
            // The upper half of ESP is not kept in 16-bit segments.
            let mut after = v[9..17].to_vec();
            after[SP] &= 0xFFFF;
            let flags = before[8];
            let [flags_after, ip, end, hash, defined, mut seed] = v[17..] else { unreachable!() };
            for word in b.ram[BASE..BASE + 0x1_0000].as_chunks_mut::<4>().0 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *word = seed.to_le_bytes();
            }
            if end >> 16 != 0 {
                b.ram[BASE + 0x1000..BASE + 0x4000].fill(0x55);
            }
            b.ram[START..START + 256].fill(0xCC);
            b.ram[START..START + 16].copy_from_slice(code);
            for i in 0..32 {
                b.write32(i * 4, 0xF000_0000 | (i * 16));
            }
            let mut c = Cpu::new();
            c.r.copy_from_slice(&before[..8]);
            (c.s, c.ip, c.flags) = ([0x2000; 6], 0x9000, flags | 2 | IF);
            for _ in 0..50 {
                c.step(&mut b);
                if c.ip != 0x9000 || c.s[CS] != 0x2000 {
                    break;
                }
            }
            let what = format!("record {n}: {code:02X?}");
            let vector = (c.s[CS] == 0xF000).then_some(c.ip / 16);
            match end & 0xFFFF {
                4 => assert_eq!(vector, Some(6), "{what}"),
                8 => assert_eq!(vector, Some(0), "{what}"),
                _ => {
                    c.r[SP] &= 0xFFFF;
                    assert_eq!((vector, &c.r[..], c.ip), (None, &after[..], ip), "{what}");
                    assert_eq!(c.flags & defined, flags_after & defined, "{what}");
                    let memory = &b.ram[BASE..BASE + 0x1_0000];
                    let found = memory
                        .iter()
                        .fold(2_166_136_261, |h, v| (h ^ u32::from(*v)).wrapping_mul(16_777_619));
                    assert!(hash == 0 || hash == found, "{what}: memory");
                }
            }
        }
    }
}
