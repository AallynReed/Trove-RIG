//! The ways a section of a file can be packed.

pub mod bitknit;
mod lz;
pub mod oodle0;
pub mod oodle1;
mod parse;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compression {
    None,
    Oodle0,
    Oodle1,
    BitKnit,
    BitKnit2,
}

impl Compression {
    pub fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::None,
            1 => Self::Oodle0,
            2 => Self::Oodle1,
            3 => Self::BitKnit,
            4 => Self::BitKnit2,
            _ => return None,
        })
    }

    pub fn code(self) -> u32 {
        self as u32
    }

    /// Whether the section's lists of pointers are packed too.
    pub fn packs_fixups(self) -> bool {
        self == Self::BitKnit2
    }

    /// Packs all of `data` the way `unpack` takes it, or gives `None` if there is no way to write this kind.
    pub fn pack(self, data: &[u8], stops: [usize; 2], big_endian: bool) -> Option<Vec<u8>> {
        match self {
            Self::None => Some(data.to_vec()),
            _ if data.is_empty() => Some(Vec::new()),
            Self::Oodle1 => oodle1::compress(data, stops, big_endian),
            Self::Oodle0 => None,
            Self::BitKnit => bitknit::compress_parts(data, stops),
            Self::BitKnit2 => Some(bitknit::compress(data)),
        }
    }

    /// Unpacks `size` bytes, or gives `None` for damaged data. `stops` are the offsets where 16-bit and 8-bit
    /// data begin, `big_endian` is how the file was written.
    pub fn unpack(
        self,
        data: &[u8],
        size: usize,
        stops: [usize; 2],
        big_endian: bool,
    ) -> Option<Vec<u8>> {
        if size == 0 {
            return Some(Vec::new());
        }
        match self {
            Self::None => data.get(..size).map(<[u8]>::to_vec),
            Self::Oodle0 => oodle0::decompress(data, size, stops, big_endian),
            Self::Oodle1 => oodle1::decompress(data, size, stops, big_endian),
            Self::BitKnit => bitknit::decompress_parts(data, size, stops),
            Self::BitKnit2 => bitknit::decompress(data, size),
        }
    }
}
