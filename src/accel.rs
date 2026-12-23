//! Key combinations, written the way GTK and GNOME write them: `<Super>space`.

/// Turns a key press from the settings window into a combination.
/// Needs a real key and at least one of Ctrl, Alt or Super.
pub fn from_key(_text: &str, _ctrl: bool, _alt: bool, _shift: bool, _meta: bool) -> Option<String> {
    None
}

/// The combination as people read it: `Super+Space`.
pub fn label(accel: &str) -> String {
    accel.to_owned()
}
