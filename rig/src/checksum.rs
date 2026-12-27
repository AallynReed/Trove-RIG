//! The CRC-32 in a file's header. It covers the section table and everything after the header.

use crate::file::{Header, SECTION};

const TABLE: [u32; 256] = table();

const fn table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ (0xedb8_8320 * (value & 1));
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
}

pub fn crc32<'a>(data: impl IntoIterator<Item = &'a u8>) -> u32 {
    !data.into_iter().fold(!0, |crc: u32, &byte| {
        (crc >> 8) ^ TABLE[usize::from(crc as u8 ^ byte)]
    })
}

/// Whether a whole file, as stored, has the checksum its header says. Reading a file never checks this.
pub fn matches(data: &[u8]) -> bool {
    let Ok(header) = Header::read(data) else {
        return false;
    };
    let table = data.get(header.table..header.table + header.count * SECTION);
    let (Some(table), Some(rest)) = (table, data.get(header.size..)) else {
        return false;
    };
    crc32(table.iter().chain(rest)) == header.checksum
}
