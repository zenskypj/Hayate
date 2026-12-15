//! Fonts are registered in an immutable, document-owned fontconfig config.
//! They never enter the process-global font set. Pango shapers retain this
//! object until they stop using it, including the temporary font files.
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_long, c_ulong, c_void},
    io::Write,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

pub(crate) const FONT_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const DOCUMENT_FONT_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct FontFace {
    pub family: String,
    pub weight: (f64, f64),
    pub italic: bool,
    pub ranges: Vec<(u32, u32)>,
}

#[cfg_attr(
    not(windows),
    link(name = "libfreetype.so.6", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libfreetype-6", kind = "raw-dylib"))]
unsafe extern "C" {
    fn FT_Init_FreeType(library: *mut *mut c_void) -> c_int;
    fn FT_Done_FreeType(library: *mut c_void) -> c_int;
    fn FT_New_Memory_Face(
        library: *mut c_void,
        bytes: *const u8,
        size: c_long,
        index: c_long,
        face: *mut *mut c_void,
    ) -> c_int;
    fn FT_Load_Sfnt_Table(
        face: *mut c_void,
        tag: c_ulong,
        offset: c_long,
        buffer: *mut u8,
        length: *mut c_ulong,
    ) -> c_int;
}

// Fontconfig can read compressed fonts even when HarfBuzz cannot shape
// their glyphs. Give both consumers the same standalone sfnt stream.
fn unpack_web_font(data: &[u8]) -> Option<Vec<u8>> {
    let mut library = std::ptr::null_mut();
    // SAFETY: data stays alive until the private library (including its
    // face) is destroyed. Tag zero reads the entire decoded font, first
    // querying its size and then copying at most that many bytes.
    unsafe {
        if FT_Init_FreeType(&mut library) != 0 {
            return None;
        }
        let result = (|| {
            let mut face = std::ptr::null_mut();
            if FT_New_Memory_Face(
                library,
                data.as_ptr(),
                data.len().try_into().ok()?,
                0,
                &mut face,
            ) != 0
            {
                return None;
            }
            let mut size = 0;
            if FT_Load_Sfnt_Table(face, 0, 0, std::ptr::null_mut(), &mut size) != 0
                || !(12..=FONT_LIMIT as c_ulong).contains(&size)
            {
                return None;
            }
            let mut bytes = vec![0; size as usize];
            if FT_Load_Sfnt_Table(face, 0, 0, bytes.as_mut_ptr(), &mut size) != 0
                || size as usize != bytes.len()
                || !matches!(&bytes[..4], b"OTTO" | b"\x00\x01\x00\x00")
                || !supported_data(&bytes)
            {
                return None;
            }
            Some(bytes)
        })();
        FT_Done_FreeType(library);
        result
    }
}

pub(crate) struct FontFile {
    pub face: FontFace,
    file: tempfile::NamedTempFile,
    pub bytes: usize,
}
impl FontFile {
    pub(crate) fn new(face: FontFace, data: &[u8]) -> Option<Arc<Self>> {
        if !supported_data(data) {
            return None;
        }
        let decoded;
        let data = if matches!(&data[..4], b"wOFF" | b"wOF2") {
            decoded = unpack_web_font(data)?;
            decoded.as_slice()
        } else {
            data
        };
        let suffix = match &data[..4] {
            b"OTTO" => ".otf",
            _ => ".ttf",
        };
        let mut file = tempfile::Builder::new()
            .prefix("hayate-webfont-")
            .suffix(suffix)
            .tempfile()
            .ok()?;
        file.write_all(data).ok()?;
        file.flush().ok()?;
        let path = CString::new(file.path().to_string_lossy().as_bytes()).ok()?;
        let mut count = 0;
        let pattern =
            unsafe { FcFreeTypeQuery(path.as_ptr(), 0, std::ptr::null_mut(), &mut count) };
        if pattern.is_null() {
            return None;
        }
        unsafe {
            FcPatternDestroy(pattern);
        }
        Some(Arc::new(Self {
            face,
            file,
            bytes: data.len(),
        }))
    }
}

/// Reject malformed headers and compressed expansion bombs before FreeType.
pub(super) fn supported_data(data: &[u8]) -> bool {
    if data.len() < 12 || data.len() > FONT_LIMIT {
        return false;
    }
    let u16_at = |offset| u16::from_be_bytes([data[offset], data[offset + 1]]) as usize;
    let u32_at = |offset| u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
    match &data[..4] {
        b"wOFF" | b"wOF2" => {
            data.len() >= 48
                && u32_at(8) == data.len()
                && u16_at(12) > 0
                && u16_at(12) <= 256
                && u32_at(16) <= FONT_LIMIT
        }
        b"OTTO" | b"\x00\x01\x00\x00" => {
            let count = u16_at(4);
            count > 0
                && count <= 256
                && data.len() >= 12 + count * 16
                && (0..count).all(|index| {
                    let table = 12 + index * 16;
                    u32_at(table + 8)
                        .checked_add(u32_at(table + 12))
                        .is_some_and(|end| end <= data.len())
                })
        }
        _ => false,
    }
}

#[repr(C)]
struct FontSet {
    count: c_int,
    capacity: c_int,
    fonts: *mut *mut c_void,
}

#[cfg_attr(
    not(windows),
    link(name = "libfontconfig.so.1", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libfontconfig-1", kind = "raw-dylib"))]
unsafe extern "C" {
    fn FcInitLoadConfigAndFonts() -> *mut c_void;
    fn FcFreeTypeQuery(
        file: *const c_char,
        index: c_int,
        blanks: *mut c_void,
        count: *mut c_int,
    ) -> *mut c_void;
    fn FcPatternDestroy(pattern: *mut c_void);
    fn FcConfigDestroy(config: *mut c_void);
    fn FcConfigAppFontAddFile(config: *const c_void, file: *const c_char) -> c_int;
    fn FcConfigGetCurrent() -> *mut c_void;
    fn FcConfigGetFonts(config: *mut c_void, set: c_int) -> *mut FontSet;
    fn FcPatternGetString(
        pattern: *mut c_void,
        object: *const c_char,
        index: c_int,
        value: *mut *mut c_char,
    ) -> c_int;
    fn FcPatternDel(pattern: *mut c_void, object: *const c_char) -> c_int;
    fn FcPatternAddString(
        pattern: *mut c_void,
        object: *const c_char,
        value: *const c_char,
    ) -> c_int;
    fn FcPatternAddInteger(pattern: *mut c_void, object: *const c_char, value: c_int) -> c_int;
    fn FcWeightFromOpenTypeDouble(weight: f64) -> f64;
    fn FcPatternAddDouble(pattern: *mut c_void, object: *const c_char, value: f64) -> c_int;
    fn FcRangeCreateDouble(begin: f64, end: f64) -> *mut c_void;
    fn FcRangeDestroy(range: *mut c_void);
    fn FcPatternAddRange(
        pattern: *mut c_void,
        object: *const c_char,
        range: *const c_void,
    ) -> c_int;
    fn FcPatternGetCharSet(
        pattern: *mut c_void,
        object: *const c_char,
        index: c_int,
        value: *mut *mut c_void,
    ) -> c_int;
    fn FcPatternAddCharSet(
        pattern: *mut c_void,
        object: *const c_char,
        value: *const c_void,
    ) -> c_int;
    fn FcCharSetCreate() -> *mut c_void;
    fn FcCharSetDestroy(value: *mut c_void);
    fn FcCharSetAddChar(value: *mut c_void, character: u32) -> c_int;
    fn FcCharSetFirstPage(value: *const c_void, map: *mut u32, next: *mut u32) -> u32;
    fn FcCharSetNextPage(value: *const c_void, map: *mut u32, next: *mut u32) -> u32;
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static CONTEXTS: OnceLock<Mutex<HashMap<u64, Weak<WebFonts>>>> = OnceLock::new();

pub(crate) struct WebFonts {
    pub id: u64,
    config: *mut c_void,
    aliases: HashMap<String, String>,
    _files: Vec<Arc<FontFile>>,
}
// The config is private while built, then immutable. Fontconfig supports
// concurrent reads and takes its own reference when a Pango map uses it.
unsafe impl Send for WebFonts {}
unsafe impl Sync for WebFonts {}

impl WebFonts {
    pub(crate) fn new(files: Vec<Arc<FontFile>>) -> Option<Arc<Self>> {
        super::initialize();
        let config = unsafe { FcInitLoadConfigAndFonts() };
        if config.is_null() {
            return None;
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mut result = Self {
            id,
            config,
            aliases: HashMap::new(),
            _files: files,
        };
        for name in super::BUNDLED {
            if let Some(path) = super::bundled_font(name)
                && let Ok(path) = CString::new(path.to_string_lossy().as_bytes())
            {
                unsafe {
                    FcConfigAppFontAddFile(config, path.as_ptr());
                }
            }
        }
        for file in &result._files {
            let Ok(path) = CString::new(file.file.path().to_string_lossy().as_bytes()) else {
                continue;
            };
            if unsafe { FcConfigAppFontAddFile(config, path.as_ptr()) } == 0 {
                continue;
            }
            let key = file.face.family.to_ascii_lowercase();
            let alias = result
                .aliases
                .entry(key)
                .or_insert_with(|| format!("HayateWebFont-{id}-{}", file.face.family))
                .clone();
            let Ok(alias) = CString::new(alias) else {
                continue;
            };
            unsafe {
                let fonts = FcConfigGetFonts(config, 1); // FcSetApplication
                if fonts.is_null() {
                    continue;
                }
                for index in 0..(*fonts).count.max(0) as usize {
                    let pattern = *(*fonts).fonts.add(index);
                    let mut source = std::ptr::null_mut();
                    if FcPatternGetString(pattern, c"file".as_ptr(), 0, &mut source) != 0
                        || source.is_null()
                        || CStr::from_ptr(source) != path.as_c_str()
                    {
                        continue;
                    }
                    FcPatternDel(pattern, c"family".as_ptr());
                    FcPatternDel(pattern, c"familylang".as_ptr());
                    FcPatternAddString(pattern, c"family".as_ptr(), alias.as_ptr());
                    let (first, last) = file.face.weight;
                    let minimum = FcWeightFromOpenTypeDouble(first);
                    if first == last {
                        FcPatternDel(pattern, c"weight".as_ptr());
                        FcPatternAddDouble(pattern, c"weight".as_ptr(), minimum);
                    } else {
                        let maximum = FcWeightFromOpenTypeDouble(last);
                        let range = FcRangeCreateDouble(minimum, maximum);
                        if !range.is_null() {
                            FcPatternDel(pattern, c"weight".as_ptr());
                            FcPatternAddRange(pattern, c"weight".as_ptr(), range);
                            FcRangeDestroy(range);
                        }
                    }
                    FcPatternDel(pattern, c"slant".as_ptr());
                    FcPatternAddInteger(
                        pattern,
                        c"slant".as_ptr(),
                        if file.face.italic { 100 } else { 0 },
                    );
                    restrict_charset(pattern, &file.face.ranges);
                }
            }
        }
        if result.aliases.is_empty() {
            return None;
        }
        let result = Arc::new(result);
        CONTEXTS
            .get_or_init(Default::default)
            .lock()
            .ok()?
            .insert(id, Arc::downgrade(&result));
        Some(result)
    }
    pub(crate) fn lookup(id: u64) -> Option<Arc<Self>> {
        CONTEXTS
            .get_or_init(Default::default)
            .lock()
            .ok()?
            .get(&id)?
            .upgrade()
    }
    pub(crate) fn config(&self) -> *mut c_void {
        self.config
    }
    pub(crate) fn family(&self, family: &str) -> Option<&str> {
        self.aliases
            .get(&family.trim().trim_matches(['\'', '"']).to_ascii_lowercase())
            .map(String::as_str)
    }
}

impl Drop for WebFonts {
    fn drop(&mut self) {
        if let Some(contexts) = CONTEXTS.get()
            && let Ok(mut contexts) = contexts.lock()
        {
            contexts.remove(&self.id);
        }
        unsafe {
            FcConfigDestroy(self.config);
        }
    }
}

unsafe fn restrict_charset(pattern: *mut c_void, ranges: &[(u32, u32)]) {
    if ranges.is_empty() {
        return;
    }
    unsafe {
        let mut source = std::ptr::null_mut();
        if FcPatternGetCharSet(pattern, c"charset".as_ptr(), 0, &mut source) != 0
            || source.is_null()
        {
            return;
        }
        let selected = FcCharSetCreate();
        if selected.is_null() {
            return;
        }
        let mut map = [0u32; 8];
        let mut next = 0;
        let mut page = FcCharSetFirstPage(source, map.as_mut_ptr(), &mut next);
        while page != u32::MAX {
            for (index, mask) in map.iter().enumerate() {
                for bit in 0..32 {
                    let character = page + (index * 32 + bit) as u32;
                    if mask & (1u32 << bit) != 0
                        && ranges
                            .iter()
                            .any(|(first, last)| (*first..=*last).contains(&character))
                    {
                        FcCharSetAddChar(selected, character);
                    }
                }
            }
            page = FcCharSetNextPage(source, map.as_mut_ptr(), &mut next);
        }
        FcPatternDel(pattern, c"charset".as_ptr());
        FcPatternAddCharSet(pattern, c"charset".as_ptr(), selected);
        FcCharSetDestroy(selected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_and_oversized_fonts_never_reach_the_native_parser() {
        assert!(!supported_data(b"not a font"));
        let mut woff = vec![0; 48];
        woff[..4].copy_from_slice(b"wOF2");
        woff[8..12].copy_from_slice(&48u32.to_be_bytes());
        woff[12..14].copy_from_slice(&1u16.to_be_bytes());
        woff[16..20].copy_from_slice(&((FONT_LIMIT as u32) + 1).to_be_bytes());
        assert!(!supported_data(&woff));
    }
    #[test]
    fn compressed_icon_font_is_registered_as_sfnt() {
        // Synthetic two-glyph font with a triangle at U+EB4D.
        let data = data_url::DataUrl::process("data:font/woff2;base64,d09GMgABAAAAAAEwAAoAAAAAAogAAADoAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAABmAANAoYNgE2AiQDBgsGAAQgBXIHLxvqAQAuDsxTnw41FoajuJE1vgs1xPPPH+q57/10bSqFgh1LK7IWiMRa88nlqNuOoRiqIT9FMZSHMQ7j4WryeEEmFU5+HTXp5PhCqQQALUzjgDgJgjTACHMbwyF4BCkaL6iruh6yiUG0A66Fv+SwuikoNA604MAwxTCEv4tF1XUwFwAFBoLGEmAA0uvvr/4H8kAQ5pZ7n/5Xur/hyy7PODWrT7QCoaeLqAfurGYCAMh0kaC0gAIAwHAlIDYRUJZtahmr4tBBb2XL0WYq6Iyi8DjqE3bA9Sw3WgqFBDagT0IbwhWplXMbLQoAAA==")
            .unwrap().decode_to_vec().unwrap().0;
        let face = FontFace {
            family: "Triangle".into(),
            weight: (400.0, 400.0),
            italic: false,
            ranges: vec![],
        };
        let file = FontFile::new(face, &data).unwrap();
        let sfnt = std::fs::read(file.file.path()).unwrap();
        assert_eq!(&sfnt[..4], b"\x00\x01\x00\x00");
        assert_eq!(file.bytes, sfnt.len());
        assert!(file.bytes > data.len());
    }

    #[test]
    fn font_contexts_are_isolated_and_expire_with_the_document() {
        let path = super::super::bundled_font("NotoSansJP-Regular.otf").unwrap();
        let data = std::fs::read(path).unwrap();
        let face = FontFace {
            family: "Website Face".into(),
            weight: (400.0, 400.0),
            italic: false,
            ranges: vec![(0x20, 0x7f)],
        };
        let file = FontFile::new(face, &data).unwrap();
        let first = WebFonts::new(vec![Arc::clone(&file)]).unwrap();
        let second = WebFonts::new(vec![file]).unwrap();
        assert_ne!(first.id, second.id);
        assert_ne!(first.family("Website Face"), second.family("Website Face"));
        let id = first.id;
        drop(first);
        assert!(WebFonts::lookup(id).is_none());
        assert!(WebFonts::lookup(second.id).is_some());
    }
}

pub(crate) fn installed_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        super::initialize();
        let mut names = std::collections::BTreeSet::new();
        unsafe {
            for set in [0, 1] {
                let fonts = FcConfigGetFonts(FcConfigGetCurrent(), set);
                if fonts.is_null() {
                    continue;
                }
                for i in 0..(*fonts).count.max(0) as usize {
                    let pattern = *(*fonts).fonts.add(i);
                    let mut raw = std::ptr::null_mut();
                    if FcPatternGetString(pattern, c"family".as_ptr(), 0, &mut raw) == 0
                        && !raw.is_null()
                        && let Ok(name) = CStr::from_ptr(raw).to_str()
                        && super::ui::valid_name(name)
                    {
                        names.insert(name.to_owned());
                    }
                }
            }
        }
        names.into_iter().collect()
    })
}
