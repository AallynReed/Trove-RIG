use super::lz::{HEADER, LENGTHS, Output, blocks, copied, length_counts, symbol_for};
use super::parse::{Finder, Prices, Step, parse};

const MAX_WINDOW: usize = 0x3_ffff;
const ONE: u32 = 0x4000;
const LONGEST: usize = 512;
/// How many bytes are looked at before the statistics count again.
const CHUNK: usize = 0x2000;

/// Unpacks a section stored with compression kind 2. Each of the three parts, split at `stops`, starts
/// with fresh statistics but goes on in the same bit stream.
pub fn decompress(
    data: &[u8],
    size: usize,
    stops: [usize; 2],
    big_endian: bool,
) -> Option<Vec<u8>> {
    if size == 0 {
        return Some(Vec::new());
    }
    if stops[0].max(stops[1]) > size {
        return None;
    }
    let (header, stream) = data.split_at_checked(HEADER)?;
    let mut bits = Bits::new(stream)?;
    let mut out = Output::new(size, data.len())?;
    let blocks = blocks(header, big_endian);
    for (block, stop) in blocks.into_iter().zip([stops[0], stops[1], size]) {
        let start = out.data.len();
        Part::new(block, start)?.unpack(&mut bits, &mut out, stop)?;
    }
    Some(out.data)
}

/// Packs data the way `decompress` takes it.
pub fn compress(data: &[u8], stops: [usize; 2], big_endian: bool) -> Option<Vec<u8>> {
    if data.is_empty() {
        return Some(Vec::new());
    }
    let mut at = 0;
    let mut header = Vec::new();
    let mut out = Writer::new();
    for stop in [stops[0], stops[1], data.len()] {
        let part = data.get(at..stop)?;
        let steps = steps(part, at);
        let block = describe(part, &steps);
        header.extend(block.map(|word| match big_endian {
            true => word.to_be_bytes(),
            false => word.to_le_bytes(),
        }));
        Part::new(block, at)?.pack(&mut out, part, &steps);
        at = stop;
    }
    let mut packed = header.concat();
    packed.extend(out.finish());
    packed.resize(packed.len().next_multiple_of(4), 0);
    Some(packed)
}

/// Arithmetic coder, the other way around from `Bits`.
pub(crate) struct Writer {
    data: Vec<u8>,
    low: u32,
    range: u32,
}

impl Writer {
    pub fn new() -> Self {
        Self {
            data: Vec::new(),
            low: 0,
            range: 1 << 31,
        }
    }

    fn make_room(&mut self) {
        while self.range <= 0x80_0000 {
            self.shift();
            self.range <<= 8;
        }
    }

    pub fn put(&mut self, start: u32, end: u32, total: u32) {
        self.make_room();
        let step = self.range / total;
        self.low += start * step;
        self.range = if end < total {
            (end - start) * step
        } else {
            self.range - start * step
        };
        if self.low >> 31 == 1 {
            self.low &= 0x7fff_ffff;
            for byte in self.data.iter_mut().rev() {
                *byte = byte.wrapping_add(1);
                if *byte != 0 {
                    break;
                }
            }
        }
    }

    fn shift(&mut self) {
        self.data.push((self.low >> 23) as u8);
        self.low = self.low << 8 & 0x7fff_ffff;
    }

    pub fn uniform(&mut self, value: usize, total: usize) {
        self.put(value as u32, value as u32 + 1, total as u32);
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.make_room();
        for _ in 0..4 {
            self.shift();
        }
        self.data
    }
}

/// Arithmetic decoder. `low` stays below `range`, whatever the input.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    last: u8,
    low: u32,
    range: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Option<Self> {
        let &last = data.first()?;
        Some(Self {
            data,
            pos: 1,
            last,
            low: u32::from(last >> 1),
            range: 0x80,
        })
    }

    /// Splits the range into `total` equal steps and finds the one the stream points at.
    pub fn locate(&mut self, total: u32) -> Option<(u32, u32)> {
        while self.range <= 0x80_0000 {
            let next = match self.data.get(self.pos) {
                Some(&byte) => byte,
                // The stream counts as padded with zeros to a multiple of four.
                None if self.pos < self.data.len().next_multiple_of(4) => 0,
                None => return None,
            };
            let byte = (u16::from_be_bytes([self.last, next]) >> 1) as u8;
            self.low = self.low << 8 | u32::from(byte);
            self.range <<= 8;
            self.last = next;
            self.pos += 1;
        }
        let step = self.range.checked_div(total)?;
        Some((step, (self.low / step).min(total - 1)))
    }

    pub fn take(&mut self, step: u32, start: u32, end: u32, total: u32) {
        self.low -= start * step;
        self.range = if end < total {
            (end - start) * step
        } else {
            self.range - start * step
        };
    }

    pub fn uniform(&mut self, total: usize) -> Option<usize> {
        let total = total as u32;
        let (step, value) = self.locate(total)?;
        self.take(step, value, value + 1, total);
        Some(value as usize)
    }
}

/// Adaptive statistics for one kind of value. Slot 0 is the escape that brings in a value not seen yet;
/// `starts` lags behind `counts` until the next rebuild.
pub(crate) struct Model {
    counts: Vec<u16>,
    values: Vec<u16>,
    starts: Vec<u16>,
    max: usize,
    total: u32,
    limit: u32,
    rebuild_at: u32,
    gap: u32,
    max_gap: u32,
}

impl Model {
    pub fn new(range: usize, max: usize) -> Self {
        let top = range.saturating_sub(1) as u32;
        let limit = (top * 32).clamp(0x100, 0x3b38);
        Self {
            counts: vec![4],
            values: vec![0],
            starts: vec![0],
            max,
            total: 4,
            limit,
            rebuild_at: 8,
            gap: 4,
            max_gap: (top * 2).min(limit / 2 - 0x20).max(0x80),
        }
    }

    /// The next value; one not seen yet is below `range`.
    fn read(&mut self, bits: &mut Bits, range: usize) -> Option<usize> {
        self.read_or(bits, |bits| bits.uniform(range))
    }

    /// `new` reads a value not seen yet.
    pub fn read_or<'a>(
        &mut self,
        bits: &mut Bits<'a>,
        new: impl FnOnce(&mut Bits<'a>) -> Option<usize>,
    ) -> Option<usize> {
        if self.total >= self.rebuild_at {
            self.rebuild();
        }
        let (step, at) = bits.locate(ONE)?;
        let slot = self.starts.partition_point(|&s| u32::from(s) <= at) - 1;
        let (start, end) = self.width(slot);
        bits.take(step, start, end, ONE);
        self.count(slot, 1);
        if slot > 0 {
            return Some(self.values[slot].into());
        }

        let recent = self.counts.len() - self.starts.len();
        if recent > 0 && bits.uniform(2)? == 1 {
            let slot = self.starts.len() + bits.uniform(recent)?;
            self.count(slot, 2);
            return Some(self.values[slot].into());
        }

        if self.counts.len() > self.max {
            return None;
        }
        let value = new(bits)?;
        self.bring_in(value);
        Some(value)
    }

    /// Does all that `read` does to give this value.
    fn write(&mut self, out: &mut Writer, value: usize, range: usize) {
        self.write_or(out, value, |out| out.uniform(value, range));
    }

    /// `new` writes a value not seen yet.
    pub fn write_or(&mut self, out: &mut Writer, value: usize, new: impl FnOnce(&mut Writer)) {
        if self.total >= self.rebuild_at {
            self.rebuild();
        }
        let slot = self.slot(value);
        let known = slot.filter(|&slot| slot < self.starts.len());
        let (start, end) = self.width(known.unwrap_or(0));
        out.put(start, end, ONE);
        self.count(known.unwrap_or(0), 1);
        if known.is_some() {
            return;
        }
        let recent = self.counts.len() - self.starts.len();
        if recent > 0 {
            out.uniform(usize::from(slot.is_some()), 2);
        }
        if let Some(slot) = slot {
            out.uniform(slot - self.starts.len(), recent);
            self.count(slot, 2);
        } else {
            new(out);
            self.bring_in(value);
        }
    }

    fn slot(&self, value: usize) -> Option<usize> {
        let found = self.values[1..]
            .iter()
            .position(|&v| usize::from(v) == value);
        found.map(|place| place + 1)
    }

    /// About how many bits a value takes.
    fn price(&self, value: usize, range: usize) -> f32 {
        let total = self.total as f32;
        match self.slot(value) {
            Some(slot) => (total / f32::from(self.counts[slot].max(1))).log2(),
            None => (total * range as f32 / f32::from(self.counts[0].max(1))).log2() + 1.0,
        }
    }

    fn width(&self, slot: usize) -> (u32, u32) {
        let end = self.starts.get(slot + 1).map_or(ONE, |&s| s.into());
        (self.starts[slot].into(), end)
    }

    fn bring_in(&mut self, value: usize) {
        self.values.push(value as u16);
        self.counts.push(0);
        self.count(self.counts.len() - 1, 2);
        if self.counts.len() > self.max {
            self.total -= u32::from(self.counts[0]);
            self.counts[0] = 0;
        }
    }

    fn count(&mut self, slot: usize, by: u16) {
        self.counts[slot] += by;
        self.total += u32::from(by);
    }

    fn rebuild(&mut self) {
        if self.rebuild_at >= self.limit {
            self.halve();
        }
        let scale = 0x2_0000 / self.total;
        let mut start = 0;
        self.starts.clear();
        for &count in &self.counts {
            self.starts.push(start);
            start += ((u32::from(count) * scale) >> 3) as u16;
        }
        self.gap = (self.gap * 2).min(self.max_gap);
        self.rebuild_at = self.total + self.gap;
    }

    /// Halves the counts, drops rare values and puts the most common one last.
    fn halve(&mut self) {
        let mut slot = 1;
        while slot < self.counts.len() {
            if self.counts[slot] < 2 {
                self.counts.swap_remove(slot);
                self.values.swap_remove(slot);
            } else {
                slot += 1;
            }
        }
        for count in &mut self.counts {
            *count /= 2;
        }
        let last = self.counts.len() - 1;
        if let Some(most) = (1..=last).rev().max_by_key(|&i| self.counts[i]) {
            self.counts.swap(most, last);
            self.values.swap(most, last);
        }
        if self.counts[0] == 0 && last != self.max {
            self.counts[0] = 1;
        }
        self.total = self.counts.iter().map(|&c| u32::from(c)).sum();
    }
}

struct Part {
    /// How much came before the part.
    start: usize,
    window: usize,
    literal_range: usize,
    low_range: usize,
    written: usize,
    last_length: usize,
    literals: [Model; 4],
    lengths: Vec<Model>,
    // A distance less one is `high * 1024 + mid * 4 + low`.
    low: Model,
    mid: Vec<Model>,
    high: Model,
}

impl Part {
    fn new([sizes, seen, lengths]: [u32; 3], start: usize) -> Option<Self> {
        let window = (sizes >> 9) as usize;
        if window > MAX_WINDOW {
            return None;
        }
        let literal_range = (sizes & 0x1ff) as usize;
        let low_range = (window + 1).min(4);
        Some(Self {
            start,
            window,
            literal_range,
            low_range,
            written: 0,
            last_length: 0,
            literals: [(); 4].map(|_| Model::new(literal_range, (seen & 0x1ff) as usize)),
            lengths: length_counts(lengths)
                .map(|max| Model::new(LENGTHS, max))
                .into(),
            low: Model::new(low_range, low_range),
            mid: Vec::new(),
            high: Model::new(window / 1024 + 1, (seen >> 19) as usize + 1),
        })
    }

    fn unpack(&mut self, bits: &mut Bits, out: &mut Output, stop: usize) -> Option<()> {
        while out.data.len() < stop {
            let length = self.lengths[self.last_length].read(bits, LENGTHS)?;
            self.last_length = length;
            let count = match length {
                0 => {
                    let model = &mut self.literals[(self.start + self.written) % 4];
                    out.literal(model.read(bits, self.literal_range)? as u8)?;
                    self.written += 1;
                    continue;
                }
                _ => copied(length),
            };
            let distance = self.distance(bits)?;
            out.repeat(distance, count)?;
            self.written += count;
        }
        Some(())
    }

    fn distance(&mut self, bits: &mut Bits) -> Option<usize> {
        let [high_range, mid_range] = self.ranges();
        let low = self.low.read(bits, self.low_range)?;
        let high = self.high.read(bits, high_range)?;
        let mid = self.mid(high).read(bits, mid_range)?;
        Some(high * 1024 + mid * 4 + low + 1)
    }

    /// How large the parts of a distance can be so far.
    fn ranges(&self) -> [usize; 2] {
        let reach = self.window.min(self.written);
        [reach / 1024 + 1, (reach / 4 + 1).min(256)]
    }

    fn mid(&mut self, high: usize) -> &mut Model {
        let range = (self.window / 4 + 1).min(256);
        while self.mid.len() <= high {
            self.mid.push(Model::new(range, range));
        }
        &mut self.mid[high]
    }

    /// `self.written` has to be where `data` goes on.
    fn pack(&mut self, out: &mut Writer, data: &[u8], steps: &[Step]) {
        for &step in steps {
            let symbol = match step {
                Step::Literal => 0,
                Step::Copy { length, .. } => symbol_for(length),
            };
            self.lengths[self.last_length].write(out, symbol, LENGTHS);
            self.last_length = symbol;
            match step {
                Step::Literal => {
                    let value = data[self.written].into();
                    let model = &mut self.literals[(self.start + self.written) % 4];
                    model.write(out, value, self.literal_range);
                    self.written += 1;
                }
                Step::Copy { distance, length } => {
                    let [low, mid, high] = split(distance);
                    let [high_range, mid_range] = self.ranges();
                    self.low.write(out, low, self.low_range);
                    self.high.write(out, high, high_range);
                    self.mid(high).write(out, mid, mid_range);
                    self.written += length;
                }
            }
        }
    }
}

fn split(distance: usize) -> [usize; 3] {
    let before = distance - 1;
    [before % 4, before / 4 % 256, before / 1024]
}

impl Prices for Part {
    /// The last length's symbol.
    type State = usize;

    fn literal(&self, data: &[u8], at: usize, state: &usize) -> f32 {
        let model = &self.literals[(self.start + at) % 4];
        self.lengths[*state].price(0, LENGTHS) + model.price(data[at].into(), self.literal_range)
    }

    fn distance(&self, _: usize, _: &usize, distance: usize) -> f32 {
        let [low, mid, high] = split(distance);
        let [high_range, mid_range] = self.ranges();
        let mid = match self.mid.get(high) {
            Some(model) => model.price(mid, mid_range),
            None => (mid_range as f32).log2(),
        };
        self.low.price(low, self.low_range) + self.high.price(high, high_range) + mid
    }

    fn length(&self, _: usize, state: &usize, length: usize) -> f32 {
        self.lengths[*state].price(symbol_for(length), LENGTHS)
    }

    fn after(&self, _: &usize, step: Step) -> usize {
        match step {
            Step::Literal => 0,
            Step::Copy { length, .. } => symbol_for(length),
        }
    }

    fn cheap<'a>(&self, _: &'a usize) -> &'a [usize] {
        &[]
    }

    fn usable(&self, length: usize) -> usize {
        copied(symbol_for(length))
    }
}

/// Splits a part into steps, with prices from statistics that follow along.
fn steps(data: &[u8], start: usize) -> Vec<Step> {
    let window = data.len().min(MAX_WINDOW) as u32;
    let block = [window << 9 | 256, 0xff << 19 | 256, 0x4141_4141];
    let mut part = Part::new(block, start).expect("the window fits");
    let mut finder = Finder::new(0, data.len(), MAX_WINDOW, LONGEST);
    let mut nowhere = Writer::new();
    let mut all = Vec::new();
    while part.written < data.len() {
        let end = data.len().min(part.written + CHUNK);
        let steps = parse(
            &part,
            &mut finder,
            data,
            part.written,
            end,
            part.last_length,
        );
        part.pack(&mut nowhere, data, &steps);
        nowhere.data.clear();
        all.extend(steps);
    }
    all
}

/// The words of the header: how large the values get and how many different ones there are.
fn describe(data: &[u8], steps: &[Step]) -> [u32; 3] {
    let mut literals = [false; 256];
    let mut highs = [false; 256];
    let mut lengths = [[false; LENGTHS]; LENGTHS];
    let (mut at, mut last, mut window) = (0, 0, 0);
    for &step in steps {
        let symbol = match step {
            Step::Literal => 0,
            Step::Copy { length, .. } => symbol_for(length),
        };
        lengths[last][symbol] = true;
        last = symbol;
        if let Step::Copy { distance, .. } = step {
            window = window.max(distance);
            highs[split(distance)[2]] = true;
        } else {
            literals[usize::from(data[at])] = true;
        }
        at += super::parse::length(step);
    }
    let count = |seen: &[bool]| seen.iter().filter(|&&seen| seen).count() as u32;
    let range = literals.iter().rposition(|&seen| seen).map_or(0, |v| v + 1);
    let mut counts = [0u8; 4];
    for (i, seen) in lengths.iter().enumerate() {
        let most = &mut counts[(i / 16).min(3)];
        *most = (*most).max(count(seen) as u8);
    }
    [
        (window as u32) << 9 | range as u32,
        count(&highs) << 19 | count(&literals),
        u32::from_be_bytes(counts),
    ]
}
