pub mod accel;
pub mod app;
pub mod config;
pub mod icon;
pub mod platform;
pub mod search;

pub mod ui {
    slint::include_modules!();
}

#[cfg(test)]
mod ui_tests;
