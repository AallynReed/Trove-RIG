//! BitKnit, compression kinds 3 and 4. Its streams are little endian in every file.

use std::array;

use super::parse::{Finder, Prices, Step, length, parse};

const MAGIC: u32 = 0x75b1;
const BLOCK: usize = 0x10000;
const LONGEST_MATCH: usize = 8223;
/// Coder states stay at or above this, and every block ends with both exactly on it.
const FLOOR: u32 = 0x10000;
/// How far back a copy may start.
const FARTHEST: usize = (1 << 27) - 64;
/// How many bytes are looked at before the statistics count again.
const CHUNK: usize = 0x2000;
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

/// Packs kind 4.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_le_bytes()[..2].to_vec();
    let mut finder = Finder::new(0, data.len(), FARTHEST, LONGEST_MATCH);
    let mut state = State::new();
    let mut at = 0;
    while at < data.len() {
        let end = data.len().min(at + BLOCK);
        let before = state.clone();
        let packed = state.pack(&mut finder, data, at, end);
        if packed.len() < end - at + 2 {
            out.extend(packed);
        } else {
            state = before;
            out.extend([0; 2]);
            out.extend(&data[at..end]);
            out.resize(out.len().next_multiple_of(2), 0);
        }
        at = end;
    }
    out
}

/// Packs kind 3.
pub fn compress_parts(data: &[u8], stops: [usize; 2]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    for stop in [stops[0], stops[1], data.len()] {
        out.extend(compress(data.get(at..stop)?));
        at = stop;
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

/// What a block writes, in the order it is read.
#[derive(Clone, Copy)]
enum Put {
    /// Where a symbol starts and ends on the scale.
    Symbol(u32, u32),
    /// The value and how many bits it has, up to 15.
    Bits(u32, u32),
    Word(u16),
}

/// The words of a block. Everything goes in backwards, because the coder states unwind.
fn unwind(puts: &[Put]) -> Vec<u8> {
    let mut words = Vec::new();
    let (mut next, mut other) = (FLOOR, FLOOR);
    for &put in puts.iter().rev() {
        let mut settle = |state: u32, bits: u32, width: u32| {
            if u64::from(state) >= u64::from(width) << bits {
                words.push(state as u16);
                state >> 16
            } else {
                state
            }
        };
        let state = match put {
            Put::Word(word) => {
                words.push(word);
                continue;
            }
            Put::Symbol(start, end) => {
                let width = end - start;
                let state = settle(other, 17, width);
                state / width * SCALE + state % width + start
            }
            Put::Bits(value, count) => settle(other, 32 - count, 1) << count | value,
        };
        (next, other) = (state, next);
    }

    let extra = other.ilog2() - 16;
    words.push(other as u16);
    if u64::from(next) >= 1 << (32 - extra) {
        words.push(next as u16);
        next >>= 16;
    }
    let mut both = next << extra | (other >> 16) & ((1 << extra) - 1);
    if both >= 1 << 28 {
        words.push(both as u16);
        both >>= 16;
    }
    let head = both << 4 | extra;
    words.extend([head as u16, (head >> 16) as u16]);
    words
        .iter()
        .rev()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

/// `N - 1` symbols, each as wide as it is likely, which adapt every 1024 uses.
#[derive(Clone)]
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

    fn put(&mut self, puts: &mut Vec<Put>, symbol: usize) {
        let ends = [self.starts[symbol], self.starts[symbol + 1]];
        puts.push(Put::Symbol(ends[0].into(), ends[1].into()));
        self.count(symbol);
    }

    /// About how many bits a symbol takes.
    fn price(&self, symbol: usize) -> f32 {
        let width = self.starts[symbol + 1] - self.starts[symbol];
        (SCALE as f32 / f32::from(width)).log2()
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

#[derive(Clone)]
struct State {
    commands: [Model<301, 512>; 4],
    distances: [Model<41, 64>; 4],
    distance_bits: Model<22, 64>,
    copies: Copies,
}

/// What copies leave behind for the next steps.
#[derive(Clone, Copy)]
struct Copies {
    recent: [usize; 8],
    last: usize,
}

impl Copies {
    /// Uses one of the last distances again.
    fn again(&mut self, place: usize) -> usize {
        self.recent[..=place].rotate_right(1);
        self.recent[0]
    }

    fn add(&mut self, distance: usize) {
        self.recent[7] = self.recent[6];
        self.recent[6] = distance;
    }

    fn place(&self, distance: usize) -> Option<usize> {
        self.recent.iter().position(|&recent| recent == distance)
    }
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
            copies: Copies {
                recent: [1; 8],
                last: 1,
            },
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
                out.push(out[out.len() - self.copies.last].wrapping_add(difference));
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
            self.copies.last = distance;
        }
        Some(())
    }

    fn distance(&mut self, coder: &mut Coder, lane: usize) -> Option<usize> {
        let symbol = coder.symbol(&mut self.distances[lane])?;
        if symbol < 8 {
            return Some(self.copies.again(symbol));
        }
        let bits = coder.symbol(&mut self.distance_bits)? as u32;
        let low = if bits < 16 {
            coder.bits(bits)?
        } else {
            coder.bits(bits - 16)? << 16 | coder.word()?
        };
        let distance = (((1 << bits) + low as usize) << 5) + symbol - 39;
        self.copies.add(distance);
        Some(distance)
    }

    /// One block.
    fn pack(&mut self, finder: &mut Finder, data: &[u8], mut at: usize, end: usize) -> Vec<u8> {
        let mut puts = Vec::new();
        if at == 0 {
            puts.push(Put::Bits(data[0].into(), 8));
            finder.add(data, 0);
            at = 1;
        }
        while at < end {
            let stop = end.min(at + CHUNK);
            for step in parse(self, finder, data, at, stop, self.copies) {
                let next = at + length(step);
                // The original wants room for eight bytes at a time.
                let room = (data.len() - at) & !7;
                match step {
                    Step::Copy { distance, length } if length > room => {
                        if room > 0 {
                            let length = room;
                            self.put(&mut puts, data, at, Step::Copy { distance, length });
                        }
                        (at + room..next).for_each(|at| {
                            self.put(&mut puts, data, at, Step::Literal);
                        });
                    }
                    _ => self.put(&mut puts, data, at, step),
                }
                at = next;
            }
        }
        unwind(&puts)
    }

    fn put(&mut self, puts: &mut Vec<Put>, data: &[u8], at: usize, step: Step) {
        let lane = at % 4;
        let (distance, length) = match step {
            Step::Literal => {
                let difference = data[at].wrapping_sub(data[at - self.copies.last]);
                self.commands[lane].put(puts, difference.into());
                return;
            }
            Step::Copy { distance, length } => (distance, length),
        };
        let (command, count, extra) = split_length(length);
        self.commands[lane].put(puts, command);
        if count > 0 {
            puts.push(Put::Bits(extra, count));
        }
        if let Some(place) = self.copies.place(distance) {
            self.distances[lane].put(puts, place);
            self.copies.again(place);
        } else {
            let (symbol, bits, low) = split_distance(distance);
            self.distances[lane].put(puts, symbol);
            self.distance_bits.put(puts, bits as usize);
            if bits < 16 {
                puts.push(Put::Bits(low, bits));
            } else {
                puts.extend([Put::Bits(low >> 16, bits - 16), Put::Word(low as u16)]);
            }
            self.copies.add(distance);
        }
        self.copies.last = distance;
    }
}

/// The command for a length, and how many bits of what come with it.
fn split_length(length: usize) -> (usize, u32, u32) {
    if length < 34 {
        return (length + 254, 0, 0);
    }
    let bits = (length - 32).ilog2();
    let extra = length - 32 - (1 << bits);
    (287 + bits as usize, bits, extra as u32)
}

/// The symbol for a distance, and how many bits of what come with it.
fn split_distance(distance: usize) -> (usize, u32, u32) {
    let (high, low) = ((distance + 31) >> 5, (distance + 31) & 31);
    let bits = high.ilog2();
    (low + 8, bits, high as u32 - (1 << bits))
}

impl Prices for State {
    type State = Copies;

    fn literal(&self, data: &[u8], at: usize, state: &Copies) -> f32 {
        let difference = data[at].wrapping_sub(data[at - state.last]);
        self.commands[at % 4].price(difference.into())
    }

    fn distance(&self, at: usize, state: &Copies, distance: usize) -> f32 {
        let model = &self.distances[at % 4];
        if let Some(place) = state.place(distance) {
            return model.price(place);
        }
        let (symbol, bits, _) = split_distance(distance);
        model.price(symbol) + self.distance_bits.price(bits as usize) + bits as f32
    }

    fn length(&self, at: usize, _: &Copies, length: usize) -> f32 {
        let (command, bits, _) = split_length(length);
        self.commands[at % 4].price(command) + bits as f32
    }

    fn after(&self, state: &Copies, step: Step) -> Copies {
        let mut state = *state;
        if let Step::Copy { distance, .. } = step {
            match state.place(distance) {
                Some(place) => _ = state.again(place),
                None => state.add(distance),
            }
            state.last = distance;
        }
        state
    }

    fn cheap<'a>(&self, state: &'a Copies) -> &'a [usize] {
        &state.recent
    }

    fn usable(&self, length: usize) -> usize {
        length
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
