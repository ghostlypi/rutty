//! Finds fonts through Core Text. Stands in for fontconfig.rs on macOS, with the same interface.
use core_foundation::base::{CFRange, CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_text::font::{CTFont, CTFontRef, new_from_name};
use core_text::font_descriptor::{kCTFontBoldTrait, kCTFontItalicTrait};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider};

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateForString(font: CTFontRef, text: CFStringRef, range: CFRange) -> CTFontRef;
    fn CTFontCopyVariation(font: CTFontRef) -> CFDictionaryRef;
}

pub struct Fontconfig;

pub struct Match {
    pub path: String,
    pub index: u32,
    /// Named instance of a variable font, 1-based; always 0 here, the variations say it all.
    pub instance: u32,
    pub variations: Vec<(String, f32)>,
}

const MONOSPACE: &str = "Menlo";
const EMOJI: &str = "Apple Color Emoji";
/// Some of the system's own fonts come in a format of Apple's that only Core Text can draw. These
/// have most characters too, as ordinary outlines.
const OTHERS: [&str; 7] =
    ["Hiragino Sans", "Hiragino Sans GB", "Apple SD Gothic Neo", "Arial Unicode MS", "Apple Symbols", "STIX Two Math", "Heiti SC"];

impl Fontconfig {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }

    /// Best match for a family; with `ch`, prefers fonts that contain it, and with `color`,
    /// those that have or lack colors.
    pub fn find(&self, family: &str, bold: bool, italic: bool, ch: Option<char>, color: Option<bool>) -> Option<Match> {
        let family = match family {
            "monospace" => MONOSPACE,
            "emoji" => EMOJI,
            f => f,
        };
        let base = named(family).or_else(|| named(MONOSPACE))?;
        let style = if bold { kCTFontBoldTrait } else { 0 } | if italic { kCTFontItalicTrait } else { 0 };
        let base = if style == 0 { base } else { base.clone_with_symbolic_traits(style, style).unwrap_or(base) };
        let Some(ch) = ch else { return describe(&base, None).map(|d| d.0) };

        let mut text = ch.to_string();
        if color == Some(false) {
            text.push('\u{fe0e}');
        }
        let text = CFString::new(&text);
        let range = CFRange { location: 0, length: text.char_len() };
        // SAFETY: both arguments live through the call, and the result is ours to release.
        let system = unsafe {
            let f = CTFontCreateForString(base.as_concrete_TypeRef(), text.as_concrete_TypeRef(), range);
            (!f.is_null()).then(|| CTFont::wrap_under_create_rule(f))
        };
        let emoji = || named(EMOJI);
        let first = if color == Some(true) { emoji() } else { None };
        let fonts = first.into_iter().chain([base.clone()]).chain(system);
        let fonts = fonts.chain(OTHERS.iter().filter_map(|n| named(n))).chain(std::iter::once_with(emoji).flatten());
        let mut second = None;
        for f in fonts {
            if let Some((m, colored)) = describe(&f, Some(ch)) {
                if color.is_none_or(|c| c == colored) {
                    return Some(m);
                }
                second.get_or_insert(m);
            }
        }
        second.or_else(|| describe(&base, None).map(|d| d.0))
    }
}

/// Core Text answers with some other font when it has none of that name.
fn named(name: &str) -> Option<CTFont> {
    let f = new_from_name(name, 12.0).ok()?;
    [f.family_name(), f.display_name(), f.postscript_name()].iter().any(|n| n.eq_ignore_ascii_case(name)).then_some(f)
}

/// Where the font is, and whether it has colors. None if we could not draw `ch` with it.
fn describe(f: &CTFont, ch: Option<char>) -> Option<(Match, bool)> {
    let path = f.url()?.to_path()?;
    let data = crate::font::Data::open(&path).ok()?;
    let name = f.postscript_name();
    let is = |r: &FontRef| r.localized_strings(StringId::POSTSCRIPT_NAME).any(|s| s.chars().eq(name.chars()));
    let fonts: Vec<FontRef> = match FileRef::new(&data).ok()? {
        FileRef::Font(f) => vec![f],
        FileRef::Collection(c) => c.iter().filter_map(Result::ok).collect(),
    };
    let index = fonts.iter().position(is).unwrap_or(0);
    let font = fonts.get(index)?;
    let colored = font.colr().is_ok() || font.sbix().is_ok();
    let outlines = font.glyf().is_ok() || font.cff().is_ok() || font.cff2().is_ok();
    if ch.is_some_and(|c| !(colored || outlines) || font.charmap().map(c).is_none_or(|g| g.to_u32() == 0)) {
        return None;
    }
    let path = path.to_str()?.to_owned();
    Some((Match { path, index: index as u32, instance: 0, variations: variations(f) }, colored))
}

fn variations(f: &CTFont) -> Vec<(String, f32)> {
    // SAFETY: a dictionary of numbers to numbers, ours to release, or null.
    let d: CFDictionary<CFType, CFType> = unsafe {
        let d = CTFontCopyVariation(f.as_concrete_TypeRef());
        if d.is_null() {
            return vec![];
        }
        CFDictionary::wrap_under_create_rule(d)
    };
    let (keys, values) = d.get_keys_and_values();
    let number = |p| unsafe { CFType::wrap_under_get_rule(p) }.downcast::<CFNumber>();
    let pairs = keys.into_iter().zip(values);
    pairs.filter_map(|(k, v)| {
        let tag = (number(k)?.to_i64()? as u32).to_be_bytes();
        Some((String::from_utf8_lossy(&tag).into_owned(), number(v)?.to_f64()? as f32))
    }).collect()
}
