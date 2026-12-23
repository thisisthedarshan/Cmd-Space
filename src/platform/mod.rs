//! Everything that differs between operating systems.
//! `linux` and `windows` offer the same functions; only one is compiled in.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// How the panel is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glass {
    /// See-through: the system blurs what is behind the window, with these rounded corners.
    Live { radius: f32 },
    /// Nearly solid, for when nothing would blur the background.
    Solid,
}
