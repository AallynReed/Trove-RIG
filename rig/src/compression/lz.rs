//! What both Oodle versions share: the header's parts, match lengths and the output.

pub const HEADER: usize = 36;
pub const LENGTHS: usize = 65;
const LONG_LENGTHS: [usize; 4] = [128, 192, 256, 512];

/// The three words that describe one of a section's three parts.
pub fn blocks(header: &[u8], big_endian: bool) -> [[u32; 3]; 3] {
    let (words, _) = header.as_chunks::<4>();
    let word = |i: usize| match big_endian {
        true => u32::from_be_bytes(words[i]),
        false => u32::from_le_bytes(words[i]),
    };
    [0, 3, 6].map(|i| [word(i), word(i + 1), word(i + 2)])
}

/// How many bytes a length symbol above 0 copies.
pub fn copied(symbol: usize) -> usize {
    match symbol {
        ..61 => symbol + 1,
        _ => LONG_LENGTHS[symbol - 61],
    }
}

/// The symbol for the longest copy that isn't longer than this.
pub fn symbol_for(length: usize) -> usize {
    match LONG_LENGTHS.iter().rposition(|&long| long <= length) {
        Some(place) => 61 + place,
        None => length.min(61) - 1,
    }
}

/// How many different lengths each of the 65 length models gets to see.
pub fn length_counts(word: u32) -> [usize; LENGTHS] {
    let counts = word.to_be_bytes();
    std::array::from_fn(|i| counts[(i / 16).min(3)].into())
}

pub struct Output {
    pub data: Vec<u8>,
    size: usize,
}

impl Output {
    pub fn new(size: usize, packed: usize) -> Option<Self> {
        let mut out = Self {
            data: Vec::new(),
            size,
        };
        out.reserve(size.min(packed.saturating_mul(4)))?;
        Some(out)
    }

    fn reserve(&mut self, count: usize) -> Option<()> {
        let len = self.data.len();
        if count > self.size - len {
            return None;
        }
        if count > self.data.capacity() - len {
            let capacity = (self.data.capacity() * 2).clamp(len + count, self.size);
            self.data.try_reserve_exact(capacity - len).ok()?;
        }
        Some(())
    }

    pub fn literal(&mut self, byte: u8) -> Option<()> {
        self.reserve(1)?;
        self.data.push(byte);
        Some(())
    }

    pub fn repeat(&mut self, distance: usize, count: usize) -> Option<()> {
        self.reserve(count)?;
        let start = self.data.len().checked_sub(distance)?;
        if distance >= count {
            self.data.extend_from_within(start..start + count);
        } else {
            for i in start..start + count {
                self.data.push(self.data[i]);
            }
        }
        Some(())
    }
}
