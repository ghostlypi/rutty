//! The few fontconfig calls we need, loaded at runtime (no -devel package required).
use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_int, c_void};

type P = *mut c_void;

pub struct Fontconfig {
    lib: Library,
    config: P,
}

// Used behind &mut or from one thread at a time.
unsafe impl Send for Fontconfig {}

pub struct Match {
    pub path: String,
    pub index: u32,
    /// Named instance of a variable font, 1-based; 0 for none.
    pub instance: u32,
    pub variations: Vec<(String, f32)>,
}

impl Fontconfig {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let lib = Library::new("libfontconfig.so.1").map_err(|e| e.to_string())?;
            let init: Symbol<unsafe extern "C" fn() -> P> =
                lib.get(b"FcInitLoadConfigAndFonts\0").map_err(|e| e.to_string())?;
            let config = init();
            if config.is_null() {
                return Err("fontconfig failed to initialise".into());
            }
            Ok(Self { lib, config })
        }
    }

    /// Best match for a family; with `ch`, prefers fonts that contain it, and with `color`,
    /// those that have or lack colors.
    pub fn find(&self, family: &str, bold: bool, italic: bool, ch: Option<char>, color: Option<bool>) -> Option<Match> {
        unsafe {
            macro_rules! f {
                ($name:literal, fn($($a:ty),*) $(-> $r:ty)?) => {
                    *self.lib.get::<unsafe extern "C" fn($($a),*) $(-> $r)?>(concat!($name, "\0").as_bytes()).ok()?
                };
            }
            let add_int = f!("FcPatternAddInteger", fn(P, *const c_char, c_int) -> c_int);
            let pat = f!("FcPatternCreate", fn() -> P)();
            let family = CString::new(family).ok()?;
            f!("FcPatternAddString", fn(P, *const c_char, *const c_char) -> c_int)(pat, c"family".as_ptr(), family.as_ptr());
            add_int(pat, c"weight".as_ptr(), if bold { 200 } else { 80 });
            add_int(pat, c"slant".as_ptr(), if italic { 100 } else { 0 });
            if let Some(color) = color {
                f!("FcPatternAddBool", fn(P, *const c_char, c_int) -> c_int)(pat, c"color".as_ptr(), color as c_int);
            }
            if let Some(ch) = ch {
                let set = f!("FcCharSetCreate", fn() -> P)();
                f!("FcCharSetAddChar", fn(P, u32) -> c_int)(set, ch as u32);
                f!("FcPatternAddCharSet", fn(P, *const c_char, P) -> c_int)(pat, c"charset".as_ptr(), set);
                f!("FcCharSetDestroy", fn(P))(set);
            }
            f!("FcConfigSubstitute", fn(P, P, c_int) -> c_int)(self.config, pat, 0);
            f!("FcDefaultSubstitute", fn(P))(pat);
            let mut res: c_int = 0;
            let m = f!("FcFontMatch", fn(P, P, *mut c_int) -> P)(self.config, pat, &mut res);
            let destroy = f!("FcPatternDestroy", fn(P));
            destroy(pat);
            if m.is_null() {
                return None;
            }
            let get_str = f!("FcPatternGetString", fn(P, *const c_char, c_int, *mut *const c_char) -> c_int);
            let string = |key: &CStr| {
                let mut s = std::ptr::null();
                (get_str(m, key.as_ptr(), 0, &mut s) == 0).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
            };
            let mut index: c_int = 0;
            f!("FcPatternGetInteger", fn(P, *const c_char, c_int, *mut c_int) -> c_int)(m, c"index".as_ptr(), 0, &mut index);
            let path = string(c"file");
            let variations = string(c"fontvariations").unwrap_or_default();
            destroy(m);
            Some(Match {
                path: path?,
                index: index as u32 & 0xffff,
                instance: index as u32 >> 16,
                variations: variations
                    .split(',')
                    .filter_map(|v| v.split_once('='))
                    .filter_map(|(k, v)| Some((k.trim().to_owned(), v.trim().parse().ok()?)))
                    .collect(),
            })
        }
    }
}
