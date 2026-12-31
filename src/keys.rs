//! Key and mouse events to terminal byte sequences: legacy xterm and the kitty protocol.
use rutty_term::Modes as TermMode;
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey};

pub struct KeyInput<'a> {
    pub key: &'a Key,
    /// The key with no modifiers applied.
    pub base: &'a Key,
    /// Text with all modifiers applied (Ctrl+C gives \x03).
    pub text: &'a str,
    pub location: KeyLocation,
    pub pressed: bool,
    pub repeat: bool,
    pub mods: ModifiersState,
}

/// Final byte or number for keys that keep their legacy form in both protocols.
fn functional(k: NamedKey, kitty: bool) -> Option<(&'static str, char)> {
    use NamedKey::*;
    Some(match k {
        ArrowUp => ("1", 'A'),
        ArrowDown => ("1", 'B'),
        ArrowRight => ("1", 'C'),
        ArrowLeft => ("1", 'D'),
        Home => ("1", 'H'),
        End => ("1", 'F'),
        F1 => ("1", 'P'),
        F2 => ("1", 'Q'),
        F3 if kitty => ("13", '~'),
        F3 => ("1", 'R'),
        F4 => ("1", 'S'),
        Insert => ("2", '~'),
        Delete => ("3", '~'),
        PageUp => ("5", '~'),
        PageDown => ("6", '~'),
        F5 => ("15", '~'),
        F6 => ("17", '~'),
        F7 => ("18", '~'),
        F8 => ("19", '~'),
        F9 => ("20", '~'),
        F10 => ("21", '~'),
        F11 => ("23", '~'),
        F12 => ("24", '~'),
        _ => return None,
    })
}

/// Kitty codes for named keys without a legacy form. `true` marks modifier/lock keys.
fn kitty_code(k: NamedKey, loc: KeyLocation) -> Option<(u32, bool)> {
    use NamedKey::*;
    let right = loc == KeyLocation::Right;
    let m = |l: u32| Some((if right { l + 6 } else { l }, true));
    match k {
        Shift => return m(57441),
        Control => return m(57442),
        Alt => return m(57443),
        Super => return m(57444),
        Hyper => return m(57445),
        Meta => return m(57446),
        AltGraph => return Some((57453, true)),
        CapsLock => return Some((57358, true)),
        ScrollLock => return Some((57359, true)),
        NumLock => return Some((57360, true)),
        _ => {}
    }
    Some((
        match k {
            Escape => 27,
            Enter => 13,
            Tab => 9,
            Backspace => 127,
            Space => 32,
            PrintScreen => 57361,
            Pause => 57362,
            ContextMenu => 57363,
            F13 => 57376,
            F14 => 57377,
            F15 => 57378,
            F16 => 57379,
            F17 => 57380,
            F18 => 57381,
            F19 => 57382,
            F20 => 57383,
            F21 => 57384,
            F22 => 57385,
            F23 => 57386,
            F24 => 57387,
            MediaPlay => 57428,
            MediaPause => 57429,
            MediaPlayPause => 57430,
            MediaStop => 57432,
            MediaTrackNext => 57435,
            MediaTrackPrevious => 57436,
            AudioVolumeDown => 57438,
            AudioVolumeUp => 57439,
            AudioVolumeMute => 57440,
            _ => return None,
        },
        false,
    ))
}

fn keypad_code(k: &Key) -> Option<u32> {
    Some(match k {
        Key::Character(s) => match s.as_bytes() {
            [d @ b'0'..=b'9'] => 57399 + (d - b'0') as u32,
            b"." | b"," => 57409,
            b"/" => 57410,
            b"*" => 57411,
            b"-" => 57412,
            b"+" => 57413,
            b"=" => 57415,
            _ => return None,
        },
        Key::Named(n) => match n {
            NamedKey::Enter => 57414,
            NamedKey::ArrowLeft => 57417,
            NamedKey::ArrowRight => 57418,
            NamedKey::ArrowUp => 57419,
            NamedKey::ArrowDown => 57420,
            NamedKey::PageUp => 57421,
            NamedKey::PageDown => 57422,
            NamedKey::Home => 57423,
            NamedKey::End => 57424,
            NamedKey::Insert => 57425,
            NamedKey::Delete => 57426,
            _ => return None,
        },
        _ => return None,
    })
}

pub fn encode(i: &KeyInput, mode: TermMode) -> Option<Vec<u8>> {
    if mode.intersects(TermMode::KITTY_KEYBOARD) { kitty(i, mode) } else { legacy(i, mode) }
}

fn mod_bits(m: ModifiersState) -> u32 {
    m.shift_key() as u32 | (m.alt_key() as u32) << 1 | (m.control_key() as u32) << 2 | (m.super_key() as u32) << 3
}

fn legacy(i: &KeyInput, mode: TermMode) -> Option<Vec<u8>> {
    if !i.pressed {
        return None;
    }
    let (shift, alt, ctrl) = (i.mods.shift_key(), i.mods.alt_key(), i.mods.control_key());
    let mut out = vec![];
    if let Key::Named(n) = i.key {
        if let Some((num, end)) = functional(*n, false) {
            let bits = mod_bits(i.mods);
            return Some(
                if bits != 0 {
                    format!("\x1b[{num};{}{end}", bits + 1)
                } else if end == '~' {
                    format!("\x1b[{num}~")
                } else if matches!(end, 'P'..='S') || mode.contains(TermMode::APP_CURSOR) {
                    format!("\x1bO{end}")
                } else {
                    format!("\x1b[{end}")
                }
                .into_bytes(),
            );
        }
        let s: &[u8] = match n {
            NamedKey::Backspace if ctrl => b"\x08",
            NamedKey::Backspace => b"\x7f",
            NamedKey::Tab if shift => b"\x1b[Z",
            NamedKey::Tab => b"\t",
            NamedKey::Enter => b"\r",
            NamedKey::Escape => b"\x1b",
            NamedKey::Space if ctrl => b"\0",
            NamedKey::Space => b" ",
            _ => i.text.as_bytes(),
        };
        if s.is_empty() {
            return None;
        }
        if alt {
            out.push(0x1b);
        }
        out.extend_from_slice(s);
        return Some(out);
    }
    if i.text.is_empty() {
        return None;
    }
    if alt {
        out.push(0x1b);
    }
    out.extend_from_slice(i.text.as_bytes());
    Some(out)
}

fn kitty(i: &KeyInput, mode: TermMode) -> Option<Vec<u8>> {
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    let named = if let Key::Named(n) = i.key { Some(*n) } else { None };
    let texty = matches!(named, Some(NamedKey::Enter | NamedKey::Tab | NamedKey::Backspace));

    // Enter, Tab and Backspace stay plain so a crashed program leaves a usable shell.
    if !i.pressed && (!events || (texty && !all)) {
        return None;
    }
    let mut bits = mod_bits(i.mods);
    let event = if !i.pressed { 3 } else if i.repeat { 2 } else { 1 };
    let keypad = i.location == KeyLocation::Numpad;
    let printable = !i.text.is_empty() && !i.text.chars().any(char::is_control);

    if !all {
        if texty && bits == 0 {
            return legacy(i, mode);
        }
        // Keys that just produce text are sent as text.
        if printable && bits & !1 == 0 {
            return i.pressed.then(|| i.text.as_bytes().to_vec());
        }
    }

    let (code, end, is_mod) = match (keypad.then(|| keypad_code(i.key)).flatten(), named) {
        (Some(c), _) => (c.to_string(), 'u', false),
        (None, Some(n)) => match functional(n, true) {
            Some((num, end)) => (num.to_string(), end, false),
            None => {
                let (c, is_mod) = kitty_code(n, i.location)?;
                (c.to_string(), 'u', is_mod)
            }
        },
        (None, None) => {
            let Key::Character(base) = i.base else { return None };
            let base = base.chars().next()?;
            let lower = base.to_lowercase().next()?;
            let mut s = (lower as u32).to_string();
            if mode.contains(TermMode::REPORT_ALTERNATE_KEYS) && i.mods.shift_key() {
                if let Key::Character(shifted) = i.key {
                    let c = shifted.chars().next()?;
                    if c != lower {
                        s += &format!(":{}", c as u32);
                    }
                }
            }
            (s, 'u', false)
        }
    };
    if is_mod {
        if !all {
            return None;
        }
        // The modifier's own bit reflects the state after this event.
        let own = match named {
            Some(NamedKey::Shift) => 1,
            Some(NamedKey::Alt) => 2,
            Some(NamedKey::Control) => 4,
            Some(NamedKey::Super) => 8,
            _ => 0,
        };
        bits = if i.pressed { bits | own } else { bits & !own };
    }

    let text = (mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && all && i.pressed && printable)
        .then(|| i.text.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":"));
    let mut s = String::from("\x1b[");
    let show_event = events && event != 1;
    if bits != 0 || show_event || text.is_some() {
        s += &code;
        s.push(';');
        if bits != 0 || show_event {
            s += &(bits + 1).to_string();
        }
        if show_event {
            s += &format!(":{event}");
        }
        if let Some(t) = text {
            s += &format!(";{t}");
        }
    } else if code != "1" || end == 'u' {
        s += &code;
    } else if mode.contains(TermMode::APP_CURSOR) {
        s = "\x1bO".into();
    }
    s.push(end);
    Some(s.into_bytes())
}

/// Mouse report. `button`: 0-2 buttons, 3 none (motion), 64/65 wheel; +32 for motion.
pub fn mouse(mode: TermMode, button: u8, mods: ModifiersState, col: usize, row: usize, pressed: bool) -> Option<Vec<u8>> {
    let m = (mods.shift_key() as u8) << 2 | (mods.alt_key() as u8) << 3 | (mods.control_key() as u8) << 4;
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        return Some(format!("\x1b[<{};{};{}{end}", button + m, col + 1, row + 1).into_bytes());
    }
    let button = if pressed { button } else { 3 };
    let mut out = vec![0x1b, b'[', b'M', 32 + button + m];
    for v in [col, row] {
        let v = v + 33;
        if mode.contains(TermMode::UTF8_MOUSE) && v < 2048 {
            out.extend_from_slice(char::from_u32(v as u32)?.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            out.push(u8::try_from(v).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: ModifiersState = ModifiersState::empty();
    const S: ModifiersState = ModifiersState::SHIFT;
    const C: ModifiersState = ModifiersState::CONTROL;
    const A: ModifiersState = ModifiersState::ALT;
    const K1: TermMode = TermMode::DISAMBIGUATE_ESC_CODES;

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }
    fn go(key: Key, base: Key, text: &str, mods: ModifiersState, mode: TermMode, pressed: bool) -> String {
        let i = KeyInput { key: &key, base: &base, text, location: KeyLocation::Standard, pressed, repeat: false, mods };
        String::from_utf8(encode(&i, mode).unwrap_or_default()).unwrap()
    }
    fn named(k: NamedKey, text: &str, mods: ModifiersState, mode: TermMode) -> String {
        go(Key::Named(k), Key::Named(k), text, mods, mode, true)
    }

    #[test]
    fn legacy_keys() {
        let m = TermMode::empty();
        assert_eq!(go(ch("c"), ch("c"), "\x03", C, m, true), "\x03");
        assert_eq!(go(ch("f"), ch("f"), "f", A, m, true), "\x1bf");
        assert_eq!(go(ch("é"), ch("é"), "é", N, m, true), "é");
        assert_eq!(go(ch("a"), ch("a"), "", N, m, false), "");
        assert_eq!(named(NamedKey::ArrowUp, "", N, m), "\x1b[A");
        assert_eq!(named(NamedKey::ArrowUp, "", N, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(named(NamedKey::ArrowLeft, "", C, TermMode::APP_CURSOR), "\x1b[1;5D");
        assert_eq!(named(NamedKey::Delete, "\x7f", N, m), "\x1b[3~");
        assert_eq!(named(NamedKey::PageUp, "", S, m), "\x1b[5;2~");
        assert_eq!(named(NamedKey::F1, "", N, m), "\x1bOP");
        assert_eq!(named(NamedKey::F5, "", N, m), "\x1b[15~");
        assert_eq!(named(NamedKey::Backspace, "\x08", N, m), "\x7f");
        assert_eq!(named(NamedKey::Tab, "\t", S, m), "\x1b[Z");
        assert_eq!(named(NamedKey::Space, "\0", C, m), "\0");
    }

    #[test]
    fn kitty_disambiguate() {
        assert_eq!(go(ch("a"), ch("a"), "a", N, K1, true), "a");
        assert_eq!(go(ch("A"), ch("a"), "A", S, K1, true), "A");
        assert_eq!(go(ch("p"), ch("p"), "\x10", C, K1, true), "\x1b[112;5u");
        assert_eq!(go(ch("P"), ch("p"), "P", A | S, K1, true), "\x1b[112;4u");
        assert_eq!(named(NamedKey::Escape, "\x1b", N, K1), "\x1b[27u");
        assert_eq!(named(NamedKey::Enter, "\r", N, K1), "\r");
        assert_eq!(named(NamedKey::Enter, "\r", S, K1), "\x1b[13;2u");
        assert_eq!(named(NamedKey::Backspace, "\x08", N, K1), "\x7f");
        assert_eq!(named(NamedKey::Space, " ", N, K1), " ");
        assert_eq!(named(NamedKey::ArrowUp, "", N, K1), "\x1b[A");
        assert_eq!(named(NamedKey::ArrowUp, "", A, K1), "\x1b[1;3A");
        assert_eq!(named(NamedKey::F3, "", N, K1), "\x1b[13~");
        assert_eq!(named(NamedKey::Shift, "", N, K1), "");
    }

    #[test]
    fn kitty_events_and_all_keys() {
        let ev = K1 | TermMode::REPORT_EVENT_TYPES;
        assert_eq!(go(ch("p"), ch("p"), "", C, ev, false), "\x1b[112;5:3u");
        assert_eq!(go(ch("p"), ch("p"), "", C, K1, false), "");
        let all = ev | TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::REPORT_ALTERNATE_KEYS;
        assert_eq!(go(ch("A"), ch("a"), "A", S, all, true), "\x1b[97:65;2u");
        assert_eq!(named(NamedKey::Enter, "\r", N, all), "\x1b[13u");
        assert_eq!(named(NamedKey::Shift, "", N, all), "\x1b[57441;2u");
        let text = all | TermMode::REPORT_ASSOCIATED_TEXT;
        assert_eq!(go(ch("a"), ch("a"), "a", N, text, true), "\x1b[97;;97u");
    }

    #[test]
    fn mouse_reports() {
        assert_eq!(mouse(TermMode::SGR_MOUSE, 0, N, 4, 9, true).unwrap(), b"\x1b[<0;5;10M");
        assert_eq!(mouse(TermMode::SGR_MOUSE, 0, C, 4, 9, false).unwrap(), b"\x1b[<16;5;10m");
        assert_eq!(mouse(TermMode::empty(), 0, N, 0, 0, true).unwrap(), b"\x1b[M !!");
        assert_eq!(mouse(TermMode::empty(), 0, N, 300, 0, true), None);
    }
}
