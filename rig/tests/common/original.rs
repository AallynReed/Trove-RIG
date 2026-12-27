//! Calls the original library, the DLL that `GRANNY_DLL` names.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::{env, mem, ptr};

use super::{Moment, Platform, TypeId, Types};

type Address = *const u8;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn VirtualProtect(at: *mut c_void, size: usize, kind: u32, before: *mut u32) -> i32;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
}

/// Where version 2.11.8.0 for x64 has its converter.
const CONVERT: usize = 0x2dba0;

/// Where it keeps the last two knots of a curve apart.
const LAST_KNOTS: usize = 0x1c09a;

pub struct Original(*mut c_void);

/// Numbers in the header of a file.
pub struct Tags {
    pub own: u32,
    pub extra: [u32; 4],
    pub strings: u32,
}

/// Type and object, as the original lays them out in memory.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub of: Address,
    pub object: Address,
}

macro_rules! call {
    ($dll:expr, $name:expr, ($($value:expr => $kind:ty),*) -> $back:ty) => {{
        let function: unsafe extern "system" fn($($kind),*) -> $back =
            unsafe { std::mem::transmute($dll.address($name)) };
        unsafe { function($($value),*) }
    }};
}
#[allow(unused_imports)]
pub(crate) use call;

impl Original {
    pub fn load() -> Self {
        let path = env::var("GRANNY_DLL").expect("GRANNY_DLL is not set");
        let path = CString::new(path).unwrap();
        let module = unsafe { LoadLibraryA(path.as_ptr()) };
        assert!(!module.is_null(), "{path:?} can't be loaded");
        Self(module)
    }

    pub fn address(&self, name: &str) -> *const c_void {
        let name = CString::new(name).unwrap();
        let address = unsafe { GetProcAddress(self.0, name.as_ptr()) };
        assert!(!address.is_null(), "no function {name:?}");
        address
    }

    /// For a curve that also goes on before its start, the original takes the wrong knots for the last two. One of them isn't
    /// set yet, so the result depends on what is left in memory. This makes it take the right ones.
    pub fn mend_last_knots(&self) {
        const MENDED: [u8; 33] = [
            0x42, 0x8d, 0x04, 0x3b, // lea eax, [rbx+r15]
            0x49, 0x8d, 0x04, 0x86, // lea rax, [r14+rax*4]
            0xf3, 0x0f, 0x10, 0x40, 0xfc, // movss xmm0, [rax-4]
            0x0f, 0x2e, 0x40, 0xf8, // ucomiss xmm0, [rax-8]
            0x75, 0x0e, // jne past the end
            0xf3, 0x0f, 0x58, 0x05, 0x2f, 0x2f, 0x07, 0x00, // addss xmm0, 1e-5
            0xf3, 0x0f, 0x11, 0x40, 0xfc, // movss [rax-4], xmm0
            0x90,
        ];
        let at = unsafe { self.0.byte_add(LAST_KNOTS) }.cast::<[u8; 33]>();
        let mut before = 0;
        let good = unsafe { VirtualProtect(at.cast(), MENDED.len(), 0x40, &mut before) };
        assert_ne!(good, 0);
        let old = unsafe { at.read_unaligned() };
        assert_eq!(
            old[18..26],
            [0xf3, 0x0f, 0x58, 0x05, 0x30, 0x2f, 0x07, 0x00]
        );
        unsafe { at.write_unaligned(MENDED) };
    }

    pub fn checksum_matches(&self, data: &[u8]) -> bool {
        call!(self, "GrannyFileCRCIsValidFromMemory", (data.len() as i32 => i32, data.as_ptr() => Address) -> bool)
    }

    pub fn read(&self, data: &[u8]) -> Option<Loaded<'_>> {
        let file = call!(self, "GrannyReadEntireFileFromMemory", (data.len() as i32 => i32, data.as_ptr() => Address) -> Address);
        (!file.is_null()).then_some(Loaded {
            original: self,
            file,
        })
    }

    /// `data` gets the padding the original asks for.
    pub fn unpack(
        &self,
        kind: u32,
        data: &[u8],
        size: usize,
        stops: [usize; 2],
    ) -> Option<Vec<u8>> {
        let mut packed = data.to_vec();
        packed.resize(data.len() + 16, 0);
        let mut out = vec![0u8; size + 64];
        let good = call!(self, "GrannyDecompressData", (
            kind => u32, false => bool, data.len() as i32 => i32, packed.as_mut_ptr() => *mut u8,
            stops[0] as i32 => i32, stops[1] as i32 => i32, size as i32 => i32, out.as_mut_ptr() => *mut u8
        ) -> bool);
        out.truncate(size);
        good.then_some(out)
    }

    /// The way the original loads kind 4: one stream, in pieces.
    pub fn unpack_stream(&self, kind: u32, data: &[u8], size: usize) -> Option<Vec<u8>> {
        let mut packed = data.to_vec();
        let mut out = vec![0u8; size + 64];
        let state = call!(self, "GrannyBeginFileDecompression", (
            kind => u32, false => bool, size as i32 => i32, out.as_mut_ptr() => *mut u8,
            0 => i32, ptr::null_mut() => *mut u8
        ) -> Address);
        assert!(!state.is_null());
        let mut good = true;
        for piece in packed.chunks_mut(0x2000) {
            good &= call!(self, "GrannyDecompressIncremental", (state => Address, piece.len() as i32 => i32, piece.as_mut_ptr() => *mut u8) -> bool);
        }
        good &= call!(self, "GrannyEndFileDecompression", (state => Address) -> bool);
        out.truncate(size);
        good.then_some(out)
    }

    /// The same file for another kind of machine, and with every section packed in one way if `kind` is given.
    pub fn convert(&self, data: &[u8], platform: Platform, kind: Option<u32>) -> Option<Vec<u8>> {
        let mut magic = [0u32; 8];
        assert!(
            call!(self, "GrannyGetMagicValueForPlatform", (platform.pointer_size as i32 * 8 => i32, !platform.big_endian => bool, magic.as_mut_ptr() => *mut u32) -> bool)
        );
        let reader = call!(self, "GrannyCreateMemoryFileReader", (data.len() as i32 => i32, data.as_ptr() => Address) -> Address);
        let writer = call!(self, "GrannyCreateMemoryFileWriter", (1 << 20 => i32) -> Address);
        let kinds = [kind.unwrap_or(0); 32];
        // Not exported. `GrannyRecompressFile` would do it too, but it crashes when called from here.
        let function: unsafe extern "system" fn(
            Address,
            Address,
            *const u32,
            bool,
            i32,
            i32,
            *const u32,
        ) -> bool = unsafe { mem::transmute(self.0.byte_add(CONVERT)) };
        let kinds = if kind.is_some() {
            kinds.as_ptr()
        } else {
            ptr::null()
        };
        let good = unsafe { function(reader, writer, magic.as_ptr(), false, 4, 32, kinds) };
        let converted = self.written(writer);
        good.then_some(converted)?
    }

    /// What the original put into a writer in memory.
    fn written(&self, writer: Address) -> Option<Vec<u8>> {
        let (mut buffer, mut size) = (ptr::null::<u8>(), 0i32);
        let stolen = call!(self, "GrannyStealMemoryWriterBuffer", (writer => Address, &mut buffer => *mut Address, &mut size => *mut i32) -> bool);
        if !stolen {
            return None;
        }
        let data = unsafe { std::slice::from_raw_parts(buffer, size as usize) }.to_vec();
        call!(self, "GrannyFreeMemoryWriterBuffer", (buffer => Address) -> ());
        Some(data)
    }

    /// Writes a file anew. Each section has a compression and an alignment.
    pub fn write_again(
        &self,
        loaded: &Loaded,
        tags: &Tags,
        sections: &[(u32, u32)],
        keep: bool,
        alignment: usize,
    ) -> Option<Vec<u8>> {
        let mut magic = [0u32; 8];
        call!(self, "GrannyGetMagicValueForPlatform", (64 => i32, true => bool, magic.as_mut_ptr() => *mut u32) -> bool);
        let Variant { of, object } = loaded.root();
        let tree = call!(self, "GrannyBeginFileDataTreeWriting", (of => Address, object => Address, 0 => i32, 0 => i32) -> Address);
        if keep {
            call!(self, "GrannyPreserveObjectFileSections", (tree => Address, loaded.file => Address) -> ());
        }
        let builder = call!(self, "GrannyBeginFileInMemory", (sections.len() as i32 => i32, tags.own => u32, magic.as_ptr() => *const u32, 4096 => i32) -> Address);
        for (i, &(compression, alignment)) in sections.iter().enumerate() {
            call!(self, "GrannySetFileSectionFormat", (builder => Address, i as i32 => i32, compression => u32, alignment as i32 => i32) -> ());
        }
        call!(self, "GrannySetFileDiskAlignment", (builder => Address, alignment as i32 => i32) -> ());
        for (i, &tag) in tags.extra.iter().enumerate() {
            call!(self, "GrannySetFileExtraTag", (builder => Address, i as i32 => i32, tag => u32) -> ());
        }
        call!(self, "GrannySetFileStringDatabaseCRC", (builder => Address, tags.strings => u32) -> ());
        let filled = call!(self, "GrannyWriteDataTreeToFileBuilder", (tree => Address, builder => Address) -> bool);
        call!(self, "GrannyEndFileDataTreeWriting", (tree => Address) -> ());
        let writer = call!(self, "GrannyCreateMemoryFileWriter", (1 << 20 => i32) -> Address);
        let good =
            call!(self, "GrannyEndFileToWriter", (builder => Address, writer => Address) -> bool);
        let data = self.written(writer);
        (filled && good).then_some(data)?
    }
}

/// Texts in a database
impl Original {
    /// Gives a file its texts back.
    pub fn fill_texts(&self, file: &Loaded, database: &Loaded) -> bool {
        let strings = call!(self, "GrannyGetStringDatabase", (database.file => Address) -> Address);
        call!(self, "GrannyRemapFileStrings", (file.file => Address, strings => Address) -> bool)
    }
}

/// Types
impl Original {
    /// The names under which types are exported.
    pub fn type_names(&self) -> Vec<String> {
        let word = |at: usize| {
            u32::from_le_bytes(unsafe { bytes(self.base(at), 4) }.try_into().unwrap()) as usize
        };
        let exports = word(word(0x3c) + 0x88);
        let names = (0..word(exports + 24)).map(|i| word(word(exports + 32) + i * 4));
        let names =
            names.map(|at| String::from_utf8(unsafe { text(self.base(at)) }.to_vec()).unwrap());
        let is_type = |name: &String| {
            let function = ["GrannyGet", "GrannySet", "GrannyFree"]
                .iter()
                .any(|start| name.starts_with(start));
            name.ends_with("Type") && !function
        };
        names.filter(is_type).collect()
    }

    fn base(&self, at: usize) -> Address {
        self.0.cast_const().cast::<u8>().wrapping_add(at)
    }

    pub fn exported_type(&self, name: &str) -> Address {
        unsafe { pointer(self.address(name).cast()) }
    }

    /// Writes all types the way the original has them in memory. They are never freed.
    pub fn copy_types(&self, types: &Types) -> HashMap<TypeId, Address> {
        let copies: HashMap<_, _> = types
            .ids()
            .map(|id| {
                let size = (types.members(id).len() + 1) * 44;
                (id, Vec::leak(vec![0u8; size]).as_mut_ptr())
            })
            .collect();
        for (&id, &start) in &copies {
            for (i, member) in types.members(id).iter().enumerate() {
                let name = member.name.as_ref().map_or(ptr::null(), |name| {
                    CString::new(name.as_str()).unwrap().into_raw()
                });
                let of = member.of.map_or(ptr::null_mut(), |of| copies[&of]);
                let mut entry = member.kind.code().to_le_bytes().to_vec();
                entry.extend((name as usize).to_le_bytes());
                entry.extend((of as usize).to_le_bytes());
                entry.extend(member.width.to_le_bytes());
                entry.extend(member.extra.iter().flat_map(|word| word.to_le_bytes()));
                unsafe { ptr::copy_nonoverlapping(entry.as_ptr(), start.add(i * 44), entry.len()) };
            }
        }
        copies
            .into_iter()
            .map(|(id, at)| (id, at.cast_const()))
            .collect()
    }

    pub fn same_types(&self, a: Address, b: Address, names: bool) -> bool {
        match names {
            true => {
                call!(self, "GrannyDataTypesAreEqualWithNames", (a => Address, b => Address) -> bool)
            }
            false => call!(self, "GrannyDataTypesAreEqual", (a => Address, b => Address) -> bool),
        }
    }

    pub fn begins_with(&self, whole: Address, start: Address, partly: bool) -> Option<usize> {
        let end = call!(self, "GrannyDataTypeBeginsWith", (whole => Address, start => Address, partly => bool) -> Address);
        (!end.is_null()).then(|| (end as usize - whole as usize) / 44)
    }

    /// The converted tree has to be freed by its object.
    pub fn convert_tree(&self, root: Variant, target: Address) -> Variant {
        self.convert_tree_replacing(root, target, ptr::null())
    }

    pub fn convert_tree_replacing(
        &self,
        root: Variant,
        target: Address,
        replace: Address,
    ) -> Variant {
        let object = call!(self, "GrannyConvertTree", (
            root.of => Address, root.object => Address, target => Address, replace => Address, ptr::null_mut() => *mut u64
        ) -> Address);
        assert!(!object.is_null());
        Variant { of: target, object }
    }

    pub fn free(&self, at: Address) {
        call!(self, "GrannyFreeBuilderResult", (at => Address) -> ())
    }

    pub fn convert_struct(
        &self,
        types: &Types,
        source: TypeId,
        target: TypeId,
        data: &[u8],
    ) -> Vec<u8> {
        let copies = self.copy_types(types);
        let mut out = vec![0xee; types.size(target, 8)];
        call!(self, "GrannyConvertSingleObject", (
            copies[&source] => Address, data.as_ptr() => Address, copies[&target] => Address, out.as_mut_ptr() => *mut u8, ptr::null() => Address
        ) -> ());
        out
    }

    pub fn convert_struct_with(
        &self,
        types: &Types,
        source: TypeId,
        target: TypeId,
        data: &[u8],
        handler: Option<Address>,
    ) -> Vec<u8> {
        let copies = self.copy_types(types);
        let mut out = vec![0xee; types.size(target, 8)];
        call!(self, "GrannyConvertSingleObject", (
            copies[&source] => Address, data.as_ptr() => Address, copies[&target] => Address, out.as_mut_ptr() => *mut u8, handler.unwrap_or(ptr::null()) => Address
        ) -> ());
        out
    }

    pub fn merge_struct(
        &self,
        types: &Types,
        source: TypeId,
        target: TypeId,
        data: &[u8],
        onto: &[u8],
        handler: Option<Address>,
    ) -> Vec<u8> {
        let copies = self.copy_types(types);
        let mut out = onto.to_vec();
        call!(self, "GrannyMergeSingleObject", (
            copies[&source] => Address, data.as_ptr() => Address, copies[&target] => Address, out.as_mut_ptr() => *mut u8, handler.unwrap_or(ptr::null()) => Address
        ) -> ());
        out
    }

    fn numbered_entries(&self) -> Vec<(u32, String, Address)> {
        let list = unsafe { pointer(self.address("GrannyDefinedTypes").cast()) };
        let count = call!(self, "GrannyGetDefinedTypeCount", () -> i32) as usize;
        (0..count)
            .map(|i| {
                let entry = list.wrapping_add(i * 20);
                let number = u32::from_le_bytes(unsafe { bytes(entry, 4) }.try_into().unwrap());
                let name = unsafe { text(pointer(entry.wrapping_add(4))) };
                (number, String::from_utf8(name.to_vec()).unwrap(), unsafe {
                    pointer(entry.wrapping_add(12))
                })
            })
            .collect()
    }

    pub fn numbered_types(&self) -> Vec<(u32, String)> {
        self.numbered_entries()
            .into_iter()
            .map(|(number, name, _)| (number, name))
            .collect()
    }

    pub fn numbered_type(&self, number: u32) -> Address {
        self.numbered_entries()
            .into_iter()
            .find(|entry| entry.0 == number)
            .unwrap()
            .2
    }

    pub fn empty(&self, of: Address, size: usize) -> Vec<u8> {
        let mut out = vec![0xee; size];
        let len = call!(self, "GrannyMakeEmptyDataTypeObject", (of => Address, out.as_mut_ptr() => *mut u8) -> u64);
        assert_eq!(len as usize, size);
        out
    }

    pub fn reverse(&self, of: Address, count: i32, data: &[u8]) -> Vec<u8> {
        let mut out = data.to_vec();
        call!(self, "GrannyReverseTypeArray", (of => Address, count => i32, out.as_mut_ptr() => *mut u8) -> ());
        out
    }

    /// How far into a struct the member is.
    pub fn find(&self, of: Address, name: &str) -> Option<usize> {
        let name = CString::new(name).unwrap();
        let base = 0x1000 as Address;
        let mut found = Variant {
            of: ptr::null(),
            object: ptr::null(),
        };
        call!(self, "GrannyFindMatchingMember", (of => Address, base => Address, name.as_ptr() => *const c_char, &mut found => *mut Variant) -> bool)
            .then(|| found.object as usize - base as usize)
    }

    /// Changes the type as well.
    pub fn remove(&self, of: Address, data: &[u8], name: &str) -> Option<Vec<u8>> {
        let name = CString::new(name).unwrap();
        // It moves too many bytes, so it needs room after the end.
        let mut out = data.to_vec();
        out.resize(data.len() * 2, 0);
        call!(self, "GrannyRemoveMember", (of => Address, out.as_mut_ptr() => *mut u8, name.as_ptr() => *const c_char) -> bool)
            .then_some(out)
    }

    /// The object of the test that builds one.
    pub fn build_object(&self) -> Variant {
        let float = self.exported_type("GrannyReal32Type");
        let numbers: Address = Vec::leak((1..=12u8).collect()).as_ptr();
        let strings = call!(self, "GrannyNewStringTable", () -> Address);
        let builder = call!(self, "GrannyBeginVariant", (strings => Address) -> Address);
        call!(self, "GrannyAddIntegerMember", (builder => Address, c"Whole".as_ptr() => *const c_char, -5 => i32) -> ());
        call!(self, "GrannyAddUnsignedIntegerMember", (builder => Address, c"Word".as_ptr() => *const c_char, 0xffff_fff0 => u32) -> ());
        call!(self, "GrannyAddScalarMember", (builder => Address, c"Part".as_ptr() => *const c_char, 1.25 => f32) -> ());
        let (many, parts) = ([1i32, -2, 3], [0.5f32, -0.5]);
        call!(self, "GrannyAddIntegerArrayMember", (builder => Address, c"Many".as_ptr() => *const c_char, 3 => i32, many.as_ptr() => *const i32) -> ());
        call!(self, "GrannyAddScalarArrayMember", (builder => Address, c"Parts".as_ptr() => *const c_char, 2 => i32, parts.as_ptr() => *const f32) -> ());
        call!(self, "GrannyAddStringMember", (builder => Address, c"Text".as_ptr() => *const c_char, c"some text".as_ptr() => *const c_char) -> ());
        call!(self, "GrannyAddReferenceMember", (builder => Address, c"One".as_ptr() => *const c_char, float => Address, numbers => Address) -> ());
        call!(self, "GrannyAddDynamicArrayMember", (builder => Address, c"List".as_ptr() => *const c_char, 3 => i32, float => Address, numbers => Address) -> ());
        let mut made = Variant {
            of: ptr::null(),
            object: ptr::null(),
        };
        let sizes = [
            call!(self, "GrannyGetResultingVariantTypeSize", (builder => Address) -> i32),
            call!(self, "GrannyGetResultingVariantObjectSize", (builder => Address) -> i32),
        ];
        assert_eq!(sizes, [9 * 44, 4 + 4 + 4 + 12 + 8 + 8 + 8 + 12]);
        call!(self, "GrannyEndVariant", (builder => Address, &mut made.of => *mut Address, &mut made.object => *mut Address) -> Address);
        made
    }

    /// Builds a `Curve2` of the type.
    pub fn build_curve(
        &self,
        of: Address,
        degree: usize,
        dimension: usize,
        count: usize,
        knots: &[f32],
        controls: &[f32],
    ) -> Address {
        let builder = call!(self, "GrannyBeginCurve", (of => Address, degree as i32 => i32, dimension as i32 => i32, count as i32 => i32) -> Address);
        if !knots.is_empty() {
            call!(self, "GrannyPushCurveKnotArray", (builder => Address, knots.as_ptr() => *const f32) -> ());
        }
        if !controls.is_empty() {
            call!(self, "GrannyPushCurveControlArray", (builder => Address, controls.as_ptr() => *const f32) -> ());
        }
        call!(self, "GrannyEndCurve", (builder => Address) -> Address)
    }

    /// The same curve with plain numbers.
    pub fn plain_curve(&self, curve: Address, identity: &[f32]) -> Address {
        call!(self, "GrannyCurveConvertToDaK32fC32f", (curve => Address, identity.as_ptr() => *const f32) -> Address)
    }

    pub fn free_curve(&self, curve: Address) {
        call!(self, "GrannyFreeCurve", (curve => Address) -> ())
    }

    pub fn remap_curve(&self, curve: Address, from: &[i32], scales: &[f32], offsets: &[f32]) {
        call!(self, "GrannyCurveScaleOffsetSwizzle", (curve => Address, from.len() as i32 => i32, scales.as_ptr() => *const f32, offsets.as_ptr() => *const f32, from.as_ptr() => *const i32) -> ())
    }

    pub fn curve(&self, at: Address) -> OriginalCurve<'_> {
        OriginalCurve { original: self, at }
    }

    pub fn frame(&self, time: f32, duration: f32, step: f32) -> usize {
        let mut context = [0u32; 5];
        call!(self, "GrannySetContextFrameIndex", (context.as_mut_ptr() => *mut u32, time => f32, duration => f32, step => f32) -> ());
        context[4] as usize
    }

    /// Position, orientation, and scale and shear of a transform track.
    pub fn sample_track(&self, track: Address, at: &Moment) -> Vec<f32> {
        let context = [
            at.time.to_bits(),
            at.duration.to_bits(),
            at.loops_before.into(),
            at.loops_after.into(),
            at.frame as u32,
        ];
        let curves = [28, 12, 44].map(|offset| self.curve(track.wrapping_add(offset)));
        // For each curve: nothing, a constant kept elsewhere, keyframes, or anything else.
        let flags = curves.iter().rev().fold(0, |flags, curve| {
            let [identity, _, keyframed] = curve.sorts();
            flags << 2
                | if identity {
                    0
                } else if keyframed {
                    2
                } else {
                    3
                }
        });
        let mut bound = [0u8; 128];
        bound[3] = flags;
        let mut out = [0.0f32; 17];
        call!(self, "GrannySampleTrackUUULocal", (context.as_ptr() => *const u32, track => Address, bound.as_ptr() => Address, out.as_mut_ptr() => *mut f32) -> ());
        out[1..].to_vec()
    }

    pub fn sample_bspline(
        &self,
        degree: usize,
        normalize: bool,
        knots: &[f32],
        controls: &[f32],
        t: f32,
        out: &mut [f32],
    ) {
        let (knot, control) = (
            knots[degree..].as_ptr(),
            controls[degree * out.len()..].as_ptr(),
        );
        call!(self, "GrannySampleBSpline", (degree as i32 => i32, out.len() as i32 => i32, normalize => bool, knot => *const f32, control => *const f32, t => f32, out.as_mut_ptr() => *mut f32) -> ())
    }

    pub fn type_size(&self, of: Address) -> usize {
        call!(self, "GrannyGetTotalObjectSize", (of => Address) -> i32) as usize
    }

    pub fn type_units(&self, of: Address) -> u32 {
        call!(self, "GrannyGetObjectMarshalling", (of => Address) -> u32)
    }

    pub fn is_mixed(&self, units: u32) -> bool {
        call!(self, "GrannyIsMixedMarshalling", (units => u32) -> bool)
    }

    pub fn type_has_pointers(&self, of: Address) -> bool {
        call!(self, "GrannyTypeHasPointers", (of => Address) -> bool)
    }

    /// Size of one, size of all, how many, units, and whether it has pointers.
    pub fn member(&self, member: Address) -> (usize, usize, usize, u32, bool) {
        (
            call!(self, "GrannyGetMemberUnitSize", (member => Address) -> i32) as usize,
            call!(self, "GrannyGetMemberTypeSize", (member => Address) -> i32) as usize,
            call!(self, "GrannyGetMemberArrayWidth", (member => Address) -> i32) as usize,
            call!(self, "GrannyGetMemberMarshalling", (member => Address) -> u32),
            call!(self, "GrannyMemberHasPointers", (member => Address) -> bool),
        )
    }
}

pub struct Loaded<'a> {
    original: &'a Original,
    file: Address,
}

impl Loaded<'_> {
    pub fn root(&self) -> Variant {
        let mut root = Variant {
            of: ptr::null(),
            object: ptr::null(),
        };
        call!(self.original, "GrannyGetDataTreeFromFile", (self.file => Address, &mut root => *mut Variant) -> ());
        root
    }

    pub fn file(&self) -> Address {
        self.file
    }

    pub fn type_tag(&self) -> u32 {
        call!(self.original, "GrannyGetFileTypeTag", (self.file => Address) -> u32)
    }
}

impl Drop for Loaded<'_> {
    fn drop(&mut self) {
        call!(self.original, "GrannyFreeFile", (self.file => Address) -> ());
    }
}

/// # Safety
/// `at` must lead to `len` bytes in the original's memory.
pub unsafe fn bytes<'a>(at: Address, len: usize) -> &'a [u8] {
    unsafe { std::slice::from_raw_parts(at, len) }
}

/// # Safety
/// `at` must lead to a pointer in the original's memory.
pub unsafe fn pointer(at: Address) -> Address {
    unsafe { at.cast::<Address>().read_unaligned() }
}

/// # Safety
/// `at` must lead to a text in the original's memory.
pub unsafe fn text<'a>(at: Address) -> &'a [u8] {
    unsafe { CStr::from_ptr(at.cast()) }.to_bytes()
}

/// A curve in the original's memory.
pub struct OriginalCurve<'a> {
    original: &'a Original,
    at: Address,
}

impl OriginalCurve<'_> {
    pub fn counts(&self) -> [i32; 2] {
        let dll = self.original;
        [
            call!(dll, "GrannyCurveGetKnotCount", (self.at => Address) -> i32),
            call!(dll, "GrannyCurveGetDegree", (self.at => Address) -> i32),
        ]
    }

    /// 0 for identities.
    pub fn dimension(&self) -> i32 {
        call!(self.original, "GrannyCurveGetDimension", (self.at => Address) -> i32)
    }

    /// Whether it is an identity, a constant or has keyframes.
    pub fn sorts(&self) -> [bool; 3] {
        let dll = self.original;
        [
            call!(dll, "GrannyCurveIsIdentity", (self.at => Address) -> bool),
            call!(dll, "GrannyCurveIsConstantNotIdentity", (self.at => Address) -> bool),
            call!(dll, "GrannyCurveIsKeyframed", (self.at => Address) -> bool),
        ]
    }

    pub fn find_close_knot(&self, time: f32, start: i32) -> i32 {
        call!(self.original, "GrannyCurveFindCloseKnot", (self.at => Address, time => f32, start => i32) -> i32)
    }

    pub fn find_knot(&self, time: f32) -> i32 {
        call!(self.original, "GrannyCurveFindKnot", (self.at => Address, time => f32) -> i32)
    }

    pub fn values(&self, count: usize, identity: &[f32]) -> (Vec<f32>, Vec<f32>) {
        // Writes the value of an identity even when asked for none.
        let mut knots = vec![0.0f32; count.max(1)];
        let mut controls = vec![0.0f32; count.max(1) * identity.len()];
        call!(self.original, "GrannyCurveExtractKnotValues", (
            self.at => Address, 0 => i32, count as i32 => i32, knots.as_mut_ptr() => *mut f32, controls.as_mut_ptr() => *mut f32, identity.as_ptr() => *const f32
        ) -> ());
        knots.truncate(count);
        controls.truncate(count * identity.len());
        (knots, controls)
    }

    pub fn sample(&self, time: f32, duration: f32, loops: [bool; 2], identity: &[f32]) -> Vec<f32> {
        let size = identity.len();
        let mut out = vec![0.0f32; size];
        call!(self.original, "GrannyEvaluateCurveAtT", (
            size as i32 => i32, size == 4 => bool, loops[0] => bool, self.at => Address, loops[1] => bool, duration => f32, time => f32, out.as_mut_ptr() => *mut f32, identity.as_ptr() => *const f32
        ) -> ());
        out
    }
}
