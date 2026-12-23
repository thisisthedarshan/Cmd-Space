//! Reads app icons. They come from other programs, so none may freeze us, fill the memory or make us open
//! another file.

use crate::config;
use image::{
    imageops::{self, FilterType},
    ImageFormat, ImageReader, Limits, RgbaImage,
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{self, ImageHrefResolver, ImageKind},
};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::{
    cell::RefCell, collections::HashSet, io::Cursor, path::Path, path::PathBuf, sync::mpsc, thread,
    time::Duration,
};

/// A square picture, with its colours multiplied by their opacity.
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Largest icon file read.
pub const MAX_FILE: u64 = 4 << 20;
/// Longest side of a picture we decode. A square one this size takes 16 MB.
const MAX_SIDE: u32 = 2048;
/// Real icons take a few milliseconds.
const DEADLINE: Duration = Duration::from_millis(500);
/// Room for deeply nested drawings. Running out would end the whole program.
const STACK: usize = 64 << 20;

thread_local! {
    /// Icons that missed the deadline, so each can only ever hold up one thread.
    static SLOW: RefCell<HashSet<PathBuf>> = RefCell::default();
}

/// Reads a PNG or SVG and fits it into a square of `side` pixels.
/// shortcut: a thread that misses the deadline runs until it is done, which can take hours for a drawing made
/// to be slow. Draw in a child process if users meet one.
pub fn load(path: &Path, side: u32) -> Option<Pixels> {
    if SLOW.with_borrow(|slow| slow.contains(path)) {
        return None;
    }
    let data = config::read(path, MAX_FILE).ok()?;
    let svg = path.extension().is_some_and(|kind| kind == "svg");
    let (send, receive) = mpsc::channel();
    let draw = move || send.send(if svg { draw_svg(&data, side) } else { draw_png(&data, side) });
    thread::Builder::new().stack_size(STACK).spawn(draw).ok()?;
    match receive.recv_timeout(DEADLINE) {
        Ok(pixels) => pixels,
        Err(_) => {
            SLOW.with_borrow_mut(|slow| slow.insert(path.to_owned()));
            None
        }
    }
}

fn draw_svg(data: &[u8], side: u32) -> Option<Pixels> {
    let options = usvg::Options {
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, data, _| {
                let picture = ImageReader::new(Cursor::new(&data[..])).with_guessed_format().ok()?;
                let format = picture.format()?;
                let (width, height) = picture.into_dimensions().ok()?;
                match format {
                    _ if width.max(height) > MAX_SIDE => None,
                    ImageFormat::Png => Some(ImageKind::PNG(data)),
                    ImageFormat::Jpeg => Some(ImageKind::JPEG(data)),
                    _ => None,
                }
            }),
            // The default opens any file the drawing names.
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    // Not `from_data`, which also unpacks compressed drawings to any size.
    let drawing = usvg::Tree::from_str(std::str::from_utf8(data).ok()?, &options).ok()?;
    let (width, height) = (drawing.size().width(), drawing.size().height());
    let scale = side as f32 / width.max(height);
    let middle = |length: f32| (side as f32 - length * scale) / 2.0;
    let place = Transform::from_row(scale, 0.0, 0.0, scale, middle(width), middle(height));
    let mut square = Pixmap::new(side, side)?;
    resvg::render(&drawing, place, &mut square.as_mut());
    Some(Pixels::clone_from_slice(square.data(), side, side))
}

fn draw_png(data: &[u8], side: u32) -> Option<Pixels> {
    let mut reader = ImageReader::with_format(Cursor::new(data), ImageFormat::Png);
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    reader.limits(limits);
    let mut picture = reader.decode().ok()?.into_rgba8();
    // Before resizing, so clear pixels do not darken the edges.
    for pixel in picture.pixels_mut() {
        let opacity = u16::from(pixel[3]);
        for colour in &mut pixel.0[..3] {
            *colour = (u16::from(*colour) * opacity / 255) as u8;
        }
    }
    let scale = side as f32 / picture.width().max(picture.height()) as f32;
    let fit = |length: u32| ((length as f32 * scale).round() as u32).clamp(1, side);
    let (width, height) = (fit(picture.width()), fit(picture.height()));
    let picture = imageops::resize(&picture, width, height, FilterType::Triangle);
    let mut square = RgbaImage::new(side, side);
    imageops::replace(&mut square, &picture, ((side - width) / 2).into(), ((side - height) / 2).into());
    Some(Pixels::clone_from_slice(square.as_raw().as_slice(), side, side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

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
        let pixels = load(&path, 40)?;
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
        assert_eq!(seen("a.svg", &embedded(&png(MAX_SIDE + 1, 1))), Some([CLEAR; 3]), "too large");
    }

    #[test]
    fn oversized_and_broken_files_are_refused() {
        assert_eq!(seen("a.png", &png(MAX_SIDE + 1, 1)), None);
        assert_eq!(seen("a.png", b"not a picture"), None);
        assert_eq!(seen("a.svg", &[0x1f, 0x8b, 8, 0]), None, "compressed");
        assert_eq!(seen("a.svg", " ".repeat(MAX_FILE as usize + 1).as_bytes()), None);
    }

    #[test]
    fn a_slow_drawing_is_given_up_once_and_for_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slow.svg");
        let filter = r##"<filter id="f"><feTurbulence baseFrequency="0.1" numOctaves="3000000"/></filter>"##;
        let drawing = svg(&format!(r##"{filter}<rect width="20" height="10" filter="url(#f)"/>"##));
        fs::write(&path, drawing).unwrap();
        let start = Instant::now();
        assert!(load(&path, 40).is_none() && start.elapsed() >= DEADLINE);
        let start = Instant::now();
        assert!(load(&path, 40).is_none() && start.elapsed() < DEADLINE / 5, "not tried again");
    }

    #[test]
    fn deep_nesting_does_not_end_the_program() {
        for (open, close) in
            [("<g>", "</g>"), (r#"<g opacity="0.9">"#, "</g>"), ("<svg>", "</svg>"), ("<a>", "</a>")]
        {
            for depth in [900, 100_000] {
                let inside = [&open.repeat(depth), r#"<rect width="9" height="9"/>"#, &close.repeat(depth)];
                seen("a.svg", &svg(&inside.concat()));
            }
        }
    }
}
