//! Compares textures with the original DLL.
#![cfg(windows)]
#![allow(clippy::missing_transmute_annotations)]

mod common;

use std::fs;

use common::bench::{Address, Check, pointer_at};
use common::original::{Original, call};
use trove_rig::convert::convert;
use trove_rig::material::{Level, PixelLayout, Texture};
use trove_rig::texture::{BINK, Filter, Packing, Picture, RAW, S3TC, YCOCG};
use trove_rig::{File, Limits, Scene, Tree, Types};

fn int_at(at: Address, by: usize) -> i32 {
    unsafe { at.add(by).cast::<i32>().read_unaligned() }
}

fn words(layout: &PixelLayout) -> [i32; 9] {
    let mut words = [layout.bytes; 9];
    words[1..5].copy_from_slice(&layout.shifts);
    words[5..].copy_from_slice(&layout.bits);
    words
}

fn layout_at(at: Address) -> PixelLayout {
    let word = |i: usize| int_at(at, i * 4);
    PixelLayout {
        bytes: word(0),
        shifts: std::array::from_fn(|i| word(1 + i)),
        bits: std::array::from_fn(|i| word(5 + i)),
    }
}

fn texture_at(at: Address) -> Texture {
    let images = (0..int_at(at, 64) as usize).map(|i| {
        let image = unsafe { pointer_at(at, 68).add(i * 12) };
        let levels = (0..int_at(image, 0) as usize).map(|i| {
            let level = unsafe { pointer_at(image, 4).add(i * 16) };
            let pixels = pointer_at(level, 8);
            let size = int_at(level, 4) as usize;
            Level {
                stride: int_at(level, 0),
                pixels: unsafe { std::slice::from_raw_parts(pixels, size) }.to_vec(),
            }
        });
        levels.collect()
    });
    Texture {
        kind: int_at(at, 8),
        width: int_at(at, 12),
        height: int_at(at, 16),
        encoding: int_at(at, 20),
        format: int_at(at, 24),
        layout: layout_at(unsafe { at.add(28) }),
        images: images.collect(),
        ..Texture::default()
    }
}

/// Compares all pictures of a texture.
fn compare(original: &Original, check: &mut Check, ours: &Texture, theirs: Address) {
    let mut best = [0i32; 9];
    let found = call!(original, "GrannyGetRecommendedPixelLayout", (theirs => Address, best.as_mut_ptr() => *mut i32) -> bool);
    let same = ours.best_layout().map(|layout| words(&layout)) == found.then_some(best);
    check.that("best layouts", same, || {
        format!("{:?}, {best:?}", ours.best_layout())
    });
    let to = words(&PixelLayout::rgba([8; 4]));
    for (i, image) in ours.images.iter().enumerate() {
        for level in 0..image.len() {
            let [width, height] = ours.size(level);
            // The original forgets parts of blocks.
            if matches!(ours.encoding, S3TC | YCOCG) && (width % 4 != 0 || height % 4 != 0) {
                continue;
            }
            if ours.encoding == BINK && width * height > 256 {
                // Starts with how much memory the original takes to work in, too little for small textures.
                let image = unsafe { pointer_at(theirs, 68).add(i * 12) };
                let level = unsafe { pointer_at(image, 4).add(level * 16) };
                let size = pointer_at(level, 8).cast_mut().cast::<u32>();
                unsafe { size.write_unaligned(size.read_unaligned() + (1 << 24)) };
            }
            let mut theirs_pixels = vec![[0u8; 4]; width * height];
            let done = call!(original, "GrannyCopyTextureImage", (
                theirs => Address, i as i32 => i32, level as i32 => i32, to.as_ptr() => *const i32,
                width as i32 => i32, height as i32 => i32, width as i32 * 4 => i32,
                theirs_pixels.as_mut_ptr().cast() => *mut u8
            ) -> bool);
            assert!(done);
            let picture = match ours.picture(i, level) {
                Ok(picture) => picture,
                Err(error) => {
                    check.that("pictures", false, || error.to_string());
                    continue;
                }
            };
            // Without alpha the original leaves out what it is.
            let alpha = ours.layout.has_alpha() || ours.format & 1 != 0 || ours.encoding != BINK;
            let alpha = alpha && (ours.encoding != RAW || ours.layout.has_alpha());
            let pairs = picture.pixels.iter().zip(&theirs_pixels);
            let mut wrong = pairs
                .enumerate()
                .filter(|(_, (a, b))| a[..3] != b[..3] || alpha && a[3] != b[3]);
            let first = wrong.next();
            let count = wrong.count() + usize::from(first.is_some());
            check.that("pictures", first.is_none(), || {
                format!(
                    "{}, {}, level {level}, {width} by {height}, {count} wrong, first {first:?}",
                    ours.encoding, ours.format
                )
            });
        }
    }
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn reads_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let list = types.find(info, "Textures", 8).unwrap().1 + 4;
    let mut check = Check::default();
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let ours = convert(&Tree::with_budget(&file, usize::MAX), &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let Ok(scene) = Scene::read(&ours.root().unwrap()) else {
            continue;
        };
        if scene
            .textures
            .iter()
            .all(|texture| texture.images.is_empty())
        {
            continue;
        }
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        for (i, texture) in scene.textures.iter().enumerate() {
            check.place = format!("{}, texture {i}", path.display());
            let theirs = pointer_at(pointer_at(theirs.object, list), i * 8);
            compare(&original, &mut check, texture, theirs);
        }
    }
    check.finish();
}

/// Soft shapes with some noise, or only noise, or a single color.
fn some_picture(random: &mut dyn FnMut() -> f32, width: usize, height: usize) -> Picture {
    let noise = [0.0, 4.0, 40.0, 255.0][(random() * 4.0) as usize];
    let waves: Vec<[f32; 4]> = (0..4)
        .map(|_| {
            [
                random() * 0.3,
                random() * 0.3,
                random() * 6.0,
                random() * 127.0,
            ]
        })
        .collect();
    let clear = random() < 0.3;
    let mut pixels = Vec::new();
    for i in 0..width * height {
        let (x, y) = ((i % width) as f32, (i / width) as f32);
        let mut pixel = std::array::from_fn(|color| {
            let [across, down, start, size] = waves[color];
            let wave = (x * across + y * down + start).sin() * size + 128.0;
            (wave + (random() - 0.5) * noise).clamp(0.0, 255.0) as u8
        });
        if clear {
            pixel[3] = if pixel[3] > 128 { 255 } else { 0 };
        }
        pixels.push(pixel);
    }
    Picture {
        width,
        height,
        pixels,
    }
}

/// How far the colors and the alpha of a texture are from the picture.
fn away(texture: &Texture, picture: &Picture) -> [u64; 2] {
    let made = texture.picture(0, 0).unwrap();
    let pairs = made.pixels.iter().zip(&picture.pixels);
    pairs.fold([0; 2], |mut sum, (a, b)| {
        for i in 0..4 {
            sum[i / 3] += u64::from(a[i].abs_diff(b[i])).pow(2);
        }
        sum
    })
}

/// What fills up the first part of each plane, which the original doesn't set.
fn unset(data: &[u8]) -> Vec<usize> {
    let mut places = Vec::new();
    let size = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 4;
    while at < data.len() {
        let end = at + 8 + size(at);
        places.extend((end - 3..end).filter(|&i| data[i] == 0));
        at = end + size(at + 4);
    }
    places
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn packs_like_the_original() {
    let original = Original::load();
    let mut check = Check::default();
    let mut random = common::random(5);
    let mut sums = std::collections::BTreeMap::<String, [u64; 4]>::new();
    for case in 0..3000 {
        let side = |random: &mut dyn FnMut() -> f32| {
            let small = 1 + (random() * 40.0) as usize;
            if random() < 0.5 {
                small
            } else {
                4 << (random() * 6.0) as usize
            }
        };
        let [width, height] = [side(&mut random), side(&mut random)];
        let [wide, high] = match random() < 0.5 {
            true => [width, height],
            false => [side(&mut random), side(&mut random)],
        };
        let picture = some_picture(&mut random, wide, high);
        let filter = [Filter::Cubic, Filter::Linear, Filter::Box][(random() * 3.0) as usize];
        let levels = 1 + (random() * 5.0) as usize;
        let some = random();
        let layout = [
            PixelLayout::rgba([8; 4]),
            PixelLayout::bgra([5, 6, 5, 0]),
            PixelLayout::bgra([5, 5, 5, 1]),
            PixelLayout::rgba([4; 4]),
            PixelLayout::bgra([8, 8, 8, 0]),
            PixelLayout::rgba([10, 10, 10, 2]),
        ][(some * 6.0) as usize];
        let align = 1 << (random() * 5.0) as usize;
        let packing = [
            Packing::Raw { layout, align },
            Packing::Blocks,
            Packing::BlocksCut,
            Packing::BlocksAlpha,
            Packing::BlocksSmooth,
            Packing::BlocksBest,
            Packing::YCoCg,
            Packing::Bink {
                compression: (random() * 40.0) as usize,
                alpha: some < 0.5,
                plain: random() < 0.3,
            },
        ][case % 8];
        check.place =
            format!("case {case}, {packing:?}, {width} by {height}, {levels} levels, {filter:?}");
        let ours = Texture::pack(
            [width, height],
            std::slice::from_ref(&picture),
            levels,
            filter,
            packing,
        )
        .unwrap();

        let (w, h) = (width as i32, height as i32);
        let builder = match packing {
            Packing::Raw { layout, align } => {
                let layout = words(&layout);
                call!(&original, "GrannyBeginRawTexture", (w => i32, h => i32, layout.as_ptr() => *const i32, align as i32 => i32) -> Address)
            }
            Packing::Bink {
                compression,
                alpha,
                plain,
            } => {
                let flags = i32::from(alpha) | i32::from(plain) << 1;
                call!(&original, "GrannyBeginBinkTexture", (w => i32, h => i32, compression as i32 => i32, flags => i32) -> Address)
            }
            Packing::YCoCg => {
                call!(&original, "GrannyBeginYCoCgTexture", (w => i32, h => i32) -> Address)
            }
            Packing::BlocksBest => {
                call!(&original, "GrannyBeginBestMatchS3TCTexture", (w => i32, h => i32) -> Address)
            }
            _ => {
                call!(&original, "GrannyBeginS3TCTexture", (w => i32, h => i32, ours.format => i32) -> Address)
            }
        };
        call!(&original, "GrannySetImageScalingFilter", (builder => Address, filter as i32 => i32, filter as i32 => i32) -> ());
        // It changes the picture for some packings.
        let mut pixels = picture.pixels.clone();
        call!(&original, "GrannyEncodeImage", (
            builder => Address, wide as i32 => i32, high as i32 => i32, wide as i32 * 4 => i32,
            levels as i32 => i32, pixels.as_mut_ptr().cast() => *mut u8
        ) -> ());
        let theirs = call!(&original, "GrannyEndTexture", (builder => Address) -> Address);
        let made = texture_at(theirs);
        let head = |t: &Texture| (t.width, t.height, t.encoding, t.format, t.layout, t.kind);
        if packing != Packing::BlocksBest {
            check.that("texture", head(&ours) == head(&made), || {
                format!("{:?}\n{:?}", head(&ours), head(&made))
            });
        }
        let sizes = |t: &Texture| {
            t.images[0]
                .iter()
                .map(|l| (l.stride, l.pixels.len()))
                .collect::<Vec<_>>()
        };
        // The original leaves out what goes over the edge of the last whole block.
        let whole = (0..levels).all(|level| {
            ours.size(level)
                .iter()
                .all(|&side| side < 4 || side % 4 == 0)
        });
        if whole || !matches!(ours.encoding, S3TC | YCOCG) {
            check.that("sizes", sizes(&ours) == sizes(&made), || {
                format!("{:?}\n{:?}", sizes(&ours), sizes(&made))
            });
        }
        if matches!(packing, Packing::Raw { .. } | Packing::Bink { .. }) {
            for (level, (a, b)) in ours.images[0].iter().zip(&made.images[0]).enumerate() {
                let line = ours.size(level)[0] * ours.layout.bytes as usize;
                // What fills up the lines is not set.
                let gap = |i: usize| ours.encoding == RAW && i % a.stride as usize >= line;
                let unset =
                    if ours.encoding == BINK && ours.size(level).iter().product::<usize>() > 256 {
                        unset(&a.pixels)
                    } else {
                        Vec::new()
                    };
                let first = a
                    .pixels
                    .iter()
                    .zip(&b.pixels)
                    .enumerate()
                    .position(|(i, (a, b))| a != b && !gap(i) && !unset.contains(&i));
                check.that(
                    if ours.encoding == RAW { "raw" } else { "bink" },
                    first.is_none(),
                    || {
                        format!(
                            "level {level}, {first:?} of {}, header {:?} {:?}",
                            a.pixels.len(),
                            &a.pixels[..12.min(a.pixels.len())],
                            &b.pixels[..12.min(b.pixels.len())]
                        )
                    },
                );
            }
        } else if (wide, high) == (width, height) && packing != Packing::BlocksCut {
            let sum = sums.entry(format!("{packing:?}")).or_default();
            let (a, b) = (away(&ours, &picture), away(&made, &picture));
            *sum = [sum[0] + a[0], sum[1] + b[0], sum[2] + a[1], sum[3] + b[1]];
        }
        // Colors with fewer bits are zero at the end in the original.
        if ours.encoding != RAW || ours.layout.bits.iter().all(|bits| [0, 8].contains(bits)) {
            compare(&original, &mut check, &made, theirs);
        }
        call!(&original, "GrannyFreeBuilderResult", (theirs => Address) -> ());
    }
    for (packing, [ours, theirs, our_alpha, their_alpha]) in sums {
        println!("{packing}: colors {ours} and {theirs}, alpha {our_alpha} and {their_alpha} off");
    }
    check.finish();
}

#[test]
fn packs_and_reads() {
    let mut random = common::random(9);
    for [width, height] in [[1, 1], [3, 7], [64, 32], [61, 90]] {
        let picture = some_picture(&mut random, width, height);
        let pack = |packing| {
            Texture::pack(
                [width, height],
                std::slice::from_ref(&picture),
                3,
                Filter::Cubic,
                packing,
            )
            .unwrap()
        };
        let layout = PixelLayout::rgba([8; 4]);
        assert_eq!(
            pack(Packing::Raw { layout, align: 4 })
                .picture(0, 0)
                .unwrap(),
            picture
        );
        for alpha in [false, true] {
            let bink = |compression| {
                pack(Packing::Bink {
                    compression,
                    alpha,
                    plain: true,
                })
            };
            assert!(away(&bink(0), &picture)[0] <= 8 * (width * height) as u64);
            assert!(bink(8).images[0][0].pixels.len() <= bink(0).images[0][0].pixels.len());
        }
        for packing in [
            Packing::Blocks,
            Packing::BlocksCut,
            Packing::BlocksAlpha,
            Packing::BlocksSmooth,
            Packing::BlocksBest,
            Packing::YCoCg,
        ] {
            let texture = pack(packing);
            assert_eq!(texture.images[0].len(), 3);
            let made = texture.picture(0, 2).unwrap();
            assert_eq!([made.width, made.height], texture.size(2));
        }
    }
}

#[test]
fn single_colors_stay_close() {
    for color in [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [200, 30, 90, 255],
        [8, 250, 77, 255],
    ] {
        let picture = Picture {
            width: 4,
            height: 4,
            pixels: vec![color; 16],
        };
        for packing in [
            Packing::Blocks,
            Packing::BlocksCut,
            Packing::BlocksAlpha,
            Packing::BlocksSmooth,
            Packing::YCoCg,
        ] {
            let texture = Texture::pack(
                [4, 4],
                std::slice::from_ref(&picture),
                1,
                Filter::Box,
                packing,
            )
            .unwrap();
            for pixel in texture.picture(0, 0).unwrap().pixels {
                assert!(
                    pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 5),
                    "{packing:?} {pixel:?} {color:?}"
                );
            }
        }
    }
}

#[test]
fn refuses_wrong_pictures() {
    let picture = Picture {
        width: 4,
        height: 4,
        pixels: vec![[0; 4]; 15],
    };
    let pack = |size| {
        Texture::pack(
            size,
            std::slice::from_ref(&picture),
            1,
            Filter::Box,
            Packing::Blocks,
        )
    };
    assert!(pack([4, 4]).is_err());
    assert!(pack([0, 4]).is_err());
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn lays_pixels_out_like_the_original() {
    let original = Original::load();
    let mut check = Check::default();
    let mut random = common::random(21);
    let rgba = PixelLayout::rgba as fn([i32; 4]) -> PixelLayout;
    let bgra = PixelLayout::bgra as fn([i32; 4]) -> PixelLayout;
    for (name, order, bits) in [
        ("RGB555", rgba, [5, 5, 5, 0]),
        ("RGB565", rgba, [5, 6, 5, 0]),
        ("RGBA5551", rgba, [5, 5, 5, 1]),
        ("RGBA4444", rgba, [4; 4]),
        ("RGB888", rgba, [8, 8, 8, 0]),
        ("RGBA8888", rgba, [8; 4]),
        ("BGR555", bgra, [5, 5, 5, 0]),
        ("BGR565", bgra, [5, 6, 5, 0]),
        ("BGRA5551", bgra, [5, 5, 5, 1]),
        ("BGRA4444", bgra, [4; 4]),
        ("BGR888", bgra, [8, 8, 8, 0]),
        ("BGRA8888", bgra, [8; 4]),
    ] {
        let theirs = layout_at(pointer_at(
            original.address(&format!("Granny{name}PixelFormat")).cast(),
            0,
        ));
        let mut own = order(bits);
        if bits[3] == 0 {
            own.shifts[3] = 0;
        }
        check.that("named", own == theirs, || {
            format!("{name}: {own:?} instead of {theirs:?}")
        });
    }
    for case in 0..100_000 {
        check.place = format!("case {case}");
        let mut some = || {
            let bits: [i32; 4] = std::array::from_fn(|_| (random() * 9.0) as i32);
            let mut order = [0, 1, 2, 3];
            (1..4).for_each(|i| order.swap(i, (random() * (i + 1) as f32) as usize));
            let own = PixelLayout::ordered(bits, order);
            let mut theirs = [0i32; 9];
            let numbers = order.map(|i| i as i32);
            call!(&original, "GrannySetStockSpecification", (
                theirs.as_mut_ptr() => *mut i32, bits.as_ptr() => *const i32, numbers.as_ptr() => *const i32
            ) -> ());
            check.that("ordered", words(&own) == theirs, || {
                format!("{own:?} instead of {theirs:?}")
            });
            own
        };
        let (from, to) = (some(), some());
        let pixel = (random() * 65536.0) as u32 | ((random() * 65536.0) as u32) << 16;
        let kept = |layout: &PixelLayout| (u64::MAX >> (64 - layout.bytes * 8).min(63)) as u32;
        if from.bytes == 0 || to.bytes == 0 {
            continue;
        }
        let (old, mut new) = ((pixel & kept(&from)).to_le_bytes(), [0u8; 4]);
        call!(&original, "GrannyConvertPixelFormat", (
            1 => i32, 1 => i32, words(&from).as_ptr() => *const i32, from.bytes => i32, old.as_ptr() => Address,
            words(&to).as_ptr() => *const i32, to.bytes => i32, new.as_mut_ptr() => *mut u8
        ) -> ());
        let own = from.convert(u32::from_le_bytes(old), &to) & kept(&to);
        let theirs = u32::from_le_bytes(new);
        check.that("converted", own == theirs, || {
            format!("{own:#x} instead of {theirs:#x}: {from:?} {to:?}")
        });
        let alpha = call!(&original, "GrannyPixelLayoutHasAlpha", (words(&to).as_ptr() => *const i32) -> bool);
        check.that("alpha", alpha == to.has_alpha(), || format!("{to:?}"));
    }
    check.finish();
}
