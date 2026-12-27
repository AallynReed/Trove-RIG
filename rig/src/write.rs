//! Turns a file in memory into bytes.

use crate::checksum::crc32;
use crate::compression::Compression;
use crate::error::{FileError, damaged};
use crate::file::{File, MAGIC, SECTION, Section, TABLE, swap_section};
use crate::tree::swap_mixed;

const VERSION: u32 = 7;
/// What everything in a file starts at a multiple of.
const ALIGNMENT: usize = 4;

impl File {
    /// Always in the newest format. Sections keep their compression.
    pub fn write(&self) -> Result<Vec<u8>, FileError> {
        self.write_aligned(ALIGNMENT)
    }

    /// `alignment` is a power of two from 4 up, such as the size of a disk's blocks.
    pub fn write_aligned(&self, alignment: usize) -> Result<Vec<u8>, FileError> {
        assert!(alignment >= ALIGNMENT && alignment.is_power_of_two());
        self.check()?;
        let big_endian = self.platform.big_endian;
        let mut sections = self.sections.clone();
        for section in &mut sections {
            for pointer in &section.pointers {
                section.data[pointer.from as usize..][..self.platform.pointer_size].fill(0);
            }
        }
        if big_endian {
            let mut file = Self {
                sections,
                ..self.clone()
            };
            swap_mixed(&mut file)?;
            sections = file.sections;
        }

        let mut out = Output {
            start: MAGIC + TABLE + sections.len() * SECTION,
            data: Vec::new(),
            alignment,
            big_endian,
        };
        let mut table = Vec::new();
        for section in &mut sections {
            let size = section.data.len().next_multiple_of(alignment);
            section.data.resize(size, 0);
            if big_endian {
                swap_section(&mut section.data, section.stops.map(|stop| stop as usize))?;
            }
            let stops = section.stops.map(|stop| stop as usize);
            let packed = pack(section.compression, &section.data, stops, big_endian)?;
            let (at, len) = out.add(&packed)?;
            let [first16, first8] = section.stops;
            table.push([
                section.compression.code(),
                at,
                len.next_multiple_of(alignment as u32),
                number(size)?,
                section.alignment,
                first16,
                first8,
                0,
                number(section.pointers.len())?,
                0,
                number(section.mixed.len())?,
            ]);
        }
        for (section, row) in sections.iter().zip(&mut table) {
            let pointers = section.pointers.iter();
            let pointers = pointers.flat_map(|p| [p.from, p.to.section, p.to.offset]);
            row[7] = out.fixups(section, pointers.collect())?;
            let mixed = section.mixed.iter();
            let mixed = mixed.flat_map(|m| [m.count, m.offset, m.of.section, m.of.offset]);
            row[9] = out.fixups(section, mixed.collect())?;
        }

        let mut rest = out.words(table.as_flattened());
        rest.append(&mut out.data);
        let size = MAGIC + TABLE + rest.len();
        let mut header = self.platform.magic().to_vec();
        header.extend([number(out.start)?, 0, 0, 0]);
        header.extend([
            VERSION,
            number(size)?,
            crc32(&rest),
            TABLE as u32,
            number(sections.len())?,
        ]);
        for place in [self.root_type, self.root] {
            header.extend([place.section, place.offset]);
        }
        header.push(self.type_tag);
        header.extend(self.extra_tags);
        header.extend([self.string_database_checksum, 0, 0, 0]);
        let mut all = out.words(&header);
        all.append(&mut rest);
        Ok(all)
    }
}

struct Output {
    /// Where `data` starts in the file.
    start: usize,
    data: Vec<u8>,
    alignment: usize,
    big_endian: bool,
}

impl Output {
    /// Gives where it is in the file and how long.
    fn add(&mut self, bytes: &[u8]) -> Result<(u32, u32), FileError> {
        let at = (self.start + self.data.len()).next_multiple_of(self.alignment);
        if !bytes.is_empty() {
            self.data.resize(at - self.start, 0);
            self.data.extend(bytes);
            let end = (self.start + self.data.len()).next_multiple_of(self.alignment);
            self.data.resize(end - self.start, 0);
        }
        Ok((number(at)?, number(bytes.len())?))
    }

    fn fixups(&mut self, section: &Section, entries: Vec<u32>) -> Result<u32, FileError> {
        let mut bytes = self.words(&entries);
        if section.compression.packs_fixups() && !bytes.is_empty() {
            let packed = pack(section.compression, &bytes, [0; 2], self.big_endian)?;
            bytes = self.words(&[number(packed.len())?]);
            bytes.extend(packed);
        }
        Ok(self.add(&bytes)?.0)
    }

    fn words(&self, words: &[u32]) -> Vec<u8> {
        let bytes = words.iter().map(|word| match self.big_endian {
            true => word.to_be_bytes(),
            false => word.to_le_bytes(),
        });
        bytes.flatten().collect()
    }
}

fn pack(
    compression: Compression,
    data: &[u8],
    stops: [usize; 2],
    big_endian: bool,
) -> Result<Vec<u8>, FileError> {
    match compression.pack(data, stops, big_endian) {
        Some(packed) => Ok(packed),
        None => damaged(format!("{compression:?} can't be written")),
    }
}

fn number(size: usize) -> Result<u32, FileError> {
    match u32::try_from(size) {
        Ok(size) if size <= i32::MAX as u32 => Ok(size),
        _ => damaged("too large for a file"),
    }
}
