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

#[cfg(not(target_os = "android"))]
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
#[cfg(not(target_os = "android"))]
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

// Unitless ratios for font-size-adjust. Extract once while the decoded
// sfnt is in memory. Missing ideographic metrics fall back to one em.
#[derive(Clone, Copy, Default)]
struct Ratios {
    ex: Option<f64>,
    cap: Option<f64>,
    zero: Option<f64>,
    ideographic: Option<f64>,
    ideographic_height: Option<f64>,
}
impl Ratios {
    fn read(data: &[u8]) -> Option<Self> {
        use read_fonts::{FontRef, TableProvider};
        let font = FontRef::new(data).ok()?;
        let em = f64::from(font.head().ok()?.units_per_em());
        if em <= 0.0 {
            return None;
        }
        let os2 = font.os2().ok();
        let cmap = font.cmap().ok();
        let size = |n: i16| (n > 0).then(|| f64::from(n) / em);
        let advance = |ch: char| {
            let glyph = cmap.as_ref()?.map_codepoint(ch)?;
            Some(f64::from(font.hmtx().ok()?.advance(glyph)?) / em)
        };
        let height = || {
            let glyph = cmap.as_ref()?.map_codepoint('水')?;
            Some(f64::from(font.vmtx().ok()?.advance(glyph)?) / em)
        };
        Some(Self {
            ex: os2.as_ref().and_then(|t| t.sx_height()).and_then(size),
            cap: os2.as_ref().and_then(|t| t.s_cap_height()).and_then(size),
            zero: advance('0'),
            ideographic: advance('水'),
            ideographic_height: height(),
        })
    }
}

pub(crate) struct FontFile {
    pub face: FontFace,
    ratios: Ratios,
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
        #[cfg(target_os = "android")]
        let directory = crate::android::font_directory()?;
        #[cfg(not(target_os = "android"))]
        let directory = std::env::temp_dir();
        let mut file = tempfile::Builder::new()
            .prefix("hayate-webfont-")
            .suffix(suffix)
            .tempfile_in(directory)
            .ok()?;
        file.write_all(data).ok()?;
        file.flush().ok()?;
        #[cfg(not(target_os = "android"))]
        {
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
        }
        #[cfg(target_os = "android")]
        let ratios = Ratios::read(data)?;
        #[cfg(not(target_os = "android"))]
        let ratios = Ratios::read(data).unwrap_or_default();
        Some(Arc::new(Self {
            ratios,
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

#[cfg(not(target_os = "android"))]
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

// Script-provided faces have the document's lifetime. Merge them with
// stylesheet downloads into a private fontconfig context, shared with
// layout and canvas through the same ID as other document fonts.
#[derive(Default, Clone)]
pub(crate) struct ScriptFonts {
    faces: HashMap<u32, Arc<FontFile>>,
    context: Option<Arc<WebFonts>>,
    base: Option<u64>,
}
impl std::fmt::Debug for ScriptFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptFonts")
            .field("count", &self.faces.len())
            .finish()
    }
}
impl ScriptFonts {
    pub(crate) fn context(&self) -> Option<u64> {
        self.context.as_ref().map(|f| f.id)
    }
    pub(crate) fn sync(&mut self, resources: &crate::resources::Resources) {
        let id = resources.web_fonts.as_ref().map(|f| f.id);
        if self.base != id && !self.faces.is_empty() {
            self.rebuild(resources);
        }
    }
    fn rebuild(&mut self, resources: &crate::resources::Resources) {
        self.base = resources.web_fonts.as_ref().map(|f| f.id);
        self.context = if self.faces.is_empty() {
            None
        } else {
            let files = resources
                .font_files
                .values()
                .chain(self.faces.values())
                .cloned()
                .collect();
            WebFonts::new(files)
        };
    }
    pub(crate) fn remove(&mut self, key: u32, resources: &crate::resources::Resources) -> bool {
        if self.faces.remove(&key).is_none() {
            return false;
        }
        self.rebuild(resources);
        true
    }
    pub(crate) fn add(
        &mut self,
        key: u32,
        face: FontFace,
        data: &[u8],
        resources: &crate::resources::Resources,
    ) -> bool {
        if self.faces.contains_key(&key) {
            return true;
        }
        let used = self
            .faces
            .values()
            .chain(resources.font_files.values())
            .map(|f| f.bytes)
            .sum::<usize>();
        let remaining = DOCUMENT_FONT_LIMIT.saturating_sub(used);
        if self.faces.len() >= 128 || data.len() > FONT_LIMIT.min(remaining) {
            return false;
        }
        let Some(file) = FontFile::new(face, data) else {
            return false;
        };
        if file.bytes > remaining {
            return false;
        }
        self.faces.insert(key, file);
        self.rebuild(resources);
        if self.context.is_none() {
            self.faces.remove(&key);
            return false;
        }
        true
    }
}

pub(crate) struct WebFonts {
    pub id: u64,
    #[cfg(not(target_os = "android"))]
    config: *mut c_void,
    aliases: HashMap<String, String>,
    files: Vec<Arc<FontFile>>,
}
// The config is private while built, then immutable. Fontconfig supports
// concurrent reads and takes its own reference when a Pango map uses it.
unsafe impl Send for WebFonts {}
unsafe impl Sync for WebFonts {}

impl WebFonts {
    #[cfg(not(target_os = "android"))]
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
            files,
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
        for file in &result.files {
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
    #[cfg(not(target_os = "android"))]
    pub(crate) fn config(&self) -> *mut c_void {
        self.config
    }
    pub(crate) fn aspect(&self, font: &crate::css::Font, metric: &str) -> Option<f64> {
        let first = font.family.split(',').next()?.trim();
        let file = self
            .files
            .iter()
            .filter(|file| file.face.family.eq_ignore_ascii_case(first))
            .min_by_key(|file| {
                let (min, max) = file.face.weight;
                let weight = f64::from(font.weight);
                (
                    file.face.italic != font.italic,
                    ((min - weight).max(weight - max).max(0.)) as u32,
                )
            })?;
        let ratios = file.ratios;
        match metric {
            "ex-height" => ratios.ex,
            "cap-height" => ratios.cap,
            "ch-width" => ratios.zero,
            "ic-width" => Some(ratios.ideographic.unwrap_or(1.0)),
            "ic-height" => Some(ratios.ideographic_height.unwrap_or(1.0)),
            _ => None,
        }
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
        #[cfg(not(target_os = "android"))]
        unsafe {
            FcConfigDestroy(self.config);
        }
    }
}

#[cfg(not(target_os = "android"))]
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

#[cfg(not(target_os = "android"))]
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

#[cfg(target_os = "android")]
fn unpack_web_font(data: &[u8]) -> Option<Vec<u8>> {
    let options = otf_fonts_woff::Options::new().max_size(FONT_LIMIT);
    let bytes = otf_fonts_woff::decode_with(data, &options).ok()?;
    supported_data(&bytes).then_some(bytes)
}

#[cfg(target_os = "android")]
impl WebFonts {
    pub(crate) fn new(files: Vec<Arc<FontFile>>) -> Option<Arc<Self>> {
        if files.is_empty() {
            return None;
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let fonts = Arc::new(Self {
            id,
            files,
            aliases: HashMap::new(),
        });
        CONTEXTS
            .get_or_init(Default::default)
            .lock()
            .ok()?
            .insert(id, Arc::downgrade(&fonts));
        Some(fonts)
    }

    pub(crate) fn android_path(&self, font: &crate::css::Font, text: &str) -> Option<&str> {
        let first = text.chars().find(|ch| !ch.is_whitespace())? as u32;
        let weight = f64::from(font.weight);
        for name in font.family.split(',') {
            let name = name.trim().trim_matches(['\'', '"']);
            let file = self
                .files
                .iter()
                .filter(|file| {
                    let face = &file.face;
                    face.family.eq_ignore_ascii_case(name)
                        && (face.ranges.is_empty()
                            || face
                                .ranges
                                .iter()
                                .any(|&(lo, hi)| (lo..=hi).contains(&first)))
                })
                .min_by_key(|file| {
                    let (lo, hi) = file.face.weight;
                    (
                        file.face.italic != font.italic,
                        (lo - weight).max(weight - hi).max(0.) as u32,
                    )
                });
            if let Some(file) = file {
                return file.file.path().to_str();
            }
        }
        None
    }
}
#[cfg(target_os = "android")]
pub(crate) fn installed_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        ["sans-serif", "serif", "monospace"]
            .map(String::from)
            .to_vec()
    })
}
