use super::lz::{HEADER, LENGTHS, Output, blocks, copied, length_counts};

const TOP: u32 = 1 << 30;
const NEXT: u32 = 1 << 29;
const MASK: u32 = 0x7fff_ffff;
const RESCALE: u32 = 0x4000;
const BINS: usize = 16;

/// Unpacks a section stored with compression kind 1. Like kind 2 it has three parts in one bit stream.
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
    let mut bits = Bits::new(stream, big_endian)?;
    let mut out = Output::new(size, data.len())?;
    let blocks = blocks(header, big_endian);
    for (block, stop) in blocks.into_iter().zip([stops[0], stops[1], size]) {
        Part::new(block).unpack(&mut bits, &mut out, stop)?;
    }
    Some(out.data)
}

/// Arithmetic decoder over 31 bits. The stream is made of 32-bit words, read from their lowest bit up.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    big_endian: bool,
    at: usize,
    code: u32,
    low: u32,
    high: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8], big_endian: bool) -> Option<Self> {
        let mut bits = Self {
            data,
            big_endian,
            at: 0,
            code: 0,
            low: 0,
            high: MASK,
        };
        for _ in 0..31 {
            bits.code = bits.code << 1 | bits.bit()?;
        }
        Some(bits)
    }

    fn bit(&mut self) -> Option<u32> {
        let mut byte = self.at / 8;
        if self.big_endian {
            byte ^= 3;
        }
        let value = match self.data.get(byte) {
            Some(value) => *value,
            // The decoder is ahead of the encoder by up to a word.
            None if self.at / 32 <= self.data.len().div_ceil(4) => 0,
            None => return None,
        };
        let bit = value >> (self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    /// Which of `total` equal steps the stream points at.
    pub fn locate(&self, total: u32) -> u32 {
        let range = u64::from(self.high - self.low) + 1;
        let at = u64::from(self.code - self.low) + 1;
        ((at * u64::from(total) - 1) / range) as u32
    }

    pub fn take(&mut self, start: u32, count: u32, total: u32) -> Option<()> {
        let range = u64::from(self.high - self.low) + 1;
        let part = |at: u32| (u64::from(at) * range / u64::from(total)) as u32;
        self.high = self.low + part(start + count) - 1;
        self.low += part(start);
        loop {
            if (self.low ^ self.high) & TOP != 0 {
                if self.low & NEXT == 0 || self.high & NEXT != 0 {
                    return Some(());
                }
                self.low &= NEXT - 1;
                self.high |= NEXT;
                self.code ^= NEXT;
            }
            self.low = self.low << 1 & MASK;
            self.high = (self.high << 1 | 1) & MASK;
            self.code = (self.code << 1 | self.bit()?) & MASK;
        }
    }

    pub fn uniform(&mut self, total: usize) -> Option<usize> {
        let total = u32::try_from(total).ok().filter(|&total| total > 0)?;
        let value = self.locate(total);
        self.take(value, 1, total)?;
        Some(value as usize)
    }
}

/// Adaptive statistics for one kind of value. Slot 0 is the escape that brings in a value not seen yet.
pub(crate) struct Model {
    counts: Vec<u16>,
    values: Vec<u16>,
    total: u32,
    /// How many values there can be. The escape is gone once all are known.
    unique: usize,
}

impl Model {
    pub fn new(unique: usize) -> Self {
        Self {
            counts: vec![3],
            values: vec![0],
            total: 3,
            unique,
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
        if self.total >= RESCALE {
            self.rescale();
        }
        let at = bits.locate(self.total);
        let (mut slot, mut start) = (0, 0);
        while at >= start + u32::from(self.counts[slot]) {
            start += u32::from(self.counts[slot]);
            slot += 1;
        }
        bits.take(start, self.counts[slot].into(), self.total)?;
        self.counts[slot] += 1;
        self.total += 1;
        if slot > 0 {
            return Some(self.values[slot].into());
        }
        if self.counts.len() > self.unique {
            return None;
        }
        let value = new(bits)?;
        self.values.push(value as u16);
        self.counts.push(2);
        self.total += 2;
        if self.counts.len() > self.unique {
            self.total -= u32::from(self.counts[0]);
            self.counts[0] = 0;
        }
        Some(value)
    }

    /// Halves the counts, drops rare values and moves the most common one to where the original finds it fastest.
    fn rescale(&mut self) {
        let shift = bin_shift(self.counts.len());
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
            let place = shift.map_or(0, |shift| (last >> shift).min(BINS - 1) << shift);
            self.counts.swap(most, place.max(1));
            self.values.swap(most, place.max(1));
        }
        if self.counts[0] == 0 && last != self.unique {
            self.counts[0] = 2;
        }
        self.total = self.counts.iter().map(|&c| u32::from(c)).sum();
    }
}

/// The original sorts slots into 16 bins of `1 << shift`, the last one open. It uses a single bin for few slots.
fn bin_shift(slots: usize) -> Option<u32> {
    if slots < 6 {
        return None;
    }
    let largest = |shift: &u32| {
        let bin = 1 << shift;
        let full = slots.div_ceil(bin).min(BINS) - 1;
        slots.saturating_sub(full * bin).max(bin)
    };
    (0..16).min_by_key(largest)
}

struct Part {
    window: usize,
    literal_range: usize,
    written: usize,
    last_length: usize,
    literals: Model,
    lengths: Vec<Model>,
    // A distance less one is `high * 4 + low`.
    low: Model,
    high: Model,
}

impl Part {
    fn new([sizes, seen, lengths]: [u32; 3]) -> Self {
        let window = (sizes >> 9) as usize;
        Self {
            window,
            literal_range: (sizes & 0x1ff) as usize,
            written: 0,
            last_length: 0,
            literals: Model::new((seen & 0x1ff) as usize),
            lengths: length_counts(lengths).map(Model::new).into(),
            low: Model::new(window.min(4)),
            high: Model::new((seen >> 9) as usize),
        }
    }

    fn unpack(&mut self, bits: &mut Bits, out: &mut Output, stop: usize) -> Option<()> {
        while out.data.len() < stop {
            let length = self.lengths[self.last_length].read(bits, LENGTHS)?;
            self.last_length = length;
            if length == 0 {
                out.literal(self.literals.read(bits, self.literal_range)? as u8)?;
                self.written += 1;
                continue;
            }
            let low = self.low.read(bits, self.window.min(4))?;
            let high = self
                .high
                .read(bits, self.window.min(self.written) / 4 + 1)?;
            out.repeat(high * 4 + low + 1, copied(length))?;
            self.written += copied(length);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::{Moment, Platform, TypeId, Types};

    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            (self.0 >> 33) as usize % end
        }
    }

    /// The other side of `Bits`.
    #[derive(Default)]
    struct Writer {
        bits: Vec<u8>,
        low: u32,
        size: u32,
        pending: usize,
    }

    impl Writer {
        fn bit(&mut self, bit: u32) {
            self.bits.push(bit as u8);
            let pending = std::mem::take(&mut self.pending);
            self.bits.extend(vec![1 - bit as u8; pending]);
        }

        fn put(&mut self, start: u32, count: u32, total: u32) {
            let range = u64::from(self.size) + 1;
            let part = |at: u32| (u64::from(at) * range / u64::from(total)) as u32;
            let mut high = self.low + part(start + count) - 1;
            self.low += part(start);
            loop {
                if (self.low ^ high) & TOP == 0 {
                    self.bit(high >> 30);
                } else if self.low & NEXT != 0 && high & NEXT == 0 {
                    self.pending += 1;
                    self.low &= NEXT - 1;
                    high |= NEXT;
                } else {
                    self.size = high - self.low;
                    return;
                }
                self.low = self.low << 1 & MASK;
                high = (high << 1 | 1) & MASK;
            }
        }

        fn value(&mut self, model: &mut Model, value: usize, range: usize) {
            if model.total >= RESCALE {
                model.rescale();
            }
            let known = &model.values[1..];
            let slot = known.iter().position(|&v| usize::from(v) == value);
            let slot = slot.map_or(0, |slot| slot + 1);
            let start = model.counts[..slot].iter().map(|&c| u32::from(c)).sum();
            self.put(start, model.counts[slot].into(), model.total);
            model.counts[slot] += 1;
            model.total += 1;
            if slot == 0 {
                self.put(value as u32, 1, range as u32);
                model.values.push(value as u16);
                model.counts.push(2);
                model.total += 2;
                if model.counts.len() > model.unique {
                    model.total -= u32::from(model.counts[0]);
                    model.counts[0] = 0;
                }
            }
        }

        fn finish(mut self) -> Vec<u8> {
            self.pending += 1;
            self.bit(u32::from(self.low >= NEXT));
            let words = self.bits.len().div_ceil(32);
            self.bits.resize(words * 32, 0);
            let bytes = self.bits.chunks(8);
            bytes
                .map(|b| b.iter().rev().fold(0, |byte, bit| byte << 1 | bit))
                .collect()
        }
    }

    struct Packed {
        packed: Vec<u8>,
        data: Vec<u8>,
        stops: [usize; 2],
    }

    /// Made-up data of three parts, with as many different values in each model as the header says.
    fn pack(random: &mut Random, size: usize) -> Packed {
        let mut stops = [random.below(size + 1), random.below(size + 1)];
        stops.sort();
        let (mut data, mut header) = (Vec::new(), Vec::new());
        let mut writer = Writer {
            size: MASK,
            ..Writer::default()
        };
        for stop in [stops[0], stops[1], size] {
            let begin = data.len();
            let bits = 1 + random.below(17);
            let window = 1 + random.below(1 << bits);
            let letters = 1 + random.below(256);
            let commonness = 1 + random.below(12);
            let mut steps = Vec::new();
            while data.len() < stop {
                let reach = window.min(data.len() - begin);
                let length = random.below(65);
                if reach == 0 || random.below(commonness) == 0 || copied(length) > stop - data.len()
                {
                    let letter = random.below(letters).min(random.below(letters)) as u8;
                    data.push(letter);
                    steps.push((0, letter.into(), 0));
                } else if length > 0 {
                    let distance = 1 + random.below(reach).min(random.below(reach));
                    for _ in 0..copied(length) {
                        data.push(data[data.len() - distance]);
                    }
                    steps.push((length, distance - 1, reach));
                }
            }
            let mut seen = [const { Vec::new() }; 2];
            let mut lengths = vec![Vec::new(); LENGTHS];
            let mut last = 0;
            for &(length, value, _) in &steps {
                lengths[last].push(length);
                last = length;
                match length {
                    0 => seen[0].push(value),
                    _ => seen[1].push(value / 4),
                }
            }
            let distinct = |values: &mut Vec<usize>| {
                values.sort();
                values.dedup();
                values.len() as u32
            };
            let mut counts = [0; 4];
            for (i, values) in lengths.iter_mut().enumerate() {
                let count = &mut counts[(i / 16).min(3)];
                *count = distinct(values).max(*count);
            }
            let block = [
                (window as u32) << 9 | letters as u32,
                distinct(&mut seen[1]) << 9 | distinct(&mut seen[0]),
                u32::from_be_bytes(counts.map(|count| count as u8)),
            ];
            header.extend(block.map(u32::to_le_bytes).concat());
            let mut part = Part::new(block);
            for (length, value, reach) in steps {
                writer.value(&mut part.lengths[part.last_length], length, LENGTHS);
                part.last_length = length;
                if length == 0 {
                    writer.value(&mut part.literals, value, letters);
                } else {
                    writer.value(&mut part.low, value % 4, window.min(4));
                    writer.value(&mut part.high, value / 4, reach / 4 + 1);
                }
            }
        }
        header.extend(writer.finish());
        Packed {
            packed: header,
            data,
            stops,
        }
    }

    #[test]
    fn unpacks_what_was_packed() {
        let mut random = Random(1);
        for i in 0..60 {
            let made = pack(&mut random, 1 + i * 997);
            let size = made.data.len();
            let unpacked = decompress(&made.packed, size, made.stops, false);
            assert!(unpacked.as_ref() == Some(&made.data), "{i}");
            let mut turned = made.packed.clone();
            turned
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|w| w.reverse());
            assert_eq!(decompress(&turned, size, made.stops, true), unpacked);
        }
    }

    #[test]
    fn refuses_damaged_data() {
        let made = pack(&mut Random(5), 300);
        for len in 0..HEADER + 4 {
            assert_eq!(
                decompress(&made.packed[..len], 300, made.stops, false),
                None
            );
        }
        assert_eq!(decompress(&made.packed, 300, [0, 301], false), None);
        for bit in 0..made.packed.len() * 8 {
            let mut data = made.packed.clone();
            data[bit / 8] ^= 1 << (bit % 8);
            if let Some(data) = decompress(&data, 300, made.stops, false) {
                assert_eq!(data.len(), 300);
            }
        }
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    #[path = "../../../../tests/common/original.rs"]
    mod original;

    #[cfg(windows)]
    #[test]
    #[ignore = "needs GRANNY_DLL"]
    fn unpacks_like_the_original() {
        let original = original::Original::load();
        let mut random = Random(9);
        for i in 0..2000 {
            let size = 1 + random.below(100_000);
            let made = pack(&mut random, size);
            let theirs = original.unpack(1, &made.packed, size, made.stops);
            assert!(theirs.as_ref() == Some(&made.data), "{i}");
        }
    }
}
