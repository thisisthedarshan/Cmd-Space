//! Not written yet. These placeholders keep the shared code building on Windows.

use std::{env, io, path::PathBuf};

pub fn this_program() -> PathBuf {
    env::current_exe().unwrap_or_default()
}

pub fn installed_program() -> io::Result<String> {
    Ok(env::current_exe()?.display().to_string())
}

/// Refuses, so no icon is drawn without limits.
pub fn limit_this_process() -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub mod apps {
    use crate::search::App;
    use std::{io, path::PathBuf, time::SystemTime};

    pub fn list() -> Vec<App> {
        Vec::new()
    }
    pub fn stamp() -> Vec<Option<SystemTime>> {
        Vec::new()
    }
    pub fn open(_app: &App, _token: Option<String>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn icon(_name: &str) -> Option<PathBuf> {
        None
    }
}

pub mod autostart {
    pub fn set(_on: bool) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

pub mod channel {
    pub fn send(_command: &str) -> bool {
        false
    }
    pub fn listen(_on: impl Fn(String) + Send + 'static) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

pub mod glass {
    use crate::platform::Glass;

    pub fn current() -> Glass {
        Glass::Solid
    }
    pub fn high_contrast() -> bool {
        false
    }
}

pub mod hotkey {
    pub fn supported() -> bool {
        false
    }
    pub fn layouts() -> usize {
        1
    }
    pub fn set(_accel: &str) -> Result<(), String> {
        Err("Not available on Windows yet".into())
    }
    pub fn reset() -> Result<(), String> {
        Ok(())
    }
    pub fn command(exe: &str) -> String {
        format!("\"{exe}\" toggle")
    }
}

pub mod window {
    use slint::winit_030::{
        winit::{event_loop::EventLoop, window::Window},
        EventLoopBuilder,
    };

    pub fn event_loop() -> EventLoopBuilder {
        EventLoop::with_user_event()
    }
    pub fn before_show(_window: &Window) {}
    pub fn request_token(_window: &Window) -> bool {
        false
    }
}
