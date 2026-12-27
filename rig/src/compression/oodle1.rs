use super::lz::{HEADER, LENGTHS, Output, blocks, copied, length_counts};

const MAX_WINDOW: usize = 0x3_ffff;
const ONE: u32 = 0x4000;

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
        Part::new(block)?.unpack(&mut bits, &mut out, stop)?;
    }
    Some(out.data)
}

/// Arithmetic decoder. `low` stays below `range`, whatever the input.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    last: u8,
    low: u32,
    range: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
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
    fn locate(&mut self, total: u32) -> Option<(u32, u32)> {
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

    fn take(&mut self, step: u32, start: u32, end: u32, total: u32) {
        self.low -= start * step;
        self.range = if end < total {
            (end - start) * step
        } else {
            self.range - start * step
        };
    }

    fn uniform(&mut self, total: usize) -> Option<usize> {
        let total = total as u32;
        let (step, value) = self.locate(total)?;
        self.take(step, value, value + 1, total);
        Some(value as usize)
    }
}

/// Adaptive statistics for one kind of value. Slot 0 is the escape that brings in a value not seen yet;
/// `starts` lags behind `counts` until the next rebuild.
struct Model {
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
    fn new(range: usize, max: usize) -> Self {
        let top = range.saturating_sub(1) as u32;
        Self {
            counts: vec![4],
            values: vec![0],
            starts: vec![0],
            max,
            total: 4,
            limit: (top * 32).clamp(0x100, 0x3b38),
            rebuild_at: 8,
            gap: 4,
            max_gap: (top * 2).max(0x80),
        }
    }

    /// The next value; one not seen yet is below `range`.
    fn read(&mut self, bits: &mut Bits, range: usize) -> Option<usize> {
        if self.total >= self.rebuild_at {
            self.rebuild();
        }
        let (step, at) = bits.locate(ONE)?;
        let slot = self.starts.partition_point(|&s| u32::from(s) <= at) - 1;
        let end = self.starts.get(slot + 1).map_or(ONE, |&s| s.into());
        bits.take(step, self.starts[slot].into(), end, ONE);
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
        let value = bits.uniform(range)?;
        self.values.push(value as u16);
        self.counts.push(0);
        self.count(self.counts.len() - 1, 2);
        if self.counts.len() > self.max {
            self.total -= u32::from(self.counts[0]);
            self.counts[0] = 0;
        }
        Some(value)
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
    fn new([sizes, seen, lengths]: [u32; 3]) -> Option<Self> {
        let window = (sizes >> 9) as usize;
        if window > MAX_WINDOW {
            return None;
        }
        let literal_range = (sizes & 0x1ff) as usize;
        let low_range = (window + 1).min(4);
        Some(Self {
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
                    let model = &mut self.literals[out.data.len() % 4];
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
        let reach = self.window.min(self.written);
        let low = self.low.read(bits, self.low_range)?;
        let high = self.high.read(bits, reach / 1024 + 1)?;
        while self.mid.len() <= high {
            let range = (self.window / 4 + 1).min(256);
            self.mid.push(Model::new(range, range));
        }
        let mid = self.mid[high].read(bits, (reach / 4 + 1).min(256))?;
        Some(high * 1024 + mid * 4 + low + 1)
    }
}
