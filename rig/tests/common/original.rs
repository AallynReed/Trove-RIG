//! Calls the original library, the DLL that `GRANNY_DLL` names.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::{env, mem, ptr};

use super::{Platform, TypeId, Types};

type Address = *const u8;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
}

/// Where version 2.11.8.0 for x64 has its converter.
const CONVERT: usize = 0x2dba0;

pub struct Original(*mut c_void);

/// Type and object, as the original lays them out in memory.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub of: Address,
    pub object: Address,
}

macro_rules! call {
    ($dll:expr, $name:literal, ($($value:expr => $kind:ty),*) -> $back:ty) => {{
        let function: unsafe extern "system" fn($($kind),*) -> $back =
            unsafe { mem::transmute($dll.address($name)) };
        unsafe { function($($value),*) }
    }};
}

impl Original {
    pub fn load() -> Self {
        let path = env::var("GRANNY_DLL").expect("GRANNY_DLL is not set");
        let path = CString::new(path).unwrap();
        let module = unsafe { LoadLibraryA(path.as_ptr()) };
        assert!(!module.is_null(), "{path:?} can't be loaded");
        Self(module)
    }

    fn address(&self, name: &str) -> *const c_void {
        let name = CString::new(name).unwrap();
        let address = unsafe { GetProcAddress(self.0, name.as_ptr()) };
        assert!(!address.is_null(), "no function {name:?}");
        address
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
        let (mut buffer, mut size) = (ptr::null::<u8>(), 0i32);
        let stolen = call!(self, "GrannyStealMemoryWriterBuffer", (writer => Address, &mut buffer => *mut Address, &mut size => *mut i32) -> bool);
        let converted = (good && stolen)
            .then(|| unsafe { std::slice::from_raw_parts(buffer, size as usize) }.to_vec());
        if stolen {
            call!(self, "GrannyFreeMemoryWriterBuffer", (buffer => Address) -> ());
        }
        converted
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
        let object = call!(self, "GrannyConvertTree", (
            root.of => Address, root.object => Address, target => Address, ptr::null() => Address, ptr::null_mut() => *mut u64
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
