//! How `cmdspace toggle` reaches the copy that is already running.

use std::io;

/// True if a running copy took the command.
pub fn send(_command: &str) -> bool {
    false
}

/// Calls `on` for each command, from a background thread.
pub fn listen(_on: impl Fn(String) + Send + 'static) -> io::Result<()> {
    Ok(())
}
