//! The global hotkey, as a GNOME custom shortcut that runs `cmdspace toggle`.

/// Whether we can set the hotkey here. Otherwise the user binds `cmdspace toggle` by hand.
pub fn supported() -> bool {
    false
}

/// Number of keyboard layouts the user switches between.
pub fn layouts() -> usize {
    1
}

/// The name of whatever already uses this combination.
pub fn conflict(_accel: &str) -> Option<String> {
    None
}

pub fn set(_accel: &str) -> Result<(), String> {
    Ok(())
}

/// Removes our shortcut and gives back any system shortcut we replaced.
pub fn reset() -> Result<(), String> {
    Ok(())
}
