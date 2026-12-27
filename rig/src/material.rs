//! What surfaces look like: materials and the pictures on them.

use crate::build::Fill;
use crate::error::FileError;
use crate::extra::Extra;
use crate::file::Place;
use crate::tree::Object;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    pub name: String,
    /// Other materials of the scene and what they are for, such as the color or the shine.
    pub maps: Vec<(String, Option<usize>)>,
    /// A texture of the scene.
    pub texture: Option<usize>,
    pub extra: Option<Extra>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texture {
    pub file_name: String,
    pub kind: i32,
    pub width: i32,
    pub height: i32,
    pub encoding: i32,
    /// Depends on the encoding.
    pub format: i32,
    pub layout: PixelLayout,
    /// A cube map has six.
    pub images: Vec<Vec<Level>>,
    pub extra: Option<Extra>,
}

/// Where each color is in the bits of a pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelLayout {
    pub bytes: i32,
    pub shifts: [i32; 4],
    pub bits: [i32; 4],
}

/// A picture in one size.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Level {
    /// Bytes from one line of pixels to the next.
    pub stride: i32,
    pub pixels: Vec<u8>,
}

impl Material {
    pub(crate) fn read<'a>(
        object: &Object<'a>,
        mut material: impl FnMut(Object<'a>) -> usize,
        texture: impl FnOnce(Object<'a>) -> usize,
    ) -> Result<Self, FileError> {
        let mut maps = Vec::new();
        for map in object.list("Maps")?.iter() {
            let map = map?;
            let usage = map.text("Usage")?.unwrap_or_default();
            maps.push((usage, map.object("Map")?.map(&mut material)));
        }
        Ok(Self {
            name: object.text("Name")?.unwrap_or_default(),
            maps,
            texture: object.object("Texture")?.map(texture),
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill, materials: &[Place], textures: &[Place]) {
        fill.text("Name", &self.name)
            .each("Maps", &self.maps, |fill, (usage, map)| {
                fill.text("Usage", usage)
                    .reference("Map", map.map(|map| materials[map]));
            })
            .reference("Texture", self.texture.map(|texture| textures[texture]))
            .extra("ExtendedData", &self.extra);
    }
}

impl Texture {
    pub(crate) fn read(object: &Object) -> Result<Self, FileError> {
        let mut images = Vec::new();
        for image in object.list("Images")?.iter() {
            let mut levels = Vec::new();
            for level in image?.list("MIPLevels")?.iter() {
                let level = level?;
                let pixels = level.list("PixelBytes")?;
                levels.push(Level {
                    stride: level.integer("Stride")?,
                    pixels: if pixels.is_empty() {
                        Vec::new()
                    } else {
                        pixels.bytes()?.to_vec()
                    },
                });
            }
            images.push(levels);
        }
        let layout = match object.object("Layout")? {
            Some(layout) => PixelLayout {
                bytes: layout.integer("BytesPerPixel")?,
                shifts: layout.integers("ShiftForComponent")?,
                bits: layout.integers("BitsForComponent")?,
            },
            None => PixelLayout::default(),
        };
        Ok(Self {
            file_name: object.text("FromFileName")?.unwrap_or_default(),
            kind: object.integer("TextureType")?,
            width: object.integer("Width")?,
            height: object.integer("Height")?,
            encoding: object.integer("Encoding")?,
            format: object.integer("SubFormat")?,
            layout,
            images,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill) {
        fill.text("FromFileName", &self.file_name)
            .integer("TextureType", self.kind)
            .integer("Width", self.width)
            .integer("Height", self.height)
            .integer("Encoding", self.encoding)
            .integer("SubFormat", self.format)
            .each("Images", &self.images, |fill, levels| {
                fill.each("MIPLevels", levels, |fill, level| {
                    fill.integer("Stride", level.stride)
                        .numbers("PixelBytes", &level.pixels);
                });
            })
            .extra("ExtendedData", &self.extra)
            .inside("Layout")
            .integer("BytesPerPixel", self.layout.bytes)
            .row("ShiftForComponent", &self.layout.shifts)
            .row("BitsForComponent", &self.layout.bits);
    }
}
