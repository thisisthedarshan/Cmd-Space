//! Window handling that differs per system.

use slint::winit_030::{
    winit::{
        event_loop::EventLoop,
        platform::{startup_notify::WindowExtStartupNotify, x11::EventLoopBuilderExtX11},
        window::Window,
    },
    EventLoopBuilder,
};
use std::error::Error;
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

thread_local!(static X11: Option<RustConnection> = x11rb::connect(None).ok().map(|(x11, _)| x11));

/// Always X11, even on Wayland: only there may a window choose its position and be sure to get focus.
pub fn event_loop() -> EventLoopBuilder {
    let mut builder = EventLoop::with_user_event();
    builder.with_x11();
    builder
}

/// Keeps the search window above the others and out of the dock.
/// Call before each opening: the desktop reads these flags as a window opens and drops them when it closes.
/// A window of type "utility" would stay out of the dock as well, but GNOME gives those no focus.
pub fn before_show(window: &Window) {
    let id = u64::from(window.id()) as u32;
    if let Some(Err(error)) = X11.with(|x11| x11.as_ref().map(|x11| set_flags(x11, id))) {
        eprintln!("cmdspace: could not keep the window out of the dock: {error}");
    }
}

/// Asks for a token that lets an app we open come to the front. False if none will arrive.
pub fn request_token(window: &Window) -> bool {
    window.request_activation_token().is_ok()
}

fn set_flags(x11: &impl Connection, window: u32) -> Result<(), Box<dyn Error>> {
    let atom = |name: &str| -> Result<u32, Box<dyn Error>> {
        Ok(x11.intern_atom(false, name.as_bytes())?.reply()?.atom)
    };
    let flags = [
        atom("_NET_WM_STATE_ABOVE")?,
        atom("_NET_WM_STATE_SKIP_TASKBAR")?,
        atom("_NET_WM_STATE_SKIP_PAGER")?,
    ];
    // Waiting for the answer makes sure this arrives before the window opens.
    let state = atom("_NET_WM_STATE")?;
    x11.change_property32(PropMode::REPLACE, window, state, AtomEnum::ATOM, &flags)?.check()?;
    Ok(())
}
