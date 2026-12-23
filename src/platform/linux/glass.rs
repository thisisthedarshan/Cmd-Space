//! Whether something blurs the background behind our window.

use crate::platform::Glass;

pub fn current() -> Glass {
    Glass::Solid
}

pub fn high_contrast() -> bool {
    false
}
