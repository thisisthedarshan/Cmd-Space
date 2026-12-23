//! Icons drawn the way the app does it, by a second copy of the program.
// The Windows part that limits that copy is not written yet, and without it nothing is drawn.
#![cfg(not(windows))]

use cmdspace::icon;
use image::{ImageFormat, RgbaImage};
use std::{
    fs,
    io::Cursor,
    path::Path,
    time::{Duration, Instant},
};

const RED: [u8; 4] = [255, 0, 0, 255];
const CLEAR: [u8; 4] = [0; 4];

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    RgbaImage::from_pixel(width, height, RED.into()).write_to(&mut data, ImageFormat::Png).unwrap();
    data.into_inner()
}

fn svg(inside: &str) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10">{inside}</svg>"##
    )
    .into()
}

/// The pixels at the top left, the centre and the bottom right.
fn seen(name: &str, data: &[u8]) -> Option<[[u8; 4]; 3]> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    fs::write(&path, data).unwrap();
    let pixels = icon::load(Path::new(env!("CARGO_BIN_EXE_cmdspace")), &path, 40)?;
    assert_eq!((pixels.width(), pixels.height()), (40, 40));
    Some([0, 20 * 40 + 20, 40 * 40 - 1].map(|at| pixels.as_slice()[at].into()))
}

#[test]
fn icons_fill_a_square_and_keep_their_shape() {
    let wide = [CLEAR, RED, CLEAR];
    assert_eq!(seen("a.png", &png(20, 10)), Some(wide));
    assert_eq!(seen("a.svg", &svg(r#"<rect width="20" height="10" fill="red"/>"#)), Some(wide));
    assert_eq!(seen("a.png", &png(256, 256)), Some([RED; 3]));
}

#[test]
fn drawings_show_embedded_pictures_but_open_no_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("secret.png"), png(20, 10)).unwrap();
    let picture = |link: &str| svg(&format!(r#"<image width="20" height="10" xlink:href="{link}"/>"#));
    let outside = picture(&dir.path().join("secret.png").display().to_string());
    assert_eq!(seen("a.svg", &outside), Some([CLEAR; 3]));

    let base64 = |data: &[u8]| {
        const CODE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        data.chunks(3).fold(String::new(), |mut text, part| {
            let bits = (0..3).fold(0, |bits, i| bits << 8 | u32::from(*part.get(i).unwrap_or(&0)));
            for i in 0..4 {
                let code = CODE[(bits >> (18 - 6 * i) & 63) as usize] as char;
                text.push(if i <= part.len() { code } else { '=' });
            }
            text
        })
    };
    let embedded = |data: &[u8]| picture(&format!("data:image/png;base64,{}", base64(data)));
    assert_eq!(seen("a.svg", &embedded(&png(20, 10))), Some([CLEAR, RED, CLEAR]));
    assert_eq!(seen("a.svg", &embedded(&png(2049, 1))), Some([CLEAR; 3]), "too large");
}

#[test]
fn oversized_and_broken_files_are_refused() {
    assert_eq!(seen("a.png", &png(2049, 1)), None);
    assert_eq!(seen("a.png", b"not a picture"), None);
    assert_eq!(seen("a.svg", &[0x1f, 0x8b, 8, 0]), None, "compressed");
    assert_eq!(seen("a.svg", " ".repeat(icon::MAX_FILE as usize + 1).as_bytes()), None);
}

#[test]
fn hostile_drawings_are_stopped() {
    let rect = |use_it: &str| format!(r#"<rect width="20" height="10" {use_it}/>"#);
    let endless = r##"<filter id="f"><feTurbulence baseFrequency="0.1" numOctaves="3000000"/></filter>"##;
    let huge = r##"<pattern id="p" width="200000" height="200000" patternUnits="userSpaceOnUse"><path d="M0 0h9v9z"/></pattern>"##;
    let steps = format!(r##"<filter id="f">{}</filter>"##, "<feFlood/>".repeat(300_000));
    let chain: String = (0..40_000)
        .map(|i| format!(r##"<mask id="m{i}" mask="url(#m{})">{}</mask>"##, i + 1, rect("")))
        .collect();
    let nested = "<g>".repeat(100_000) + &rect("") + &"</g>".repeat(100_000);
    for (name, inside) in [
        ("takes for ever", endless.to_owned() + &rect(r##"filter="url(#f)""##)),
        ("one huge picture", huge.to_owned() + &rect(r##"fill="url(#p)""##)),
        ("many pictures", steps + &rect(r##"filter="url(#f)""##)),
        ("uses up the stack", chain + &rect(r##"mask="url(#m0)""##)),
        ("deeply nested", nested),
    ] {
        let start = Instant::now();
        assert_eq!(seen("a.svg", &svg(&inside)), None, "{name}");
        assert!(start.elapsed() < Duration::from_secs(3), "{name} took {:?}", start.elapsed());
    }
}
