//! Key combinations, written the way GTK and GNOME write them: `<Super>space`.

use slint::platform::Key;

/// GTK's names for the printable keys that are not letters or digits.
const PUNCTUATION: [(char, &str); 32] = [
    ('!', "exclam"),
    ('"', "quotedbl"),
    ('#', "numbersign"),
    ('$', "dollar"),
    ('%', "percent"),
    ('&', "ampersand"),
    ('\'', "apostrophe"),
    ('(', "parenleft"),
    (')', "parenright"),
    ('*', "asterisk"),
    ('+', "plus"),
    (',', "comma"),
    ('-', "minus"),
    ('.', "period"),
    ('/', "slash"),
    (':', "colon"),
    (';', "semicolon"),
    ('<', "less"),
    ('=', "equal"),
    ('>', "greater"),
    ('?', "question"),
    ('@', "at"),
    ('[', "bracketleft"),
    ('\\', "backslash"),
    (']', "bracketright"),
    ('^', "asciicircum"),
    ('_', "underscore"),
    ('`', "grave"),
    ('{', "braceleft"),
    ('|', "bar"),
    ('}', "braceright"),
    ('~', "asciitilde"),
];

const NAMED: [(Key, &str); 14] = [
    (Key::Space, "space"),
    (Key::Tab, "Tab"),
    (Key::Backtab, "Tab"),
    (Key::Return, "Return"),
    (Key::Insert, "Insert"),
    (Key::Delete, "Delete"),
    (Key::Home, "Home"),
    (Key::End, "End"),
    (Key::PageUp, "Page_Up"),
    (Key::PageDown, "Page_Down"),
    (Key::UpArrow, "Up"),
    (Key::DownArrow, "Down"),
    (Key::LeftArrow, "Left"),
    (Key::RightArrow, "Right"),
];

/// Turns a key press from the settings window into a combination.
/// Needs a real key and at least one of Ctrl, Alt or Super.
pub fn from_key(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<String> {
    let mut chars = text.chars();
    let (Some(key), None) = (chars.next(), chars.next()) else { return None };
    if !(ctrl || alt || meta) {
        return None;
    }
    let held = [(meta, "<Super>"), (ctrl, "<Control>"), (alt, "<Alt>"), (shift, "<Shift>")];
    let modifiers: String = held.iter().filter(|(held, _)| *held).map(|(_, name)| *name).collect();
    Some(modifiers + &key_name(key)?)
}

// shortcut: keys that type a letter outside a-z are refused, map their names if users ask for them.
fn key_name(key: char) -> Option<String> {
    let (first, last) = (char::from(Key::F1), char::from(Key::F24));
    if key.is_ascii_alphanumeric() {
        Some(key.to_ascii_lowercase().to_string())
    } else if (first..=last).contains(&key) {
        Some(format!("F{}", key as u32 - first as u32 + 1))
    } else {
        let named = NAMED.iter().map(|(key, name)| (char::from(*key), *name));
        named.chain(PUNCTUATION).find(|(known, _)| *known == key).map(|(_, name)| name.to_owned())
    }
}

/// The combination as people read it: `Super+Space`.
pub fn label(accel: &str) -> String {
    let (mut shown, key) = parts(accel);
    let sign = PUNCTUATION.iter().find(|(_, name)| *name == key).map(|(sign, _)| sign.to_string());
    let key = sign.unwrap_or_else(|| {
        let mut rest = key.chars();
        rest.next()
            .map_or_else(String::new, |first| first.to_uppercase().chain(rest).collect())
            .replace('_', " ")
    });
    shown.push(&key);
    shown.join("+")
}

/// The modifiers, by the names people use, and the key: `<Primary><alt>k` gives `Ctrl`, `Alt` and `k`.
pub fn parts(accel: &str) -> (Vec<&str>, &str) {
    let mut modifiers = Vec::new();
    let mut key = accel;
    while let Some((modifier, rest)) = key.strip_prefix('<').and_then(|rest| rest.split_once('>')) {
        modifiers.push(match modifier.to_ascii_lowercase().as_str() {
            "primary" | "control" | "ctrl" | "ctl" => "Ctrl",
            "alt" | "mod1" => "Alt",
            "shift" | "shft" => "Shift",
            "super" | "mod4" => "Super",
            _ => modifier,
        });
        key = rest;
    }
    (modifiers, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::Key;

    fn with_ctrl(key: impl Into<char>) -> Option<String> {
        from_key(&key.into().to_string(), true, false, false, false)
    }

    #[test]
    fn key_presses_become_combinations() {
        assert_eq!(from_key(" ", false, false, false, true).as_deref(), Some("<Super>space"));
        assert_eq!(from_key("K", true, true, true, true).as_deref(), Some("<Super><Control><Alt><Shift>k"));
        for (key, name) in [('7', "7"), (',', "comma"), ('`', "grave"), ('!', "exclam"), ('\\', "backslash")]
        {
            assert_eq!(with_ctrl(key), Some(format!("<Control>{name}")));
        }
        for (key, name) in [
            (Key::Space, "space"),
            (Key::F1, "F1"),
            (Key::F12, "F12"),
            (Key::F24, "F24"),
            (Key::UpArrow, "Up"),
            (Key::RightArrow, "Right"),
            (Key::Home, "Home"),
            (Key::End, "End"),
            (Key::Insert, "Insert"),
            (Key::Delete, "Delete"),
            (Key::PageUp, "Page_Up"),
            (Key::PageDown, "Page_Down"),
            (Key::Return, "Return"),
            (Key::Tab, "Tab"),
            (Key::Backtab, "Tab"),
        ] {
            assert_eq!(with_ctrl(key), Some(format!("<Control>{name}")));
        }
    }

    #[test]
    fn every_printable_ascii_key_works() {
        for key in ' '..='~' {
            assert!(with_ctrl(key).is_some(), "{key}");
        }
    }

    #[test]
    fn unusable_presses_are_refused() {
        assert_eq!(from_key("k", false, false, false, false), None);
        assert_eq!(from_key("K", false, false, true, false), None);
        for key in [
            Key::Control,
            Key::ControlR,
            Key::Shift,
            Key::ShiftR,
            Key::Alt,
            Key::AltGr,
            Key::Meta,
            Key::MetaR,
        ] {
            assert_eq!(with_ctrl(key), None, "{key:?}");
        }
        for key in [Key::Escape, Key::Backspace, Key::CapsLock, Key::Menu] {
            assert_eq!(with_ctrl(key), None, "{key:?}");
        }
        assert_eq!(with_ctrl('é'), None);
        assert_eq!(with_ctrl('\u{0b}'), None);
        assert_eq!(from_key("", true, false, false, false), None);
        assert_eq!(from_key("ab", true, false, false, false), None);
    }

    #[test]
    fn labels_read_naturally() {
        for (accel, text) in [
            ("<Super>space", "Super+Space"),
            ("<Control><Alt>k", "Ctrl+Alt+K"),
            ("<Primary><shift>Page_Up", "Ctrl+Shift+Page Up"),
            ("<Super>comma", "Super+,"),
            ("<Alt>F4", "Alt+F4"),
            ("", ""),
            ("<broken", "<broken"),
        ] {
            assert_eq!(label(accel), text);
        }
    }
}
