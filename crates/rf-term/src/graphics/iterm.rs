//! iTerm2 inline images: `OSC 1337 ; File=key=value;... : base64 ST`
//! (<https://iterm2.com/documentation-images.html>), and the multipart
//! form (`MultipartFile=...`, `FilePart=...`, `FileEnd`).

use super::base64;

/// A width or height asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Extent {
    /// `auto` (or missing): from the image.
    #[default]
    Auto,
    /// `N`: cells.
    Cells(f32),
    /// `Npx`.
    Pixels(f32),
    /// `N%` of the terminal's width or height.
    Percent(f32),
}

impl Extent {
    fn parse(v: &str) -> Extent {
        let num = |s: &str| s.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0);
        if v == "auto" {
            Extent::Auto
        } else if let Some(n) = v.strip_suffix("px").and_then(num) {
            Extent::Pixels(n)
        } else if let Some(n) = v.strip_suffix('%').and_then(num) {
            Extent::Percent(n)
        } else {
            num(v).map_or(Extent::Auto, Extent::Cells)
        }
    }

    /// In device pixels: `cell` is the cell size, `whole` the terminal size.
    fn px(self, cell: f32, whole: f32) -> Option<f32> {
        match self {
            Extent::Auto => None,
            Extent::Cells(n) => Some(n * cell),
            Extent::Pixels(n) => Some(n),
            Extent::Percent(n) => Some(n / 100.0 * whole),
        }
        .filter(|v| *v >= 1.0)
    }
}

/// The arguments of a `File=` or `MultipartFile=` command.
#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    /// The file name (decoded from base64), for formats known by extension.
    pub name: Option<String>,
    pub size: usize,
    pub width: Extent,
    pub height: Extent,
    pub preserve_aspect: bool,
    /// Shown in the terminal (else it is a download, which is ignored).
    pub inline: bool,
    /// `doNotMoveCursor=1`.
    pub no_move: bool,
}

impl Default for Args {
    fn default() -> Self {
        Args { name: None, size: 0, width: Extent::Auto, height: Extent::Auto, preserve_aspect: true, inline: false, no_move: false }
    }
}

/// Read the arguments from the OSC parts after `1337`: the first part
/// starts with `File=` (or `MultipartFile=`), the last may end with ':'.
pub fn parse_args(parts: &[&[u8]]) -> Args {
    let mut a = Args::default();
    for (i, part) in parts.iter().enumerate() {
        let mut p = *part;
        if i == 0 {
            let Some(eq) = p.iter().position(|&b| b == b'=') else { continue };
            p = &p[eq + 1..];
        }
        let p = p.strip_suffix(b":").unwrap_or(p);
        let Ok(s) = std::str::from_utf8(p) else { continue };
        let Some((k, v)) = s.split_once('=') else { continue };
        match k {
            "name" => a.name = base64::decode(v.as_bytes(), 4096).and_then(|b| String::from_utf8(b).ok()),
            "size" => a.size = v.parse().unwrap_or(0),
            "width" => a.width = Extent::parse(v),
            "height" => a.height = Extent::parse(v),
            "preserveAspectRatio" => a.preserve_aspect = v != "0",
            "inline" => a.inline = v == "1",
            "doNotMoveCursor" => a.no_move = v == "1",
            _ => {}
        }
    }
    a
}

/// The size to show an image of `natural` pixels, in device pixels.
/// `cell` is the cell size and `screen` the terminal size in device pixels.
/// An image with no size given is shown at its natural size, made smaller
/// to fit the terminal's width.
pub fn display_size(a: &Args, natural: (u32, u32), cell: (f32, f32), screen: (f32, f32)) -> (f32, f32) {
    let (iw, ih) = (natural.0 as f32, natural.1 as f32);
    let w = a.width.px(cell.0, screen.0);
    let h = a.height.px(cell.1, screen.1);
    let (w, h) = match (w, h) {
        (None, None) => {
            let k = (screen.0 / iw).min(1.0);
            (iw * k, ih * k)
        }
        (Some(w), None) => (w, if a.preserve_aspect { ih * w / iw } else { ih }),
        (None, Some(h)) => (if a.preserve_aspect { iw * h / ih } else { iw }, h),
        (Some(w), Some(h)) if a.preserve_aspect => {
            let k = (w / iw).min(h / ih);
            (iw * k, ih * k)
        }
        (Some(w), Some(h)) => (w, h),
    };
    (w.max(1.0), h.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        // name is base64 of "photo.tga"
        let parts: [&[u8]; 5] = [b"File=name=cGhvdG8udGdh", b"size=123", b"width=10", b"height=50%", b"inline=1:"];
        let a = parse_args(&parts);
        assert_eq!(a.name.as_deref(), Some("photo.tga"));
        assert_eq!(a.size, 123);
        assert_eq!((a.width, a.height), (Extent::Cells(10.0), Extent::Percent(50.0)));
        assert!(a.inline);
        let a = parse_args(&[b"File=inline=1", b"width=200px", b"height=auto", b"preserveAspectRatio=0:"]);
        assert!(a.inline && !a.preserve_aspect);
        assert_eq!((a.width, a.height), (Extent::Pixels(200.0), Extent::Auto));
        assert_eq!(parse_args(&[b"File=width=25%:"]).width, Extent::Percent(25.0));
    }

    #[test]
    fn sizes() {
        let cell = (10.0, 20.0);
        let screen = (800.0, 600.0);
        let size = |w: &[u8], h: &[u8], keep: bool| {
            let mut a = parse_args(&[b"File=inline=1", w, h]);
            a.preserve_aspect = keep;
            display_size(&a, (400, 200), cell, screen)
        };
        // natural size, and too wide for the screen
        assert_eq!(size(b"x=1", b"y=1", true), (400.0, 200.0));
        let a = Args { inline: true, ..Default::default() };
        assert_eq!(display_size(&a, (1600, 400), cell, screen), (800.0, 200.0));
        // cells, pixels, percent; the other side keeps the aspect ratio
        assert_eq!(size(b"width=20", b"height=auto", true), (200.0, 100.0));
        assert_eq!(size(b"width=auto", b"height=50px", true), (100.0, 50.0));
        assert_eq!(size(b"width=50%", b"y=1", true), (400.0, 200.0));
        // both: fit inside, or stretch without preserveAspectRatio
        assert_eq!(size(b"width=40", b"height=5", true), (200.0, 100.0));
        assert_eq!(size(b"width=40", b"height=5", false), (400.0, 100.0));
    }
}
