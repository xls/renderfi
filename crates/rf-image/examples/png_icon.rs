//! Check, flatten and scale an app icon (a PNG file). The phone build
//! scripts use it (scripts/build_ios.sh for RF_IOS_ICON,
//! scripts/build_android.sh for RF_ANDROID_ICON), so the result is the same
//! on every computer.
//!
//!   cargo run --release -p rf-image --example png_icon -- info <in.png>
//!
//! prints `<width> <height> <alpha>`. The alpha word is `none` (the file has
//! no alpha channel), `opaque` (it has one, but every pixel is opaque) or
//! `transparent` (some pixels are not opaque).
//!
//!   cargo run --release -p rf-image --example png_icon -- scale <in.png> [--background <#rrggbb>] <size> <out.png> [<size> <out.png> ...]
//!
//! writes the image at each size (`size x size` pixels). The image must be
//! square and at least as large as each size: it is only made smaller (with
//! rf-image's area filter). With `--background` each pixel is put on that
//! colour, so the files have no alpha channel. Opaque images are written as
//! RGB, others as RGBA.

use rf_image::{EncodeOptions, EncoderProvider, ImageBuf, encoders::PngEncoder};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("png_icon: {e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = "usage: png_icon info <in.png> | png_icon scale <in.png> [--background <#rrggbb>] <size> <out.png> ...";

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("info") if args.len() == 2 => {
            let bytes = read(&args[1])?;
            let image = decode(&args[1], &bytes)?;
            println!("{} {} {}", image.width(), image.height(), alpha_word(&bytes, &image)?);
            Ok(())
        }
        Some("scale") if args.len() >= 2 => {
            let input = &args[1];
            let mut rest = &args[2..];
            let mut background = None;
            if rest.first().map(String::as_str) == Some("--background") {
                let value = rest.get(1).ok_or("--background needs a colour (#rrggbb)")?;
                background = Some(parse_color(value)?);
                rest = &rest[2..];
            }
            if rest.is_empty() || !rest.len().is_multiple_of(2) {
                return Err(USAGE.into());
            }
            let image = decode(input, &read(input)?)?;
            for pair in rest.chunks(2) {
                let size: u32 = pair[0].parse().map_err(|_| format!("{}: not a size", pair[0]))?;
                let out = scale(&image, size, background).map_err(|e| format!("{input}: {e}"))?;
                let mut bytes = Vec::new();
                PngEncoder.encode(&out, &EncodeOptions::default(), &mut bytes).map_err(|e| format!("{}: {e}", pair[1]))?;
                std::fs::write(&pair[1], bytes).map_err(|e| format!("{}: {e}", pair[1]))?;
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn decode(path: &str, bytes: &[u8]) -> Result<ImageBuf, String> {
    if !bytes.starts_with(&rf_image::png::SIGNATURE) {
        return Err(format!("{path}: not a PNG file"));
    }
    rf_image::png::decode(bytes).map_err(|e| format!("{path}: {e}"))
}

/// `none`, `opaque` or `transparent` (see the top of the file).
fn alpha_word(bytes: &[u8], image: &ImageBuf) -> Result<&'static str, String> {
    if !has_alpha_channel(bytes)? {
        return Ok("none");
    }
    Ok(if image.pixels().iter().all(|p| p >> 24 == 0xFF) { "opaque" } else { "transparent" })
}

/// Whether the PNG file has an alpha channel: a colour type with alpha
/// (grey with alpha, RGBA) or a `tRNS` chunk.
fn has_alpha_channel(bytes: &[u8]) -> Result<bool, String> {
    let mut at = rf_image::png::SIGNATURE.len();
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = &bytes[at + 4..at + 8];
        let data = bytes.get(at + 8..at + 8 + len).ok_or("a PNG chunk is cut off")?;
        match kind {
            b"IHDR" => {
                let color_type = *data.get(9).ok_or("a short IHDR chunk")?;
                if color_type == 4 || color_type == 6 {
                    return Ok(true);
                }
            }
            b"tRNS" => return Ok(true),
            b"IDAT" | b"IEND" => return Ok(false),
            _ => {}
        }
        at += 12 + len;
    }
    Ok(false)
}

/// `#rrggbb` (the `#` may be left out) as 0xRRGGBB.
fn parse_color(text: &str) -> Result<u32, String> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 {
        return Err(format!("{text}: not a colour (#rrggbb)"));
    }
    u32::from_str_radix(hex, 16).map_err(|_| format!("{text}: not a colour (#rrggbb)"))
}

/// The square `image` at `size x size`, put on `background` when given.
fn scale(image: &ImageBuf, size: u32, background: Option<u32>) -> Result<ImageBuf, String> {
    let (w, h) = (image.width(), image.height());
    if w != h {
        return Err(format!("the image is {w} x {h}; an icon must be square"));
    }
    if size == 0 || size > w {
        return Err(format!("the image is {w} x {h}; it must be at least {size} x {size}"));
    }
    let mut out = rf_image::resize::downscale(image, size, size);
    if let Some(bg) = background {
        for p in out.pixels_mut() {
            *p = flatten(*p, bg);
        }
    }
    Ok(out)
}

/// A premultiplied 0xAARRGGBB pixel put on the opaque colour 0xRRGGBB.
fn flatten(p: u32, bg: u32) -> u32 {
    let a = p >> 24;
    let mut out = 0xFF00_0000;
    for shift in [0, 8, 16] {
        let c = (p >> shift) & 0xFF;
        let b = (bg >> shift) & 0xFF;
        out |= (c + (b * (255 - a) + 127) / 255).min(255) << shift;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(image: &ImageBuf) -> Vec<u8> {
        let mut bytes = Vec::new();
        PngEncoder.encode(image, &EncodeOptions::default(), &mut bytes).unwrap();
        bytes
    }

    fn solid(size: u32, pixel: u32) -> ImageBuf {
        ImageBuf::new(size, size, vec![pixel; (size * size) as usize]).unwrap()
    }

    #[test]
    fn info_tells_the_alpha_channel() {
        let opaque = solid(4, 0xFF10_2030);
        assert_eq!(alpha_word(&png(&opaque), &opaque).unwrap(), "none");
        // half transparent red, premultiplied
        let clear = solid(4, 0x8080_0000);
        assert_eq!(alpha_word(&png(&clear), &clear).unwrap(), "transparent");
    }

    #[test]
    fn scale_makes_each_android_size() {
        let image = solid(192, 0xFF33_6699);
        for size in [48, 72, 96, 144, 192] {
            let out = scale(&image, size, None).unwrap();
            assert_eq!((out.width(), out.height()), (size, size));
            assert!(out.pixels().iter().all(|&p| p == 0xFF33_6699));
        }
    }

    #[test]
    fn scale_refuses_bad_shapes() {
        let wide = ImageBuf::new(8, 4, vec![0xFF00_0000; 32]).unwrap();
        assert!(scale(&wide, 4, None).unwrap_err().contains("square"));
        assert!(scale(&solid(48, 0xFF00_0000), 72, None).unwrap_err().contains("at least 72"));
    }

    #[test]
    fn background_removes_the_alpha_channel() {
        // half transparent red on white is pink, with no alpha channel
        let out = scale(&solid(4, 0x8080_0000), 2, Some(0xFF_FFFF)).unwrap();
        assert!(out.pixels().iter().all(|&p| p == 0xFFFF_7F7F), "{:08x}", out.pixels()[0]);
        assert_eq!(alpha_word(&png(&out), &out).unwrap(), "none");
        assert_eq!(flatten(0x0000_0000, 0x12_3456), 0xFF12_3456);
        assert_eq!(flatten(0xFFAB_CDEF, 0x12_3456), 0xFFAB_CDEF);
    }

    #[test]
    fn colours_parse() {
        assert_eq!(parse_color("#ffffff").unwrap(), 0xFF_FFFF);
        assert_eq!(parse_color("000000").unwrap(), 0);
        assert!(parse_color("white").is_err());
    }
}
