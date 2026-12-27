//! BitKnit, compression kinds 3 and 4. Its streams are little endian in every file.

use std::array;

const MAGIC: u32 = 0x75b1;
const BLOCK: usize = 0x10000;
const LONGEST_MATCH: usize = 8223;
/// Coder states stay at or above this, and every block ends with both exactly on it.
const FLOOR: u32 = 0x10000;
/// The widths of a model's symbols add up to this.
const SCALE: u32 = 0x8000;

/// Kind 4. Returns `None` for damaged data. Memory grows with what the data really holds, up to `size`.
pub fn decompress(data: &[u8], size: usize) -> Option<Vec<u8>> {
    Some(stream(data, size)?.0)
}

/// Kind 3: the parts between the stops are streams of their own, one right after the other.
pub fn decompress_parts(mut data: &[u8], size: usize, stops: [usize; 2]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for stop in [stops[0], stops[1], size] {
        let (part, rest) = stream(data, stop.checked_sub(out.len())?)?;
        out.extend(part);
        data = rest;
    }
    Some(out)
}

/// One stream and the data after it.
fn stream(data: &[u8], size: usize) -> Option<(Vec<u8>, &[u8])> {
    let mut coder = Coder {
        data,
        next: FLOOR,
        other: FLOOR,
    };
    if coder.word()? != MAGIC {
        return None;
    }
    let mut out = Vec::new();
    let mut state = State::new();
    while out.len() < size {
        let end = size.min((out.len() | (BLOCK - 1)) + 1);
        if out.capacity() < size.min(end + LONGEST_MATCH) {
            out.try_reserve_exact(size.min(2 * end) - out.len()).ok()?;
        }
        match coder.word()? {
            0 => {
                let length = end - out.len();
                out.extend_from_slice(coder.data.get(..length)?);
                coder.data = coder.data.get(length.next_multiple_of(2)..)?;
            }
            head => {
                coder.start(head)?;
                state.block(&mut coder, &mut out, end, size)?;
                if (coder.next, coder.other) != (FLOOR, FLOOR) {
                    return None;
                }
            }
        }
    }
    Some((out, coder.data))
}

/// Two range coder states that take turns reading from one stream of words.
struct Coder<'a> {
    data: &'a [u8],
    next: u32,
    other: u32,
}

impl Coder<'_> {
    #[inline]
    fn word(&mut self) -> Option<u32> {
        let (word, rest) = self.data.split_first_chunk()?;
        self.data = rest;
        Some(u16::from_le_bytes(*word).into())
    }

    #[inline]
    fn refill(&mut self, state: u32) -> Option<u32> {
        if state < FLOOR {
            Some(state << 16 | self.word()?)
        } else {
            Some(state)
        }
    }

    fn start(&mut self, head: u32) -> Option<()> {
        let head = head << 16 | self.word()?;
        let extra = head & 15;
        let both = self.refill(head >> 4)?;
        self.next = self.refill(both >> extra)?;
        let top = FLOOR << extra;
        self.other = (both << 16 | self.word()?) & (top - 1) | top;
        Some(())
    }

    #[inline]
    fn turn(&mut self, state: u32) -> Option<()> {
        let state = self.refill(state)?;
        self.next = self.other;
        self.other = state;
        Some(())
    }

    /// `count` is at most 15.
    #[inline]
    fn bits(&mut self, count: u32) -> Option<u32> {
        let state = self.next;
        self.turn(state >> count)?;
        Some(state & ((1 << count) - 1))
    }

    #[inline]
    fn symbol<const N: usize, const SLOTS: usize>(
        &mut self,
        model: &mut Model<N, SLOTS>,
    ) -> Option<usize> {
        let (scaled, at) = (self.next / SCALE, self.next % SCALE);
        let (symbol, start, end) = model.find(at);
        self.turn((end - start) * scaled + (at - start))?;
        model.count(symbol);
        Some(symbol)
    }
}

/// `N - 1` symbols, each as wide as it is likely, which adapt every 1024 uses.
struct Model<const N: usize, const SLOTS: usize> {
    starts: [u16; N],
    counts: [u16; N],
    uses_left: u32,
    /// The symbol at the start of each of `SLOTS` equal parts of the scale.
    slots: [u16; SLOTS],
}

impl<const N: usize, const SLOTS: usize> Model<N, SLOTS> {
    fn new(start: impl Fn(usize) -> usize) -> Self {
        let mut model = Self {
            starts: array::from_fn(|symbol| start(symbol) as u16),
            counts: [1; N],
            uses_left: 1024,
            slots: [0; SLOTS],
        };
        model.fill_slots();
        model
    }

    fn even() -> Self {
        Self::new(|symbol| symbol * SCALE as usize / (N - 1))
    }

    fn fill_slots(&mut self) {
        let mut symbol = 0;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            while usize::from(self.starts[symbol + 1]) <= i * SCALE as usize / SLOTS {
                symbol += 1;
            }
            *slot = symbol as u16;
        }
    }

    #[inline]
    fn find(&self, at: u32) -> (usize, u32, u32) {
        let mut symbol = usize::from(self.slots[at as usize * SLOTS / SCALE as usize]);
        loop {
            let end = u32::from(self.starts[symbol + 1]);
            if at < end {
                return (symbol, self.starts[symbol].into(), end);
            }
            symbol += 1;
        }
    }

    #[inline]
    fn count(&mut self, symbol: usize) {
        self.counts[symbol] += 31;
        self.uses_left -= 1;
        if self.uses_left == 0 {
            self.adapt(symbol);
        }
    }

    #[cold]
    fn adapt(&mut self, last: usize) {
        // Brings the total to SCALE + 1, so halving below keeps the last start at SCALE.
        self.counts[last] += 1026 - N as u16;
        let mut total = 0;
        for (start, count) in self.starts[1..].iter_mut().zip(&self.counts) {
            total += u32::from(*count);
            *start = ((u32::from(*start) + total) / 2) as u16;
        }
        self.counts = [1; N];
        self.uses_left = 1024;
        self.fill_slots();
    }
}

struct State {
    commands: [Model<301, 512>; 4],
    distances: [Model<41, 64>; 4],
    distance_bits: Model<22, 64>,
    recent: [usize; 8],
    last: usize,
}

impl State {
    fn new() -> Self {
        let command = |symbol| match symbol {
            0..264 => symbol * 0x7fdc / 264,
            _ => symbol + 0x7ed4,
        };
        Self {
            commands: array::from_fn(|_| Model::new(command)),
            distances: array::from_fn(|_| Model::even()),
            distance_bits: Model::even(),
            recent: [1; 8],
            last: 1,
        }
    }

    fn block(
        &mut self,
        coder: &mut Coder,
        out: &mut Vec<u8>,
        end: usize,
        size: usize,
    ) -> Option<()> {
        if out.is_empty() {
            out.push(coder.bits(8)? as u8);
        }
        while out.len() < end {
            let lane = out.len() % 4;
            let command = coder.symbol(&mut self.commands[lane])?;
            if let Ok(difference) = u8::try_from(command) {
                out.push(out[out.len() - self.last].wrapping_add(difference));
                continue;
            }
            let length = if command < 288 {
                command - 254
            } else {
                let bits = command as u32 - 287;
                32 + (1 << bits) + coder.bits(bits)? as usize
            };
            let distance = self.distance(coder, lane)?;
            // The original copies eight bytes at a time and wants room for all of them.
            if distance > out.len() || size - out.len() < length.next_multiple_of(8) {
                return None;
            }
            repeat(out, distance, length);
            self.last = distance;
        }
        Some(())
    }

    fn distance(&mut self, coder: &mut Coder, lane: usize) -> Option<usize> {
        let symbol = coder.symbol(&mut self.distances[lane])?;
        if symbol < 8 {
            self.recent[..=symbol].rotate_right(1);
            return Some(self.recent[0]);
        }
        let bits = coder.symbol(&mut self.distance_bits)? as u32;
        let low = if bits < 16 {
            coder.bits(bits)?
        } else {
            coder.bits(bits - 16)? << 16 | coder.word()?
        };
        let distance = (((1 << bits) + low as usize) << 5) + symbol - 39;
        self.recent[7] = self.recent[6];
        self.recent[6] = distance;
        Some(distance)
    }
}

fn repeat(out: &mut Vec<u8>, distance: usize, mut length: usize) {
    let from = out.len() - distance;
    while length > 0 {
        let part = length.min(out.len() - from);
        out.extend_from_within(from..from + part);
        length -= part;
    }
}
