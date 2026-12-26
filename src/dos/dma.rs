//! The two DMA controllers, which let the sound card read memory by itself.

#[derive(Clone, Copy, Default)]
struct Channel {
    base: u16,
    base_count: u16,
    address: u16,
    count: u16,
    page: u8,
    mode: u8,
    masked: bool,
    /// The last byte went through and the program has not asked yet.
    complete: bool,
}

pub struct Dma {
    channels: [Channel; 8],
    /// Of each controller: whether the next byte is the high one.
    high: [bool; 2],
}

/// Ports 80h to 8Fh, for channels 0 to 7.
const PAGES: [u16; 8] = [0x87, 0x83, 0x81, 0x82, 0x8F, 0x8B, 0x89, 0x8A];

impl Dma {
    pub fn new() -> Self {
        let channel = Channel { masked: true, ..Channel::default() };
        Self { channels: [channel; 8], high: [false; 2] }
    }

    /// The controller and its register for a port.
    fn place(port: u16) -> (usize, u16) {
        if port < 0x10 { (0, port) } else { (1, (port - 0xC0) / 2) }
    }

    pub fn read(&mut self, port: u16) -> u8 {
        if let Some(i) = PAGES.iter().position(|p| *p == port) {
            return self.channels[i].page;
        }
        if (0x80..0xC0).contains(&port) {
            return 0xFF;
        }
        let (chip, register) = Self::place(port);
        let channels = &mut self.channels[chip * 4..][..4];
        match register {
            0..8 => {
                let c = channels[usize::from(register / 2)];
                let v = if register & 1 == 0 { c.address } else { c.count };
                self.high[chip] = !self.high[chip];
                if self.high[chip] { v as u8 } else { (v >> 8) as u8 }
            }
            8 => (0..)
                .zip(channels)
                .map(|(i, c)| u8::from(std::mem::take(&mut c.complete)) << i)
                .sum(),
            15 => (0..).zip(channels).map(|(i, c)| u8::from(c.masked) << i).sum(),
            _ => 0,
        }
    }

    pub fn write(&mut self, port: u16, v: u8) {
        if let Some(i) = PAGES.iter().position(|p| *p == port) {
            self.channels[i].page = v;
        }
        if (0x80..0xC0).contains(&port) {
            return;
        }
        let (chip, register) = Self::place(port);
        let channels = &mut self.channels[chip * 4..][..4];
        let one = &mut channels[usize::from(v & 3)];
        match register {
            0..8 => {
                let c = &mut channels[usize::from(register / 2)];
                let (base, now) = if register & 1 == 0 {
                    (&mut c.base, &mut c.address)
                } else {
                    (&mut c.base_count, &mut c.count)
                };
                let mut bytes = base.to_le_bytes();
                bytes[usize::from(self.high[chip])] = v;
                *base = u16::from_le_bytes(bytes);
                *now = *base;
                self.high[chip] = !self.high[chip];
            }
            10 => one.masked = v & 4 != 0,
            11 => one.mode = v,
            12 => self.high[chip] = false,
            13 => {
                channels.iter_mut().for_each(|c| (c.masked, c.complete) = (true, false));
                self.high[chip] = false;
            }
            14 => channels.iter_mut().for_each(|c| c.masked = false),
            15 => (0..).zip(channels).for_each(|(i, c)| c.masked = v >> i & 1 != 0),
            _ => {}
        }
    }

    /// Where the channel's next byte or, from channel 4 on, word is. `None` if it is not ready.
    pub fn next(&mut self, channel: usize) -> Option<usize> {
        let c = &mut self.channels[channel];
        if c.masked {
            return None;
        }
        let (page, address) = (usize::from(c.page), usize::from(c.address));
        let at =
            if channel < 4 { page << 16 | address } else { (page & 0xFE) << 16 | address << 1 };
        c.address =
            if c.mode & 0x20 == 0 { c.address.wrapping_add(1) } else { c.address.wrapping_sub(1) };
        c.count = c.count.wrapping_sub(1);
        if c.count == 0xFFFF {
            c.complete = true;
            if c.mode & 0x10 != 0 {
                (c.address, c.count) = (c.base, c.base_count);
            } else {
                c.masked = true;
            }
        }
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_repeated_transfers() {
        let mut d = Dma::new();
        let program = |d: &mut Dma, mode| {
            for (port, v) in [
                (10, 5),
                (12, 0),
                (11, mode),
                (2, 0xFE),
                (2, 0xFF),
                (0x83, 3),
                (3, 1),
                (3, 0),
                (10, 1),
            ] {
                d.write(port, v);
            }
        };
        program(&mut d, 0x49);
        assert_eq!([d.next(1), d.next(1), d.next(1)], [Some(0x3FFFE), Some(0x3FFFF), None]);
        assert_eq!((d.read(8), d.read(8)), (2, 0));
        program(&mut d, 0x59);
        assert_eq!(
            [d.next(1), d.next(1), d.next(1)],
            [Some(0x3FFFE), Some(0x3FFFF), Some(0x3FFFE)]
        );
        d.write(12, 0);
        assert_eq!((d.read(3), d.read(3)), (0, 0));
        // Channel 5 counts words.
        for (port, v) in [
            (0xD8, 0),
            (0xD6, 0x49),
            (0xC4, 0x10),
            (0xC4, 0),
            (0x8B, 2),
            (0xC6, 0),
            (0xC6, 0),
            (0xD4, 1),
        ] {
            d.write(port, v);
        }
        assert_eq!([d.next(5), d.next(5)], [Some(0x20020), None]);
    }
}
