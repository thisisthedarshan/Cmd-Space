//! Reads app icons. They come from other programs, so none may freeze us, fill the memory, end this program
//! or make us open another file. A copy of this program with strict limits draws each one.

use crate::{config, platform};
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
    io::{self, Cursor, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

/// A square picture, with its colours multiplied by their opacity.
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// The command that makes this program draw one icon.
pub const DRAW: &str = "draw-icon";
/// Largest icon file read.
pub const MAX_FILE: u64 = 4 << 20;
/// Longest side of a picture we decode. A square one this size takes 16 MB.
const MAX_SIDE: u32 = 2048;
/// Real icons take a few milliseconds. Endless ones run out of processor time first, so this is only
/// reached when the computer is very busy.
const DEADLINE: Duration = Duration::from_secs(3);

/// Reads a PNG or SVG and fits it into a square of `side` pixels.
/// `program` is this program, except in tests.
pub fn load(program: &Path, path: &Path, side: u32) -> Option<Pixels> {
    let data = config::read(path, MAX_FILE).ok()?;
    let mut child = Command::new(program)
        .args([DRAW, &side.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (mut input, mut output) = (child.stdin.take()?, child.stdout.take()?);
    let (send, receive) = mpsc::channel();
    let mut pixels = Pixels::new(side, side);
    thread::spawn(move || -> io::Result<()> {
        input.write_all(&data)?;
        drop(input);
        output.read_exact(pixels.make_mut_bytes())?;
        let _ = send.send(pixels);
        Ok(())
    });
    let pixels = receive.recv_timeout(DEADLINE).ok();
    // Also ends the thread, whose pipes close.
    let _ = child.kill();
    let _ = child.wait();
    pixels
}

/// What the copy does: reads a file from its input and writes the pixels to its output.
pub fn draw(side: u32) -> io::Result<()> {
    platform::limit_this_process()?;
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data)?;
    let png = data.starts_with(b"\x89PNG");
    let pixels = if png { draw_png(&data, side) } else { draw_svg(&data, side) };
    let pixels = pixels.ok_or(io::ErrorKind::InvalidData)?;
    io::stdout().write_all(&pixels)
}

fn draw_svg(data: &[u8], side: u32) -> Option<Vec<u8>> {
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
    Some(square.take())
}

fn draw_png(data: &[u8], side: u32) -> Option<Vec<u8>> {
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
    Some(square.into_raw())
}
