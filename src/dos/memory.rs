//! Memory for programs: the chain of blocks below 640 KB, and XMS above 1 MB.

use super::Machine;
use super::bus::EXTENDED;
use super::cpu::{AX, BX, DS, DX, SI};

/// Segment of the first block's header.
pub const FIRST: u16 = 0x0200;
/// Where conventional memory ends.
const TOP: u16 = 0xA000;

pub const NO_MEMORY: u16 = 8;
const DESTROYED: u16 = 7;
const BAD_BLOCK: u16 = 9;

struct Block {
    /// Of the header; the memory itself is one further.
    at: u16,
    owner: u16,
    size: u16,
    last: bool,
}

impl Machine {
    pub(super) fn init_memory(&mut self) {
        self.write_block(&Block { at: FIRST, owner: 0, size: TOP - FIRST - 1, last: true });
    }

    fn write_block(&mut self, m: &Block) {
        let a = u32::from(m.at) * 16;
        self.bus.write8(a, if m.last { b'Z' } else { b'M' });
        self.bus.write16(a + 1, m.owner);
        self.bus.write16(a + 3, m.size);
    }

    fn block(&mut self, at: u16) -> Result<Block, u16> {
        let a = u32::from(at) * 16;
        let last = match self.bus.read8(a) {
            b'M' => false,
            b'Z' => true,
            _ => return Err(DESTROYED),
        };
        Ok(Block { at, owner: self.bus.read16(a + 1), size: self.bus.read16(a + 3), last })
    }

    /// All blocks, with free neighbours joined.
    fn blocks(&mut self) -> Result<Vec<Block>, u16> {
        let mut out: Vec<Block> = Vec::new();
        let mut at = FIRST;
        loop {
            let m = self.block(at)?;
            let (last, next) = (m.last, u32::from(at) + 1 + u32::from(m.size));
            match out.last_mut() {
                Some(p) if p.owner == 0 && m.owner == 0 => {
                    p.size += m.size + 1;
                    p.last = m.last;
                    let joined = Block { ..*p };
                    self.write_block(&joined);
                }
                _ => out.push(m),
            }
            if last {
                return Ok(out);
            }
            at = u16::try_from(next).ok().filter(|n| *n < TOP).ok_or(DESTROYED)?;
        }
    }

    /// Size of the largest free block, in paragraphs.
    pub(super) fn largest(&mut self) -> u16 {
        let blocks = self.blocks().unwrap_or_default();
        blocks.iter().filter(|m| m.owner == 0).map(|m| m.size).max().unwrap_or(0)
    }

    /// Reserves paragraphs and returns their segment.
    pub(super) fn allocate(&mut self, size: u16, owner: u16) -> Result<u16, u16> {
        let mut free = self.blocks()?;
        free.retain(|m| m.owner == 0 && m.size >= size);
        // First fit, best fit or last fit.
        let m = match self.strategy & 3 {
            0 => free.into_iter().next(),
            1 => free.into_iter().min_by_key(|m| m.size),
            _ => free.pop(),
        };
        let mut m = m.ok_or(NO_MEMORY)?;
        if self.strategy & 3 >= 2 && m.size > size {
            let rest = m.size - size - 1;
            self.write_block(&Block { size: rest, last: false, ..m });
            m = Block { at: m.at + rest + 1, size, ..m };
        }
        let at = m.at;
        self.cut(m, size, owner);
        Ok(at + 1)
    }

    /// Gives `size` paragraphs of a block to `owner` and frees the rest.
    fn cut(&mut self, m: Block, size: u16, owner: u16) {
        if m.size > size {
            let rest =
                Block { at: m.at + 1 + size, owner: 0, size: m.size - size - 1, last: m.last };
            self.write_block(&rest);
            self.write_block(&Block { owner, size, last: false, ..m });
        } else {
            self.write_block(&Block { owner, ..m });
        }
    }

    fn owned(&mut self, segment: u16) -> Result<Block, u16> {
        let at = segment.wrapping_sub(1);
        self.blocks()?.into_iter().find(|m| m.at == at && m.owner != 0).ok_or(BAD_BLOCK)
    }

    pub(super) fn release(&mut self, segment: u16) -> Result<(), u16> {
        let m = self.owned(segment)?;
        self.write_block(&Block { owner: 0, ..m });
        self.blocks().map(|_| ())
    }

    /// Changes the size of a block; on failure the error and the largest size possible.
    pub(super) fn resize(&mut self, segment: u16, size: u16) -> Result<(), (u16, u16)> {
        let m = self.owned(segment).map_err(|e| (e, 0))?;
        let next =
            self.blocks().map_err(|e| (e, 0))?.into_iter().find(|n| n.at == m.at + 1 + m.size);
        let owner = m.owner;
        let room = match next {
            Some(n) if n.owner == 0 => Block { size: m.size + 1 + n.size, last: n.last, ..m },
            _ => m,
        };
        if size > room.size {
            return Err((NO_MEMORY, room.size));
        }
        self.cut(room, size, owner);
        self.blocks().map(|_| ()).map_err(|e| (e, 0))
    }

    pub(super) fn set_owner(&mut self, segment: u16, owner: u16, name: &[u8]) {
        let a = u32::from(segment - 1) * 16;
        self.bus.write16(a + 1, owner);
        let mut padded = [0; 8];
        for (p, c) in padded.iter_mut().zip(name) {
            *p = *c;
        }
        self.bus.write_bytes(a + 8, &padded);
    }

    /// Frees all that a program had.
    pub(super) fn release_all(&mut self, owner: u16) {
        for m in self.blocks().unwrap_or_default() {
            if m.owner == owner {
                self.write_block(&Block { owner: 0, ..m });
            }
        }
        let _ = self.blocks();
    }
}

// --- XMS ----------------------------------------------------------------------------------

struct Extended {
    handle: u16,
    /// Address and size in KB, above the high memory area.
    at: u32,
    size: u32,
    locks: u8,
}

#[derive(Default)]
pub struct Xms {
    blocks: Vec<Extended>,
    high_taken: bool,
    a20_uses: u32,
}

/// The high memory area is not part of it.
const FIRST_KB: u32 = 1024 + 64;
const TOTAL_KB: u32 = (EXTENDED / 1024) as u32 - 64;

impl Xms {
    /// Free ranges, as address and size in KB.
    fn holes(&self) -> Vec<(u32, u32)> {
        let mut used: Vec<_> = self.blocks.iter().map(|b| (b.at, b.size)).collect();
        used.sort_unstable();
        used.push((FIRST_KB + TOTAL_KB, 0));
        let mut at = FIRST_KB;
        let mut out = Vec::new();
        for (start, size) in used {
            if start > at {
                out.push((at, start - at));
            }
            at = start + size;
        }
        out
    }

    fn find(&mut self, handle: u16) -> Result<&mut Extended, u8> {
        self.blocks.iter_mut().find(|b| b.handle == handle).ok_or(0xA2)
    }

    fn allocate(&mut self, size: u32) -> Result<u16, u8> {
        let hole = self.holes().into_iter().find(|h| h.1 >= size);
        let at = match hole {
            Some((at, _)) => at,
            None if size == 0 => FIRST_KB,
            None => return Err(0xA0),
        };
        let mut free = (1..=128).filter(|h| self.blocks.iter().all(|b| b.handle != *h));
        let handle = free.next().ok_or(0xA1)?;
        self.blocks.push(Extended { handle, at, size, locks: 0 });
        Ok(handle)
    }
}

impl Machine {
    pub(super) fn xms_call(&mut self) {
        let function = self.cpu.high(AX);
        let result = self.xms_function(function);
        match result {
            Ok(v) => self.cpu.set_w(AX, v),
            Err(code) => {
                self.cpu.set_w(AX, 0);
                self.cpu.set_low(BX, code);
            }
        }
    }

    fn xms_function(&mut self, function: u8) -> Result<u16, u8> {
        let dx = self.cpu.w(DX);
        match function {
            0x00 => {
                self.cpu.set_w(BX, 0x0300);
                self.cpu.set_w(DX, 1);
                return Ok(0x0300);
            }
            0x01 if self.xms.high_taken => return Err(0x91),
            0x01 => self.xms.high_taken = true,
            0x02 if !self.xms.high_taken => return Err(0x93),
            0x02 => self.xms.high_taken = false,
            0x03 => self.bus.a20 = true,
            0x04 => self.bus.a20 = false,
            0x05 => {
                self.xms.a20_uses += 1;
                self.bus.a20 = true;
            }
            0x06 => {
                self.xms.a20_uses = self.xms.a20_uses.saturating_sub(1);
                self.bus.a20 = self.xms.a20_uses > 0;
            }
            0x07 => {
                self.cpu.set_low(BX, 0);
                return Ok(self.bus.a20.into());
            }
            0x08 => {
                let holes = self.xms.holes();
                self.cpu.set_w(DX, holes.iter().map(|h| h.1).sum::<u32>() as u16);
                self.cpu.set_low(BX, 0);
                return Ok(holes.iter().map(|h| h.1).max().unwrap_or(0) as u16);
            }
            0x09 => {
                let handle = self.xms.allocate(dx.into())?;
                self.cpu.set_w(DX, handle);
            }
            0x0A => {
                if self.xms.find(dx)?.locks > 0 {
                    return Err(0xAB);
                }
                self.xms.blocks.retain(|b| b.handle != dx);
            }
            0x0B => self.xms_move()?,
            0x0C => {
                let block = self.xms.find(dx)?;
                block.locks = block.locks.checked_add(1).ok_or(0xAC)?;
                let address = block.at * 1024;
                self.cpu.set_w(DX, (address >> 16) as u16);
                self.cpu.set_w(BX, address as u16);
            }
            0x0D => {
                let block = self.xms.find(dx)?;
                block.locks = block.locks.checked_sub(1).ok_or(0xAA)?;
            }
            0x0E => {
                let used = self.xms.blocks.len() as u16;
                let block = self.xms.find(dx)?;
                let (locks, size) = (block.locks, block.size as u16);
                self.cpu.set_w(BX, u16::from(locks) << 8 | (128 - used));
                self.cpu.set_w(DX, size);
            }
            0x0F => {
                let size = u32::from(self.cpu.w(BX));
                let block = self.xms.find(dx)?;
                if block.locks > 0 {
                    return Err(0xAB);
                }
                let (old_at, old) = (block.at, block.size);
                if size <= old {
                    block.size = size;
                } else {
                    // Its own room counts as free for this.
                    block.size = 0;
                    let hole = self.xms.holes().into_iter().find(|h| h.1 >= size);
                    let block = self.xms.find(dx)?;
                    let Some((at, _)) = hole else {
                        block.size = old;
                        return Err(0xA0);
                    };
                    (block.at, block.size) = (at, size);
                    let from = old_at as usize * 1024;
                    self.bus.ram.copy_within(from..from + old as usize * 1024, at as usize * 1024);
                }
            }
            0x10 | 0x11 => {
                self.cpu.set_w(DX, 0);
                return Err(0xB1);
            }
            _ => return Err(0x80),
        }
        Ok(1)
    }

    fn xms_move(&mut self) -> Result<(), u8> {
        let table = self.at(DS, SI);
        let size = self.bus.read32(table);
        let mut place = |at: u32, no_handle: u8, no_offset: u8| -> Result<(u32, bool), u8> {
            let (handle, offset) = (self.bus.read16(at), self.bus.read32(at + 2));
            if handle == 0 {
                // Handle 0 means a real mode address.
                return Ok(((offset >> 16) * 16 + (offset & 0xFFFF), false));
            }
            let block = self.xms.find(handle).map_err(|_| no_handle)?;
            match offset.checked_add(size) {
                Some(end) if end <= block.size * 1024 => Ok((block.at * 1024 + offset, true)),
                _ => Err(no_offset),
            }
        };
        let (from, from_high) = place(table + 4, 0xA3, 0xA4)?;
        let (to, to_high) = place(table + 10, 0xA5, 0xA6)?;
        if size > EXTENDED as u32 {
            return Err(0xA7);
        }
        let a20 = std::mem::replace(&mut self.bus.a20, true);
        if from_high && to_high {
            let from = from as usize;
            self.bus.ram.copy_within(from..from + size as usize, to as usize);
        } else {
            let data = self.bus.read_bytes(from, size as usize);
            self.bus.write_bytes(to, &data);
        }
        self.bus.a20 = a20;
        Ok(())
    }
}
