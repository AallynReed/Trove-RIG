use trove_rig::compression::Compression;
use trove_rig::{File, FileError, Limits, Platform, Strings, Tree, checksum};

const INLINE: u32 = 1;
const ARRAY: u32 = 3;
const TEXT: u32 = 8;
const F32: u32 = 10;
const U8: u32 = 12;
const U16: u32 = 16;

const PLATFORMS: [([u8; 16], Platform); 4] = [
    (
        *b"\x29\xde\x6c\xc0\xba\xa4\x53\x2b\x25\xf5\xb7\xa5\xf6\x66\xe2\xee",
        Platform::new(4, false),
    ),
    (
        *b"\xb5\x95\x11\x0e\x4b\xb5\xa5\x6a\x50\x28\x28\xeb\x04\xb3\x78\x25",
        Platform::new(4, true),
    ),
    (
        *b"\xe5\x9b\x49\x5e\x6f\x63\x1f\x14\x1e\x13\xeb\xa9\x90\xbe\xed\xc4",
        Platform::new(8, false),
    ),
    (
        *b"\xe3\xd4\x95\x31\x62\x4f\xdc\x20\x3a\xd0\x36\xcc\x89\xff\x82\xb1",
        Platform::new(8, true),
    ),
];

/// One section: types and words, then 16-bit numbers, then bytes and structs that mix sizes.
struct Builder {
    platform: Platform,
    data: Vec<u8>,
    pointers: Vec<[u32; 3]>,
}

impl Builder {
    fn at(&self) -> u32 {
        self.data.len() as u32
    }

    fn word(&mut self, value: u32) {
        self.data.extend(match self.platform.big_endian {
            true => value.to_be_bytes(),
            false => value.to_le_bytes(),
        });
    }

    fn half(&mut self, value: u16) {
        self.data.extend(match self.platform.big_endian {
            true => value.to_be_bytes(),
            false => value.to_le_bytes(),
        });
    }

    /// A pointer whose target is set later.
    fn pointer(&mut self) -> usize {
        self.pointers.push([self.at(), 0, 0]);
        self.data.extend(vec![0; self.platform.pointer_size]);
        self.pointers.len() - 1
    }

    fn aim(&mut self, pointer: usize) {
        self.pointers[pointer][2] = self.at();
    }

    /// Returns the pointers to the name and the type.
    fn field(&mut self, kind: u32, width: u32) -> [usize; 2] {
        self.word(kind);
        let pointers = [self.pointer(), self.pointer()];
        for value in [width, 7, 8, 9] {
            self.word(value);
        }
        self.data.extend(vec![0; self.platform.pointer_size]);
        pointers
    }

    fn end(&mut self) {
        let size = 20 + 3 * self.platform.pointer_size;
        self.data.extend(vec![0; size]);
    }
}

/// Items with a height, two halves and four bytes, and a list of plain halves.
fn build(magic: &[u8; 16], platform: Platform, version: u32) -> Vec<u8> {
    let mut b = Builder {
        platform,
        data: Vec::new(),
        pointers: Vec::new(),
    };
    let part = b.at();
    let pair = b.field(U16, 2);
    b.end();
    let item = b.at();
    let height = b.field(F32, 0);
    let inside = b.field(INLINE, 0);
    let bytes = b.field(U8, 4);
    b.end();
    let half = b.at();
    let value = b.field(U16, 0);
    b.end();
    let root_type = b.at();
    let name = b.field(TEXT, 0);
    let items = b.field(ARRAY, 0);
    let halves = b.field(ARRAY, 0);
    b.end();
    for (field, of) in [(inside, part), (items, item), (halves, half)] {
        b.pointers[field[1]][2] = of;
    }
    let untyped = [pair, height, bytes, value, name].map(|field| field[1]);

    let root = b.at();
    let title = b.pointer();
    b.word(2);
    let first_item = b.pointer();
    b.word(3);
    let first_half = b.pointer();
    let first16 = b.at();
    b.aim(first_half);
    for value in [1, 2, 0x1234] {
        b.half(value);
    }
    let first8 = b.at();
    b.data.extend([0; 2]);
    b.aim(first_item);
    let mixed = b.at();
    for i in 0..2 {
        b.word((1.5 + i as f32).to_bits());
        b.half(300);
        b.half(400 + i);
        b.data.extend([1, 2, 3, 4]);
    }
    let names = [
        (pair[0], "Pair"),
        (height[0], "Height"),
        (inside[0], "Inside"),
        (bytes[0], "Bytes"),
        (value[0], "Value"),
        (name[0], "Name"),
        (items[0], "Items"),
        (halves[0], "Halves"),
        (title, "a rock"),
    ];
    for (pointer, text) in names {
        b.aim(pointer);
        b.data.extend(text.bytes());
        b.data.push(0);
    }
    let mut kept: Vec<_> = b.pointers.iter().enumerate().collect();
    kept.retain(|(i, _)| !untyped.contains(i));
    let pointers: Vec<_> = kept.into_iter().map(|(_, p)| *p).collect();
    b.pointers = Vec::new();

    let body = std::mem::take(&mut b.data);
    let table = if version == 6 { 56 } else { 72 };
    let start = 32 + table + 44;
    let size = b.platform.pointer_size as u32;
    let len = body.len() as u32;
    let after = start + len;
    let count = pointers.len() as u32;
    let mixed_at = after + count * 12;
    b.data.extend(magic);
    for value in [start, 0, 0, 0] {
        b.word(value);
    }
    for value in [version, mixed_at + 16, 0, table, 1, 0, root_type, 0, root] {
        b.word(value);
    }
    for value in [0x8000_0039, 11, 12, 13, 14] {
        b.word(value);
    }
    if version > 6 {
        for value in [0; 4] {
            b.word(value);
        }
    }
    let entry = [
        0, start, len, len, size, first16, first8, after, count, mixed_at, 1,
    ];
    for value in entry {
        b.word(value);
    }
    b.data.extend(body);
    for value in pointers.into_iter().flatten().chain([2, mixed, 0, item]) {
        b.word(value);
    }
    let covered = b.data[32 + table as usize..].to_vec();
    let sum = checksum::crc32(&covered);
    b.data[40..44].copy_from_slice(&match platform.big_endian {
        true => sum.to_be_bytes(),
        false => sum.to_le_bytes(),
    });
    b.data
}

#[test]
fn reads_files_of_every_platform() {
    for (magic, platform) in PLATFORMS {
        for version in [6, 7] {
            let data = build(&magic, platform, version);
            assert!(checksum::matches(&data));
            let file = File::read(&data, Limits::default()).unwrap();
            assert_eq!((file.platform, file.version), (platform, version));
            assert_eq!(file.type_tag, 0x8000_0039);
            assert_eq!(file.extra_tags, [11, 12, 13, 14]);
            assert_eq!(file.string_database_checksum, 0);
            assert_eq!(file.sections[0].compression, Compression::None);

            let tree = Tree::new(&file);
            let root = tree.root().unwrap();
            assert_eq!(root.structure().fields[0].extra, [7, 8, 9]);
            assert_eq!(root.text("name").unwrap().unwrap(), "a rock");
            let halves = root.list("Halves").unwrap();
            assert_eq!(halves.integers().unwrap(), [1, 2, 0x1234]);
            let items: Result<Vec<_>, _> = root.list("Items").unwrap().iter().collect();
            let items = items.unwrap();
            assert_eq!(items.len(), 2);
            assert_eq!(items[1].floats("Height").unwrap(), [2.5]);
            assert_eq!(items[1].integer("Bytes").unwrap(), 1);
            let inside = items[1].object("Inside").unwrap().unwrap();
            assert_eq!(inside.integer("Pair").unwrap(), 300);
            assert_eq!(root.integer("Missing").unwrap(), 0);
        }
    }
}

#[test]
fn looks_up_texts_in_a_database() {
    let strings = Strings::new(vec![b"first".to_vec(), b"second".to_vec()]);
    for (magic, platform) in PLATFORMS {
        let mut data = build(&magic, platform, 7);
        let sum = strings.checksum;
        data[88..92].copy_from_slice(&match platform.big_endian {
            true => sum.to_be_bytes(),
            false => sum.to_le_bytes(),
        });
        let mut file = File::read(&data, Limits::default()).unwrap();
        assert_eq!(file.string_database_checksum, sum);
        let other = Strings::new(vec![b"other".to_vec()]);
        assert!(Tree::new(&file).with_strings(&other).is_err());

        let low = match platform.big_endian {
            true => platform.pointer_size - 4,
            false => 0,
        };
        let root = file.root.offset as usize;
        file.sections[0].data[root + low] = 1;
        file.sections[0]
            .pointers
            .retain(|pointer| pointer.from as usize != root);
        assert!(Tree::new(&file).root().unwrap().text("Name").is_err());
        for (number, text) in [(0, Some("first")), (1, Some("second")), (2, None)] {
            file.sections[0].data[root + low] = number;
            let tree = Tree::new(&file).with_strings(&strings).unwrap();
            let found = tree.root().unwrap().text("first");
            assert_eq!(found.ok().flatten().as_deref(), text);
        }
    }
}

/// The magic as a machine of the other byte order would have written it, and the oldest one.
#[test]
fn knows_every_magic() {
    let (magic, platform) = PLATFORMS[2];
    let mut turned = build(&magic, platform, 7);
    turned[..16]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|w| w.reverse());
    let file = File::read(&turned, Limits::default()).unwrap();
    assert_eq!(file.platform, platform);

    let old = b"\xb8\x67\xb0\xca\xf8\x6d\xb1\x0f\x84\x72\x8c\x7e\x5e\x19\x00\x1e";
    for (big_endian, magic) in [(false, *old), (true, reversed(*old))] {
        let platform = Platform::new(4, big_endian);
        let file = File::read(&build(&magic, platform, 6), Limits::default()).unwrap();
        assert_eq!(file.platform, platform);
    }
    assert_eq!(
        File::read(b"no Granny file at all", Limits::default()),
        Err(FileError::Unknown)
    );
}

fn reversed(mut magic: [u8; 16]) -> [u8; 16] {
    magic
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|w| w.reverse());
    magic
}

#[test]
fn survives_damage() {
    for (magic, platform) in PLATFORMS {
        let good = build(&magic, platform, 7);
        for len in 0..good.len() {
            assert!(File::read(&good[..len], Limits::default()).is_err());
        }
        let limits = Limits { unpacked: 100 };
        assert!(File::read(&good, limits).is_err());
        for at in 0..good.len() {
            for change in [0x01, 0x80, 0xff] {
                let mut data = good.clone();
                data[at] ^= change;
                let Ok(file) = File::read(&data, Limits::default()) else {
                    continue;
                };
                let tree = Tree::new(&file);
                let Ok(root) = tree.root() else { continue };
                let _ = root.text("Name");
                if let Ok(items) = root.list("Items") {
                    let _ = items.iter().take(100).filter_map(Result::ok).last();
                }
            }
        }
    }
}
