//! S3TC: each block of 4 by 4 pixels has two colors and picks from them and two in between.

use super::Picture;

#[derive(Clone, Copy, PartialEq)]
pub enum Alpha {
    /// Only what the colors say: a pixel can be left out.
    None,
    /// Four bits for each pixel.
    Whole,
    /// Two values and what is between them.
    Between,
}

pub fn read(data: &[u8], width: usize, height: usize, alpha: Alpha) -> Option<Vec<[u8; 4]>> {
    let size = if alpha == Alpha::None { 8 } else { 16 };
    let mut pixels = vec![[0; 4]; width.checked_mul(height)?];
    let mut blocks = data.chunks_exact(size);
    let [mut across, mut down] = [width, height].map(|side| side.div_ceil(4));
    // The original leaves out blocks that go over the edge. What is there is repeated then.
    let short = blocks.len() < across * down;
    if short {
        [across, down] = [width, height].map(|side| (side / 4).max(1));
    }
    for i in 0..across * down {
        let block = blocks.next()?;
        let mut made = colors(&block[size - 8..], alpha == Alpha::None);
        match alpha {
            Alpha::None => (),
            Alpha::Whole => {
                for (i, pixel) in made.iter_mut().enumerate() {
                    pixel[3] = (block[i / 2] >> (i % 2 * 4) & 15) * 17;
                }
            }
            Alpha::Between => {
                let steps = alphas(block[0].into(), block[1].into());
                let picks = u64::from_le_bytes(block[..8].try_into().unwrap()) >> 16;
                for (i, pixel) in made.iter_mut().enumerate() {
                    pixel[3] = steps[(picks >> (i * 3) & 7) as usize];
                }
            }
        }
        let (left, top) = (i % across * 4, i / across * 4);
        for (i, pixel) in made.into_iter().enumerate() {
            let (x, y) = (left + i % 4, top + i / 4);
            if x < width && y < height {
                pixels[y * width + x] = pixel;
            }
        }
    }
    if short {
        let [right, bottom] = [across, down].map(|side| side * 4 - 1);
        for i in 0..pixels.len() {
            pixels[i] = pixels[(i / width).min(bottom) * width + (i % width).min(right)];
        }
    }
    Some(pixels)
}

fn alphas(a: u32, b: u32) -> [u8; 8] {
    let between = |i: u32, of: u32| ((a * (of - i) + b * i) / of) as u8;
    let mut steps = [a as u8, b as u8, 0, 0, 0, 0, 0, 255];
    if a > b {
        for i in 1..7 {
            steps[i as usize + 1] = between(i, 7);
        }
    } else {
        for i in 1..5 {
            steps[i as usize + 1] = between(i, 5);
        }
    }
    steps
}

/// The parts of a color of 5, 6 and 5 bits, red first.
fn parts(color: u16) -> [u32; 3] {
    [color >> 11, color >> 5 & 63, color & 31].map(u32::from)
}

pub fn full([r, g, b]: [u32; 3]) -> [u32; 3] {
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

/// Without alpha the original goes between the short colors, else between the full ones.
fn colors(block: &[u8], short: bool) -> [[u8; 4]; 16] {
    let [first, second] = [0, 2].map(|i| u16::from_le_bytes([block[i], block[i + 1]]));
    let [a, b] = [first, second].map(parts);
    let [near, far] = [a, b].map(full);
    let mix = |a: [u32; 3], b: [u32; 3], f: fn(u32, u32) -> u32| [0, 1, 2].map(|i| f(a[i], b[i]));
    let mut alpha = [255; 4];
    let [two, three] = match (first > second, short) {
        (true, true) => {
            let third = |a, b| (a * 2 + b + 1) / 3;
            [full(mix(a, b, third)), full(mix(b, a, third))]
        }
        (true, false) => {
            let third = |a, b| (a * 2 + b) / 3;
            [mix(near, far, third), mix(far, near, third)]
        }
        (false, true) => {
            alpha[3] = 0;
            [full(mix(a, b, |a, b| (a + b) / 2)), [0; 3]]
        }
        (false, false) => [mix(near, far, |a, b| (a + b) / 2), [0, 255, 255]],
    };
    let steps = [near, far, two, three];
    let picks = u32::from_le_bytes(block[4..8].try_into().unwrap());
    std::array::from_fn(|i| {
        let pick = (picks >> (i * 2) & 3) as usize;
        let [r, g, b] = steps[pick].map(|v| v as u8);
        [r, g, b, alpha[pick]]
    })
}

/// Colors from how orange and how green they are and how bright.
pub fn from_ycocg([co, cg, _, y]: [u8; 4]) -> [u8; 4] {
    let [co, cg, y] = [i32::from(co) - 127, i32::from(cg) - 127, y.into()];
    let [r, g, b] = [y - cg + co, y + cg, y - co - cg].map(|v| v.clamp(0, 255) as u8);
    [r, g, b, 255]
}

pub fn to_ycocg(picture: &Picture) -> Picture {
    let pixels = picture.pixels.iter().map(|&[r, g, b, _]| {
        let [r, g, b] = [r, g, b].map(i32::from);
        let co = ((r * 2 - b * 2 + 2) >> 2) + 127;
        let cg = ((g * 2 - b - r + 2) >> 2) + 127;
        [co as u8, cg as u8, 0, ((r + g * 2 + b + 2) >> 2) as u8]
    });
    Picture {
        pixels: pixels.collect(),
        ..*picture
    }
}

type Block = [[u8; 4]; 16];

/// The last pixels are repeated where a block goes over the edge.
fn cut(picture: &Picture) -> impl Iterator<Item = Block> {
    let (width, height) = (picture.width, picture.height);
    let starts = (0..height)
        .step_by(4)
        .flat_map(move |y| (0..width).step_by(4).map(move |x| (x, y)));
    starts.map(move |(left, top)| {
        std::array::from_fn(|i| {
            let (x, y) = ((left + i % 4).min(width - 1), (top + i / 4).min(height - 1));
            picture.pixels[y * width + x]
        })
    })
}

pub fn write(picture: &Picture, format: i32) -> Vec<u8> {
    let mut data = Vec::new();
    for block in cut(picture) {
        match format {
            2 => data.extend(whole_alpha(&block).0),
            3 => data.extend(steps_alpha(&block).0),
            _ => (),
        }
        data.extend(find_colors(&block, format));
    }
    data
}

pub fn whole_is_better<'a>(pictures: impl Iterator<Item = &'a Picture>) -> bool {
    let (whole, steps) = pictures
        .flat_map(cut)
        .fold((0, 0), |(whole, steps), block| {
            (
                whole + u64::from(whole_alpha(&block).1),
                steps + u64::from(steps_alpha(&block).1),
            )
        });
    whole < steps
}

/// The bytes and how far off they are.
fn whole_alpha(block: &Block) -> ([u8; 8], u32) {
    let mut data = [0; 8];
    let mut error = 0;
    for (i, pixel) in block.iter().enumerate() {
        let near = (u32::from(pixel[3]) + 8) / 17;
        data[i / 2] |= (near as u8) << (i % 2 * 4);
        error += (near * 17).abs_diff(pixel[3].into()).pow(2);
    }
    (data, error)
}

fn steps_alpha(block: &Block) -> ([u8; 8], u32) {
    let values = block.map(|pixel| pixel[3]);
    let ends = |values: &mut dyn Iterator<Item = u8>| {
        values.fold((255, 0), |(low, high), value| {
            (value.min(low), value.max(high))
        })
    };
    let (low, high) = ends(&mut values.into_iter());
    // The other way has 0 and 255 as steps of their own.
    let (least, most) = ends(&mut values.into_iter().filter(|value| !matches!(value, 0 | 255)));
    let other = if least > most {
        (0, 255)
    } else {
        (least, most)
    };
    let tries = [(high, low), other].map(|(a, b)| {
        let steps = alphas(a.into(), b.into());
        let mut picks = 0u64;
        let mut error = 0;
        for (i, value) in values.into_iter().enumerate() {
            let off = |pick: &usize| u32::from(steps[*pick].abs_diff(value)).pow(2);
            let pick = (0..8).min_by_key(off).unwrap();
            picks |= (pick as u64) << (i * 3);
            error += off(&pick);
        }
        let mut data = (picks << 16).to_le_bytes();
        (data[0], data[1]) = (a, b);
        (data, error)
    });
    let [first, second] = tries;
    if second.1 < first.1 { second } else { first }
}

fn short(color: [f32; 3]) -> u16 {
    let part = |value: f32, most: f32| (value.clamp(0.0, 255.0) * most / 255.0 + 0.5) as u16;
    part(color[0], 31.0) << 11 | part(color[1], 63.0) << 5 | part(color[2], 31.0)
}

/// Finds two colors that come close to all pixels: the ends of the line along which they are spread, moved
/// for as long as that helps.
fn find_colors(block: &Block, format: i32) -> [u8; 8] {
    let cut = |pixel: &[u8; 4]| format == 1 && pixel[3] < 128;
    let holes = block.iter().any(cut);
    let there: Vec<_> = block
        .iter()
        .filter(|pixel| !cut(pixel))
        .map(|p| [p[0], p[1], p[2]].map(f32::from))
        .collect();
    if there.is_empty() {
        return [0, 0, 0, 0, 255, 255, 255, 255];
    }
    let attempt = |a: u16, b: u16| -> ([u8; 8], u32) {
        let (first, second) = if (a > b) != holes { (a, b) } else { (b, a) };
        let mut data = [0; 8];
        data[..2].copy_from_slice(&first.to_le_bytes());
        data[2..4].copy_from_slice(&second.to_le_bytes());
        // With each pixel picking the same step, reading it back gives the steps.
        data[4..].fill(0b11_10_01_00);
        let read = colors(&data, format < 2);
        let steps = [read[0], read[1], read[2], read[3]];
        let choices = if first > second { 4 } else { 3 };
        let (mut picks, mut error) = (0u32, 0);
        for (i, pixel) in block.iter().enumerate() {
            let off = |pick: &usize| -> u32 {
                (0..3)
                    .map(|i| u32::from(steps[*pick][i].abs_diff(pixel[i])).pow(2))
                    .sum()
            };
            let pick = if cut(pixel) {
                3
            } else {
                (0..choices).min_by_key(off).unwrap()
            };
            picks |= (pick as u32) << (i * 2);
            error += if cut(pixel) { 0 } else { off(&pick) };
        }
        data[4..].copy_from_slice(&picks.to_le_bytes());
        (data, error)
    };
    let (low, high) = spread(&there);
    let mut best = attempt(short(low), short(high));
    let mut now = best;
    for _ in 0..8 {
        let Some([a, b]) = refit(block, &now.0, cut) else {
            break;
        };
        now = attempt(short(a), short(b));
        if now.1 >= best.1 {
            break;
        }
        best = now;
    }
    let mut step = true;
    while step && best.1 > 0 {
        step = false;
        let ends = [0, 2].map(|i| u16::from_le_bytes([best.0[i], best.0[i + 1]]));
        for end in 0..2 {
            for (shift, most) in [(11, 31), (5, 63), (0, 31)] {
                for by in [-1, 1] {
                    let mut ends = ends;
                    let part = i32::from(ends[end] >> shift) & most;
                    if !(0..=most).contains(&(part + by)) {
                        continue;
                    }
                    ends[end] = (i32::from(ends[end]) + (by << shift)) as u16;
                    let other = attempt(ends[0], ends[1]);
                    if other.1 < best.1 {
                        best = other;
                        step = true;
                    }
                }
            }
        }
    }
    best.0
}

/// The ends of the line through the middle along which colors differ the most.
fn spread(colors: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let dot = |a: &[f32; 3], b: &[f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let count = colors.len() as f32;
    let middle = [0, 1, 2].map(|i| colors.iter().map(|color| color[i]).sum::<f32>() / count);
    let offs: Vec<_> = colors
        .iter()
        .map(|color| [0, 1, 2].map(|i| color[i] - middle[i]))
        .collect();
    let longest = offs.iter().max_by(|a, b| dot(a, a).total_cmp(&dot(b, b)));
    let mut line = *longest.unwrap();
    for _ in 0..8 {
        let next = offs.iter().fold([0.0; 3], |sum, off| {
            let along = dot(off, &line);
            [0, 1, 2].map(|i| sum[i] + off[i] * along)
        });
        let size = dot(&next, &next).sqrt();
        if size < 1e-6 {
            break;
        }
        line = next.map(|v| v / size);
    }
    let size = dot(&line, &line).max(1e-12);
    let (low, high) = offs
        .iter()
        .map(|off| dot(off, &line) / size)
        .fold((0.0f32, 0.0f32), |(low, high), v| (low.min(v), high.max(v)));
    [low, high]
        .map(|at| [0, 1, 2].map(|i| middle[i] + line[i] * at))
        .into()
}

/// The two colors that fit best if each pixel keeps its pick.
fn refit(block: &Block, data: &[u8; 8], cut: impl Fn(&[u8; 4]) -> bool) -> Option<[[f32; 3]; 2]> {
    let [first, second] = [0, 2].map(|i| u16::from_le_bytes([data[i], data[i + 1]]));
    let third = if first > second {
        [1.0, 0.0, 2.0 / 3.0, 1.0 / 3.0]
    } else {
        [1.0, 0.0, 0.5, 0.0]
    };
    let picks = u32::from_le_bytes(data[4..].try_into().unwrap());
    let (mut aa, mut ab, mut bb) = (0.0, 0.0, 0.0);
    let (mut left, mut right) = ([0.0; 3], [0.0; 3]);
    for (i, pixel) in block.iter().enumerate().filter(|(_, pixel)| !cut(pixel)) {
        let a: f32 = third[(picks >> (i * 2) & 3) as usize];
        let b = 1.0 - a;
        aa += a * a;
        ab += a * b;
        bb += b * b;
        for i in 0..3 {
            left[i] += a * f32::from(pixel[i]);
            right[i] += b * f32::from(pixel[i]);
        }
    }
    let size = aa * bb - ab * ab;
    (size > 1e-6).then(|| {
        [
            [0, 1, 2].map(|i| (left[i] * bb - right[i] * ab) / size),
            [0, 1, 2].map(|i| (right[i] * aa - left[i] * ab) / size),
        ]
    })
}
