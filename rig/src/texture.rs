//! Pictures as pixels.

mod blocks;
mod pixels;
mod scale;
mod wavelet;

use crate::error::{FileError, damaged};
use crate::material::{Level, PixelLayout, Texture};

/// Pixels as they are.
pub const RAW: i32 = 1;
/// Blocks of 4 by 4 pixels, what graphics cards read.
pub const S3TC: i32 = 2;
/// Wavelets.
pub const BINK: i32 = 3;
/// S3TC blocks with the brightness where the alpha would be.
pub const YCOCG: i32 = 4;

/// Red, green, blue and alpha of each pixel, a byte each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 4]>,
}

/// How pixels are mixed when a picture gets another size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    Cubic,
    Linear,
    Box,
}

/// What to turn pictures into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    /// Each line takes a multiple of `align` bytes.
    Raw { layout: PixelLayout, align: usize },
    /// Blocks without alpha.
    Blocks,
    /// Blocks where a pixel is there or not.
    BlocksCut,
    /// Blocks with four bits of alpha for each pixel.
    BlocksAlpha,
    /// Blocks with two values for alpha and steps between them.
    BlocksSmooth,
    /// Whichever of the last two fits better.
    BlocksBest,
    /// Aims for one byte where unpacked pixels have `compression`. With `plain`, red, green and blue count the same.
    Bink {
        compression: usize,
        alpha: bool,
        plain: bool,
    },
    /// Better colors than the other blocks, but no alpha.
    YCoCg,
}

impl Texture {
    /// All pictures are brought to one size. Each gets `levels` sizes, every one half of the one before.
    pub fn pack(
        [width, height]: [usize; 2],
        pictures: &[Picture],
        levels: usize,
        filter: Filter,
        packing: Packing,
    ) -> Result<Self, FileError> {
        let whole = |side: usize| i32::try_from(side).ok().filter(|&side| side > 0);
        let (Some(wide), Some(high)) = (whole(width), whole(height)) else {
            return damaged("a texture can't have this size");
        };
        let wrong = |picture: &Picture| {
            let size = picture.width.checked_mul(picture.height);
            picture.pixels.is_empty() || size != Some(picture.pixels.len())
        };
        if pictures.iter().any(wrong) {
            return damaged("a picture has more or fewer pixels than its size says");
        }
        let blocks = PixelLayout::bgra;
        let (encoding, format, layout) = match packing {
            Packing::Raw { layout, .. } => (RAW, 0, layout),
            Packing::Blocks => (S3TC, 0, blocks([5, 6, 5, 0])),
            Packing::BlocksCut => (S3TC, 1, blocks([5, 5, 5, 1])),
            Packing::BlocksAlpha => (S3TC, 2, blocks([8; 4])),
            Packing::BlocksSmooth | Packing::BlocksBest => (S3TC, 3, blocks([8; 4])),
            Packing::Bink { alpha, plain, .. } => {
                let format = wavelet::NEWER | i32::from(plain) << 1 | i32::from(alpha);
                (
                    BINK,
                    format,
                    PixelLayout::rgba([8, 8, 8, i32::from(alpha) * 8]),
                )
            }
            Packing::YCoCg => (YCOCG, 0, blocks([8, 8, 8, 0])),
        };
        if encoding == RAW && !(1..=4).contains(&layout.bytes) {
            return damaged("a pixel can only have one to four bytes");
        }
        let mut texture = Self {
            width: wide,
            height: high,
            encoding,
            format,
            layout: if encoding == RAW {
                layout
            } else {
                layout.without_gaps()
            },
            ..Self::default()
        };
        let sizes: Vec<_> = (0..levels).map(|level| texture.size(level)).collect();
        let scaled = |picture: &Picture| {
            let levels = sizes
                .iter()
                .map(|&[width, height]| picture.scaled(width, height, filter));
            levels.collect::<Vec<_>>()
        };
        let pictures: Vec<_> = pictures.iter().map(scaled).collect();
        if packing == Packing::BlocksBest {
            let all = || pictures.iter().flatten();
            texture.format = if blocks::whole_is_better(all()) { 2 } else { 3 };
        }
        let level = |picture: &Picture| {
            let across = picture.width.max(4) as i32;
            let (stride, pixels) = match (packing, texture.format) {
                (Packing::Raw { align, .. }, _) => layout.write(picture, align),
                (Packing::Bink { compression, .. }, format) => {
                    (0, wavelet::pack(picture, format, compression))
                }
                (Packing::YCoCg, _) => (across, blocks::write(&blocks::to_ycocg(picture), 3)),
                (_, format) => (
                    across / if format < 2 { 2 } else { 1 },
                    blocks::write(picture, format),
                ),
            };
            Level { stride, pixels }
        };
        let images = pictures
            .iter()
            .map(|levels| levels.iter().map(level).collect());
        texture.images = images.collect();
        Ok(texture)
    }

    /// Adds smaller and smaller sizes, until one side is a single pixel. The pixels are unpacked for that.
    /// Textures that have more than one size or image already stay as they are.
    pub fn add_levels(&mut self) -> Result<(), FileError> {
        let [levels] = self.images.as_slice() else {
            return Ok(());
        };
        let [width, height] = self.size(0);
        let count = width.min(height).ilog2() as usize;
        if levels.len() != 1 || count < 2 {
            return Ok(());
        }
        let alpha = i32::from(self.layout.has_alpha()) * 8;
        let packing = Packing::Raw {
            layout: PixelLayout::rgba([8, 8, 8, alpha]),
            align: 4,
        };
        let picture = self.picture(0, 0)?;
        let new = Self::pack(
            [width, height],
            &[picture],
            count,
            Filter::default(),
            packing,
        )?;
        *self = Self {
            file_name: std::mem::take(&mut self.file_name),
            kind: self.kind,
            extra: self.extra.take(),
            ..new
        };
        Ok(())
    }

    /// How large a level is. Each is half of the one before.
    pub fn size(&self, level: usize) -> [usize; 2] {
        [self.width, self.height].map(|side| {
            let side = side.max(0) as usize;
            side.checked_shr(level as u32).unwrap_or(0).max(1)
        })
    }

    pub fn picture(&self, image: usize, level: usize) -> Result<Picture, FileError> {
        let found = self.images.get(image).and_then(|image| image.get(level));
        let Some(Level { stride, pixels }) = found else {
            return damaged("the texture has no such image");
        };
        let [width, height] = self.size(level);
        // Even Bink takes some bytes for a part of 16 by 16, so this many pixels can't come from so little.
        if width.saturating_mul(height) > pixels.len().saturating_mul(1 << 16) {
            return damaged("the texture has too few bytes");
        }
        let read = match (self.encoding, self.format) {
            (RAW, _) => self.layout.read(pixels, *stride, width, height),
            (S3TC, 0 | 1) => blocks::read(pixels, width, height, blocks::Alpha::None),
            (S3TC, 2) => blocks::read(pixels, width, height, blocks::Alpha::Whole),
            (S3TC, 3) => blocks::read(pixels, width, height, blocks::Alpha::Between),
            (YCOCG, _) => blocks::read(pixels, width, height, blocks::Alpha::Between)
                .map(|pixels| pixels.into_iter().map(blocks::from_ycocg).collect()),
            (BINK, format) => {
                let alpha = i32::from(self.layout.has_alpha());
                wavelet::read(pixels, width, height, format | alpha)
            }
            (encoding, format) => {
                return damaged(format!("unknown texture encoding {encoding}, {format}"));
            }
        };
        match read {
            Some(pixels) => Ok(Picture {
                width,
                height,
                pixels,
            }),
            None => damaged("the pixels of a texture can't be read"),
        }
    }

    /// The layout that keeps all that the pixels hold.
    pub fn best_layout(&self) -> Option<PixelLayout> {
        match (self.encoding, self.format) {
            (RAW | BINK, _) => Some(self.layout),
            (S3TC, 0) => Some(PixelLayout::bgra([5, 6, 5, 0]).without_gaps()),
            (S3TC, 1) => Some(PixelLayout::bgra([5, 5, 5, 1])),
            (S3TC, _) => Some(PixelLayout::bgra([8; 4])),
            (YCOCG, _) => Some(PixelLayout::bgra([8, 8, 8, 0]).without_gaps()),
            _ => None,
        }
    }
}
