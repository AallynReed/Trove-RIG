//! The container: a header and sections, each with its data and lists of the pointers in it.

use std::array;

use crate::compression::Compression;
use crate::error::{FileError, damaged};

pub(crate) const MAGIC: usize = 32;
/// Where the section table starts in the newest format, counted from the magic's end.
pub(crate) const TABLE: usize = 72;
pub(crate) const SECTION: usize = 44;
const MAX_SECTIONS: usize = 32;

const OLD: [u32; 4] = [0xcab0_67b8, 0x0fb1_6df8, 0x7e8c_7284, 0x1e00_195e];
const PLATFORMS: [([u32; 4], Platform); 4] = [
    (
        [0xc06c_de29, 0x2b53_a4ba, 0xa5b7_f525, 0xeee2_66f6],
        Platform::new(4, false),
    ),
    (
        [0xb595_110e, 0x4bb5_a56a, 0x5028_28eb, 0x04b3_7825],
        Platform::new(4, true),
    ),
    (
        [0x5e49_9be5, 0x141f_636f, 0xa9eb_131e, 0xc4ed_be90],
        Platform::new(8, false),
    ),
    (
        [0xe3d4_9531, 0x624f_dc20, 0x3ad0_36cc, 0x89ff_82b1],
        Platform::new(8, true),
    ),
];

/// What kind of machine a file was written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub pointer_size: usize,
    pub big_endian: bool,
}

impl Platform {
    pub const fn new(pointer_size: usize, big_endian: bool) -> Self {
        Self {
            pointer_size,
            big_endian,
        }
    }

    pub(crate) fn magic(self) -> [u32; 4] {
        let known = PLATFORMS.iter().find(|(_, platform)| *platform == self);
        known.expect("pointers of 4 or 8 bytes").0
    }

    fn from_magic(magic: &[u8; 16]) -> Option<Self> {
        let little: [u32; 4] = array::from_fn(|i| u32_at(magic, i * 4));
        let big = little.map(u32::swap_bytes);
        if little == OLD {
            return Some(Self::new(4, false));
        }
        if big == OLD {
            return Some(Self::new(4, true));
        }
        let known = PLATFORMS
            .iter()
            .find(|(magic, _)| *magic == little || *magic == big);
        known.map(|&(_, platform)| platform)
    }
}

/// What reading a file may use up, so that a damaged one can't take all memory or time.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Bytes of all sections and pointer lists once unpacked.
    pub unpacked: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { unpacked: 1 << 30 }
    }
}

/// Where something is in the unpacked sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Place {
    pub section: u32,
    pub offset: u32,
}

/// The pointer stored at offset `from` leads to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub from: u32,
    pub to: Place,
}

/// Structs in a section that mix numbers of different sizes, which matters when the byte order changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mixed {
    pub count: u32,
    pub offset: u32,
    pub of: Place,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub compression: Compression,
    pub alignment: u32,
    /// Where 16-bit and then 8-bit data begin.
    pub stops: [u32; 2],
    /// Little endian, whatever the file was. What its pointers hold means nothing.
    pub data: Vec<u8>,
    pub pointers: Vec<Pointer>,
    pub mixed: Vec<Mixed>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub platform: Platform,
    pub version: u32,
    pub type_tag: u32,
    pub extra_tags: [u32; 4],
    pub string_database_checksum: u32,
    pub root_type: Place,
    pub root: Place,
    pub sections: Vec<Section>,
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(array::from_fn(|i| bytes[at + i]))
}

fn slice(data: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    data.get(at..)?.get(..len)
}

fn cut<T>(value: Option<T>) -> Result<T, FileError> {
    match value {
        Some(value) => Ok(value),
        None => damaged("the file is cut short"),
    }
}

pub(crate) struct Header {
    pub platform: Platform,
    pub size: usize,
    pub checksum: u32,
    /// Where the section table starts in the file.
    pub table: usize,
    pub count: usize,
    fields: [u32; TABLE / 4],
}

impl Header {
    pub fn read(data: &[u8]) -> Result<Self, FileError> {
        let Some(platform) = data.first_chunk().and_then(Platform::from_magic) else {
            return Err(FileError::Unknown);
        };
        let word = |at| read_word(data, at, platform.big_endian);
        if word(20)? != 0 {
            return damaged("unknown header format");
        }
        let offset = word(MAGIC + 12)? as usize;
        let count = word(MAGIC + 16)? as usize;
        if count > MAX_SECTIONS {
            return damaged(format!("it has {count} sections"));
        }
        // An older header is shorter: the section table is where the newer fields would be.
        let mut fields = [0; TABLE / 4];
        for (i, field) in fields.iter_mut().enumerate().take(offset / 4) {
            *field = word(MAGIC + i * 4)?;
        }
        cut(slice(data, MAGIC + offset, count * SECTION))?;
        Ok(Self {
            platform,
            size: word(16)? as usize,
            checksum: fields[2],
            table: MAGIC + offset,
            count,
            fields,
        })
    }

    fn place(&self, field: usize) -> Place {
        Place {
            section: self.fields[field],
            offset: self.fields[field + 1],
        }
    }
}

fn read_word(data: &[u8], at: usize, big_endian: bool) -> Result<u32, FileError> {
    let bytes = cut(slice(data, at, 4).and_then(<[u8]>::first_chunk))?;
    Ok(match big_endian {
        true => u32::from_be_bytes(*bytes),
        false => u32::from_le_bytes(*bytes),
    })
}

impl File {
    pub fn read(data: &[u8], limits: Limits) -> Result<Self, FileError> {
        let header = Header::read(data)?;
        let mut reader = Reader {
            data,
            big_endian: header.platform.big_endian,
            room: limits.unpacked,
        };
        let sections = (0..header.count)
            .map(|i| reader.section(header.table + i * SECTION))
            .collect::<Result<_, _>>()?;
        let mut file = Self {
            platform: header.platform,
            version: header.fields[0],
            type_tag: header.fields[9],
            extra_tags: array::from_fn(|i| header.fields[10 + i]),
            string_database_checksum: header.fields[14],
            root_type: header.place(5),
            root: header.place(7),
            sections,
        };
        file.check()?;
        if file.platform.big_endian {
            crate::tree::swap_mixed(&mut file)?;
        }
        Ok(file)
    }

    pub(crate) fn check(&self) -> Result<(), FileError> {
        for (i, section) in self.sections.iter().enumerate() {
            let len = section.data.len();
            for pointer in &section.pointers {
                if slice(
                    &section.data,
                    pointer.from as usize,
                    self.platform.pointer_size,
                )
                .is_none()
                {
                    return damaged(format!("section {i} has a pointer past its end"));
                }
                if pointer.to.section as usize >= self.sections.len() {
                    return damaged(format!("a pointer leads to section {}", pointer.to.section));
                }
            }
            for mixed in &section.mixed {
                if mixed.offset as usize > len || mixed.of.section as usize >= self.sections.len() {
                    return damaged(format!("section {i} has structs past its end"));
                }
            }
        }
        Ok(())
    }
}

struct Reader<'a> {
    data: &'a [u8],
    big_endian: bool,
    room: usize,
}

impl Reader<'_> {
    fn section(&mut self, at: usize) -> Result<Section, FileError> {
        let mut entry = [0; SECTION / 4];
        for (i, value) in entry.iter_mut().enumerate() {
            *value = read_word(self.data, at + i * 4, self.big_endian)?;
        }
        let [code, offset, packed, size, alignment, first16, first8, ..] = entry;
        let [.., pointers_at, pointer_count, mixed_at, mixed_count] = entry;
        let Some(compression) = Compression::from_code(code) else {
            return damaged(format!("unknown compression {code}"));
        };
        let stops = [first16 as usize, first8 as usize];
        let mut data = if size == 0 {
            Vec::new()
        } else {
            let packed = cut(slice(self.data, offset as usize, packed as usize))?;
            self.unpack(compression, packed, size as usize, stops)?
        };
        if self.big_endian {
            swap_section(&mut data, stops)?;
        }
        let pointers = self.fixups(compression, pointers_at, pointer_count)?;
        let mixed = self.fixups(compression, mixed_at, mixed_count)?;
        Ok(Section {
            compression,
            alignment,
            stops: [first16, first8],
            data,
            pointers: pointers
                .into_iter()
                .map(|[from, section, offset]| Pointer {
                    from,
                    to: Place { section, offset },
                })
                .collect(),
            mixed: mixed
                .into_iter()
                .map(|[count, offset, section, to]| Mixed {
                    count,
                    offset,
                    of: Place {
                        section,
                        offset: to,
                    },
                })
                .collect(),
        })
    }

    /// `count` entries of `N` numbers each.
    fn fixups<const N: usize>(
        &mut self,
        compression: Compression,
        at: u32,
        count: u32,
    ) -> Result<Vec<[u32; N]>, FileError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let at = at as usize;
        let size = count as usize * N * 4;
        let bytes = if compression.packs_fixups() {
            let packed = read_word(self.data, at, self.big_endian)? as usize;
            let packed = cut(slice(self.data, at + 4, packed))?;
            self.unpack(compression, packed, size, [0; 2])?
        } else {
            let stored = cut(slice(self.data, at, size))?;
            self.unpack(Compression::None, stored, size, [0; 2])?
        };
        let entries = bytes.chunks_exact(N * 4);
        Ok(entries
            .map(|entry| {
                array::from_fn(|i| match self.big_endian {
                    true => u32_at(entry, i * 4).swap_bytes(),
                    false => u32_at(entry, i * 4),
                })
            })
            .collect())
    }

    fn unpack(
        &mut self,
        compression: Compression,
        packed: &[u8],
        size: usize,
        stops: [usize; 2],
    ) -> Result<Vec<u8>, FileError> {
        self.room = match self.room.checked_sub(size) {
            Some(room) => room,
            None => return damaged("it is too large"),
        };
        match compression.unpack(packed, size, stops, self.big_endian) {
            Some(data) if data.len() == size => Ok(data),
            _ => damaged("a section can't be unpacked"),
        }
    }
}

pub(crate) fn swap_section(data: &mut [u8], stops: [usize; 2]) -> Result<(), FileError> {
    let Some(numbers) = data.get_mut(..stops[1]) else {
        return damaged("a section is shorter than its parts");
    };
    let Some((words, halves)) = numbers.split_at_mut_checked(stops[0]) else {
        return damaged("a section is shorter than its parts");
    };
    swap(words, 4);
    swap(halves, 2);
    Ok(())
}

/// Turns the byte order around in numbers of `size` bytes.
pub(crate) fn swap(data: &mut [u8], size: usize) {
    data.chunks_exact_mut(size).for_each(<[u8]>::reverse);
}
