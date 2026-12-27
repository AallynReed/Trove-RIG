/// Marsaglia's KISS, a generator of random numbers. Always the same ones, unless it starts from a seed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Random {
    linear: u32,
    shift: u32,
    multiply: u32,
    carry: u32,
}

impl Default for Random {
    fn default() -> Self {
        Self {
            linear: 123_456_789,
            shift: 362_436_000,
            multiply: 521_288_629,
            carry: 7_654_321,
        }
    }
}

impl Random {
    pub fn new(seed: u32) -> Self {
        Self {
            linear: seed,
            ..Self::default()
        }
    }

    /// From 0 to 1, both included.
    pub fn unit(&mut self) -> f32 {
        self.number() as f32 / 0xffff_ffff_u32 as f32
    }

    fn number(&mut self) -> u32 {
        self.shift ^= self.shift << 13;
        self.shift ^= self.shift >> 17;
        self.shift ^= self.shift << 5;
        self.linear = self.linear.wrapping_mul(69069).wrapping_add(12345);
        let product = u64::from(self.multiply) * 698_769_069 + u64::from(self.carry);
        self.multiply = product as u32;
        self.carry = (product >> 32) as u32;
        self.shift
            .wrapping_add(self.linear)
            .wrapping_add(self.multiply)
    }
}
