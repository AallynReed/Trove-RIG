use super::Picture;
use crate::material::PixelLayout;

impl PixelLayout {
    /// Red is in the lowest bits. `bits` has how many red, green, blue and alpha take.
    pub fn rgba(bits: [i32; 4]) -> Self {
        Self::ordered(bits, [0, 1, 2, 3])
    }

    /// Blue is in the lowest bits.
    pub fn bgra(bits: [i32; 4]) -> Self {
        Self::ordered(bits, [2, 1, 0, 3])
    }

    /// `order` has the colors from the lowest bits up.
    pub fn ordered(bits: [i32; 4], order: [usize; 4]) -> Self {
        let mut shifts = [0; 4];
        let mut at = 0;
        for color in order {
            shifts[color] = at;
            at += bits[color];
        }
        Self {
            bytes: (at + 7) / 8,
            shifts,
            bits,
        }
    }

    pub fn has_alpha(&self) -> bool {
        self.bits[3] != 0
    }

    /// Colors that are not there start at 0.
    pub(super) fn without_gaps(mut self) -> Self {
        for (shift, bits) in self.shifts.iter_mut().zip(self.bits) {
            if bits == 0 {
                *shift = 0;
            }
        }
        self
    }

    /// The same with red and blue swapped.
    pub fn swapped(mut self) -> Self {
        self.shifts.swap(0, 2);
        self.bits.swap(0, 2);
        self
    }

    /// A pixel in another layout. Colors lose their lowest bits or get zeros there.
    pub fn convert(&self, pixel: u32, to: &Self) -> u32 {
        let mut new = 0;
        for i in 0..4 {
            if to.bits[i] <= 0 || self.bits[i] <= 0 {
                continue;
            }
            // Where the lowest and highest bit of the old color go.
            let low = to.shifts[i] + to.bits[i] - self.bits[i];
            let end = low + self.bits[i];
            let moved = pixel.rotate_left((low - self.shifts[i]) as u32 & 31);
            let mask =
                (low.max(to.shifts[i]).max(0)..end.min(32)).fold(0, |all, bit| all | 1 << bit);
            new |= moved & mask;
        }
        new
    }

    /// Pixels in lines of `stride` bytes.
    pub(super) fn read(
        &self,
        data: &[u8],
        stride: i32,
        width: usize,
        height: usize,
    ) -> Option<Vec<[u8; 4]>> {
        let size = usize::try_from(self.bytes)
            .ok()
            .filter(|size| (1..=4).contains(size))?;
        let stride = usize::try_from(stride).ok()?;
        let mut pixels = Vec::with_capacity(width.checked_mul(height)?);
        for y in 0..height {
            let start = y.checked_mul(stride)?;
            let line = data.get(start..start.checked_add(width * size)?)?;
            pixels.extend(line.chunks_exact(size).map(|bytes| {
                let mut pixel = [0; 4];
                pixel[..size].copy_from_slice(bytes);
                self.colors(u32::from_le_bytes(pixel))
            }));
        }
        Some(pixels)
    }

    /// The bytes from one line to the next, and all lines.
    pub(super) fn write(&self, picture: &Picture, align: usize) -> (i32, Vec<u8>) {
        let size = self.bytes as usize;
        let stride = (picture.width * size).next_multiple_of(align.max(1));
        let from = Self::rgba([8; 4]);
        let mut data = Vec::with_capacity(stride * picture.height);
        for line in picture.pixels.chunks(picture.width) {
            for pixel in line {
                let pixel = from.convert(u32::from_le_bytes(*pixel), self);
                data.extend(&pixel.to_le_bytes()[..size]);
            }
            data.resize(data.len().next_multiple_of(stride), 0);
        }
        (stride as i32, data)
    }

    /// Full colors, where the largest value a color can have is 255. Without alpha it is all there.
    fn colors(&self, pixel: u32) -> [u8; 4] {
        std::array::from_fn(|i| {
            let bits = self.bits[i].clamp(0, 32) as u32;
            if bits == 0 {
                return if i == 3 { 255 } else { 0 };
            }
            let most = (1u64 << bits) - 1;
            let value = u64::from(pixel) >> (self.shifts[i].clamp(0, 63)) & most;
            ((value * 255 + most / 2) / most) as u8
        })
    }
}
