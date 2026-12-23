//! Installed apps, from desktop entries.

use crate::search::App;
use std::{io, path::PathBuf, time::SystemTime};

pub fn list() -> Vec<App> {
    Vec::new()
}

/// Changes whenever an app folder changes, so callers know when to call `list` again.
pub fn stamp() -> Vec<Option<SystemTime>> {
    Vec::new()
}

pub fn open(_app: &App) -> io::Result<()> {
    Ok(())
}

pub fn icon(_name: &str) -> Option<PathBuf> {
    None
}
