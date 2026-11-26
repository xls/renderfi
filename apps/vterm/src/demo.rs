//! Canned program output for the headless example and the tests: what a
//! shell session with colors, `ls --color`, a box-drawing table, wide
//! characters and a vim-like full-screen program sends to a terminal.

/// A shell session on the primary screen.
pub fn shell_session() -> Vec<u8> {
    let mut s = String::new();
    let prompt = "\x1b]0;user@host: ~/src\x07\x1b[1;32muser@host\x1b[0m:\x1b[1;34m~/src\x1b[0m$ ";
    s += prompt;
    s += "ls --color\r\n";
    // ls --color: directories bold blue, executables bold green, links cyan, archives bold red
    s += "\x1b[0m\x1b[01;34mcrates\x1b[0m  \x1b[01;34mdocs\x1b[0m  \x1b[01;32mbuild.sh\x1b[0m  Cargo.toml  \x1b[01;36mlatest\x1b[0m  \x1b[01;31mrelease.tar.gz\x1b[0m  README.md  \x1b[30;42mshared\x1b[0m\r\n";
    s += prompt;
    s += "./colors\r\n";
    // the 16 colors as backgrounds
    for i in 0..16 {
        let code = if i < 8 { 40 + i } else { 100 + i - 8 };
        s += &format!("\x1b[{code}m {i:>2} ");
    }
    s += "\x1b[0m\r\n";
    // a 256-color strip and a truecolor gradient
    for i in 0..36 {
        s += &format!("\x1b[48;5;{}m  ", 16 + i * 6);
    }
    s += "\x1b[0m\r\n";
    for i in 0..72 {
        let r = (i * 255 / 71) as u8;
        s += &format!("\x1b[48;2;{r};{};{}m ", 80, 255 - r);
    }
    s += "\x1b[0m\r\n";
    s += "\x1b[1mbold\x1b[0m \x1b[2mfaint\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[7minverse\x1b[0m \x1b[9mstrike\x1b[0m \x1b[38;5;208m256-orange\x1b[0m \x1b[38;2;120;200;255mtruecolor\x1b[0m \x1b[1;31mbright-red\x1b[0m\r\n";
    s += prompt;
    s += "cat table.txt\r\n";
    s += "┌──────────┬────────┬──────────┐\r\n";
    s += "│ crate    │ lines  │ status   │\r\n";
    s += "├──────────┼────────┼──────────┤\r\n";
    s += "│ rf-term  │ \x1b[33m  2100\x1b[0m │ \x1b[32mpassing\x1b[0m  │\r\n";
    s += "│ renderfi │ \x1b[33m 30000\x1b[0m │ \x1b[32mpassing\x1b[0m  │\r\n";
    s += "└──────────┴────────┴──────────┘\r\n";
    s += prompt;
    s += "echo wide\r\n";
    s += "日本語のテキスト | 한국어 | 中文 | emoji 😀👍 | end\r\n";
    s += "1234567890123456789012345678901234567890 (columns line up)\r\n";
    s += &powerline_prompt();
    s += "\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[1;3mbold italic\x1b[0m  icons: \u{f115} folder \u{e0a0} branch \u{f489} terminal \u{f00c} ok\r\n";
    s += "╔═══╦═══╗ ┏━━━┳━━━┓ ╭───┬───╮ ▁▂▃▄▅▆▇█ ░▒▓█ ▘▝▀▖▌▞▛ ⣿⡇⠿ ┄┄┅┅ ╱╲╳\r\n";
    s += "║ a ║ b ║ ┃ c ┃ d ┃ │ e │ f │ █▉▊▋▌▍▎▏ ▙▟▜▛▚\r\n";
    s += "╚═══╩═══╝ ┗━━━┻━━━┛ ╰───┴───╯\r\n";
    s += prompt;
    s += "echo emoji\r\n";
    // sequences are one cluster in two cells: a family, flags, a skin tone, a keycap, a heart
    s += "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}|\u{1F1E9}\u{1F1EA}\u{1F1EF}\u{1F1F5}|\u{1F44D}\u{1F3FD}|1\u{FE0F}\u{20E3}|\u{2764}\u{FE0F}|\u{1F600}| caf\u{0065}\u{301} | \x1b[1mbold \x1b[3mbold italic\x1b[0m \x1b[3mitalic\x1b[0m |\r\n";
    s += "12345678901234567890 (two cells each)\r\n";
    s.into_bytes()
}

/// A Powerline prompt (agnoster-like): colored segments joined by
/// U+E0B0 arrows, then a newline.
pub fn powerline_prompt() -> String {
    let mut s = String::new();
    s += "\x1b[30;44m user \x1b[34;42m\u{e0b0}\x1b[30;42m ~/src \x1b[32;43m\u{e0b0}\x1b[30;43m \u{e0a0} main \x1b[33;49m\u{e0b0}\x1b[0m";
    s += " \x1b[36m\u{e0b6}\x1b[30;46m rust \x1b[36;49m\u{e0b4}\x1b[0m\r\n";
    s
}

/// A vim-like program: alternate screen, a status line, a scroll region,
/// colors; drawn for a `cols x rows` screen. Leaving it is [`vim_exit`].
pub fn vim_screen(cols: usize, rows: usize) -> Vec<u8> {
    let mut s = String::from("\x1b[?1049h\x1b[?1h\x1b=\x1b[H\x1b[2J");
    let code = [
        ("\x1b[35muse\x1b[0m std::io;", ""),
        ("", ""),
        ("\x1b[34m/// The entry point.\x1b[0m", ""),
        ("\x1b[35mfn\x1b[0m \x1b[33mmain\x1b[0m() {", ""),
        ("    \x1b[35mlet\x1b[0m greeting = \x1b[32m\"hello, terminal\"\x1b[0m;", ""),
        ("    println!(\x1b[32m\"{greeting}\"\x1b[0m);", ""),
        ("}", ""),
    ];
    for (i, (line, _)) in code.iter().enumerate() {
        s += &format!("\x1b[{};1H\x1b[33m{:>3} \x1b[0m{line}", i + 1, i + 1);
    }
    for y in code.len() + 1..rows - 1 {
        s += &format!("\x1b[{y};1H\x1b[34m~\x1b[0m");
    }
    // status line in inverse, message line below
    let status = format!(" src/main.rs [+]{:>w$}", "4,22  All ", w = cols.saturating_sub(17));
    s += &format!("\x1b[{};1H\x1b[7m{status}\x1b[0m", rows - 1);
    s += &format!("\x1b[{rows};1H-- INSERT --");
    // cursor back on the string, bar shape as in insert mode
    s += "\x1b[5;22H\x1b[5 q";
    s.into_bytes()
}

/// Leave the vim-like program: back to the primary screen.
pub fn vim_exit() -> Vec<u8> {
    b"\x1b[0 q\x1b[?1l\x1b>\x1b[?1049l".to_vec()
}

// ---- images ------------------------------------------------------------------

use rf_term::graphics::base64;

/// Colors at the centers of the demo images, straight 0xRRGGBB: the kitty
/// image, the iTerm2 image and the sixel image.
pub const IMAGE_COLORS: [u32; 3] = [0xE04040, 0x40C060, 0x4060E0];

/// A test picture: `rgba` bytes of a `w x h` gradient with a light frame
/// and a solid square of `center` (0xRRGGBB) in the middle.
pub fn picture(w: u32, h: u32, center: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    let (cr, cg, cb) = ((center >> 16) as u8, (center >> 8) as u8, center as u8);
    for y in 0..h {
        for x in 0..w {
            let in_center = x.abs_diff(w / 2) < w / 6 && y.abs_diff(h / 2) < h / 6;
            let frame = x < 2 || y < 2 || x + 2 >= w || y + 2 >= h;
            let p = if in_center {
                [cr, cg, cb, 255]
            } else if frame {
                [240, 240, 240, 255]
            } else {
                let (fx, fy) = (x * 255 / w.max(1), y * 255 / h.max(1));
                [(fx / 2 + cr as u32 / 2) as u8, (fy / 2 + cg as u32 / 3) as u8, ((255 - fx) / 2 + cb as u32 / 2) as u8, 255]
            };
            px.extend_from_slice(&p);
        }
    }
    px
}

/// zlib-compress `data`: greedy LZ77 matching with fixed Huffman codes.
/// Small and fast rather than tight; enough for demos, tests and benches.
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
    const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
    struct Bits {
        out: Vec<u8>,
        acc: u64,
        n: u32,
    }
    impl Bits {
        fn put(&mut self, v: u32, n: u32) {
            self.acc |= (v as u64) << self.n;
            self.n += n;
            while self.n >= 8 {
                self.out.push(self.acc as u8);
                self.acc >>= 8;
                self.n -= 8;
            }
        }
        /// A Huffman code: most significant bit first.
        fn code(&mut self, code: u32, n: u32) {
            self.put(code.reverse_bits() >> (32 - n), n);
        }
        fn symbol(&mut self, s: u32) {
            match s {
                0..=143 => self.code(0x30 + s, 8),
                144..=255 => self.code(0x190 + s - 144, 9),
                256..=279 => self.code(s - 256, 7),
                _ => self.code(0xC0 + s - 280, 8),
            }
        }
    }
    let mut b = Bits { out: Vec::with_capacity(data.len() / 2 + 64), acc: 0, n: 0 };
    b.out.extend_from_slice(&[0x78, 0x01]);
    b.put(1, 1); // the last block
    b.put(1, 2); // fixed codes
    let mut head = vec![u32::MAX; 1 << 16];
    let hash = |i: usize| ((data[i] as u32) << 16 | (data[i + 1] as u32) << 8 | data[i + 2] as u32).wrapping_mul(2_654_435_761) >> 16;
    let mut i = 0;
    while i < data.len() {
        let mut len = 0;
        let mut dist = 0;
        if i + 3 <= data.len() {
            let h = hash(i) as usize;
            let cand = head[h];
            head[h] = i as u32;
            if cand != u32::MAX && i - cand as usize <= 32768 {
                let c = cand as usize;
                let max = (data.len() - i).min(258);
                while len < max && data[c + len] == data[i + len] {
                    len += 1;
                }
                dist = i - c;
            }
        }
        if len >= 3 {
            let li = LEN_BASE.iter().rposition(|&v| v as usize <= len).unwrap_or(0);
            b.symbol(257 + li as u32);
            b.put((len - LEN_BASE[li] as usize) as u32, LEN_EXTRA[li] as u32);
            let di = DIST_BASE.iter().rposition(|&v| v as usize <= dist).unwrap_or(0);
            b.code(di as u32, 5);
            b.put((dist - DIST_BASE[di] as usize) as u32, DIST_EXTRA[di] as u32);
            // index a few positions inside the match, for later matches
            for k in (i + 1..(i + len).min(data.len().saturating_sub(2))).step_by(4) {
                head[hash(k) as usize] = k as u32;
            }
            i += len;
        } else {
            b.symbol(data[i] as u32);
            i += 1;
        }
    }
    b.symbol(256);
    if b.n > 0 {
        let pad = 8 - b.n;
        b.put(0, pad); // to a whole byte
    }
    let mut out = b.out;
    let (mut s1, mut s2) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            s1 += x as u32;
            s2 += s1;
        }
        s1 %= 65521;
        s2 %= 65521;
    }
    out.extend_from_slice(&(s2 << 16 | s1).to_be_bytes());
    out
}

/// A PNG file of `rgba` pixels (8-bit RGBA, the "Sub" row filter).
pub fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut table = [0u32; 256];
    for (n, t) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let crc = |bytes: &[u8]| !bytes.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8));
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let c = crc(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    let stride = w as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for row in rgba.chunks_exact(stride) {
        raw.push(1);
        raw.extend_from_slice(&row[..4]);
        raw.extend(row.windows(5).map(|p| p[4].wrapping_sub(p[0])));
    }
    chunk(b"IDAT", &zlib_compress(&raw));
    chunk(b"IEND", &[]);
    out
}

/// A sixel image of `rgba` pixels (colors cut to a 6x6x6 cube).
pub fn sixel(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let level = |v: u8| (v as usize * 5 + 127) / 255;
    let index: Vec<usize> = rgba.as_chunks::<4>().0.iter().map(|p| level(p[0]) * 36 + level(p[1]) * 6 + level(p[2])).collect();
    let mut s = format!("\x1bP0;1;0q\"1;1;{w};{h}");
    for i in 0..216 {
        let pct = |l: usize| l * 100 / 5;
        s += &format!("#{i};2;{};{};{}", pct(i / 36), pct(i / 6 % 6), pct(i % 6));
    }
    for band in (0..h).step_by(6) {
        let mut used: Vec<usize> = (band..(band + 6).min(h)).flat_map(|y| index[y * w..(y + 1) * w].iter().copied()).collect();
        used.sort_unstable();
        used.dedup();
        for (k, &c) in used.iter().enumerate() {
            s += &format!("#{c}");
            let sixel_at = |x: usize| (0..6).filter(|&r| band + r < h && index[(band + r) * w + x] == c).fold(0u8, |a, r| a | 1 << r);
            let mut x = 0;
            while x < w {
                let v = sixel_at(x);
                let mut n = 1;
                while x + n < w && sixel_at(x + n) == v {
                    n += 1;
                }
                let ch = (b'?' + v) as char;
                if n > 3 {
                    s += &format!("!{n}{ch}");
                } else {
                    s.extend(std::iter::repeat_n(ch, n));
                }
                x += n;
            }
            if k + 1 < used.len() {
                s.push('$');
            }
        }
        s.push('-');
    }
    s += "\x1b\\";
    s.into_bytes()
}

/// A kitty graphics command sending `data` in chunks of 4096 base64
/// characters, as kitty's `icat` does.
pub fn kitty_chunks(keys: &str, data: &[u8]) -> Vec<u8> {
    let b64 = base64::encode(data);
    let chunks: Vec<&[u8]> = b64.as_bytes().chunks(4096).collect();
    let mut out = Vec::with_capacity(b64.len() + chunks.len() * 16);
    for (i, c) in chunks.iter().enumerate() {
        let more = (i + 1 < chunks.len()) as u8;
        if i == 0 {
            out.extend_from_slice(format!("\x1b_G{keys},m={more};").as_bytes());
        } else {
            out.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
        }
        out.extend_from_slice(c);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// An iTerm2 inline image (OSC 1337) with more arguments such as `width=20`.
pub fn iterm_image(args: &str, file: &[u8]) -> Vec<u8> {
    format!("\x1b]1337;File=size={};{args};inline=1:{}\x07", file.len(), base64::encode(file)).into_bytes()
}

/// A shell session that shows one image per protocol: a kitty PNG, an
/// iTerm2 image 20 cells wide and a sixel image, each `w x h` pixels with
/// an [`IMAGE_COLORS`] square in the middle; then a kitty image under a
/// line of text.
pub fn images_session(w: u32, h: u32) -> Vec<u8> {
    let prompt = "\x1b[1;32muser@host\x1b[0m:\x1b[1;34m~/pics\x1b[0m$ ";
    let mut s = Vec::new();
    s.extend_from_slice(format!("{prompt}kitten icat photo.png\r\n").as_bytes());
    s.extend(kitty_chunks("a=T,f=100,q=2", &png(w, h, &picture(w, h, IMAGE_COLORS[0]))));
    s.extend_from_slice(b" <- kitty graphics (PNG, chunked)\r\n");
    s.extend_from_slice(format!("{prompt}imgcat chart.png\r\n").as_bytes());
    s.extend(iterm_image("width=20", &png(w, h, &picture(w, h, IMAGE_COLORS[1]))));
    s.extend_from_slice(b" <- iTerm2 inline image, width=20 cells\r\n");
    s.extend_from_slice(format!("{prompt}img2sixel logo.png\r\n").as_bytes());
    s.extend(sixel(w, h, &picture(w, h, IMAGE_COLORS[2])));
    s.extend_from_slice(b" <- sixel (DCS q)\r\n");
    // a stretched, zlib-compressed RGB strip under the text (z < 0)
    let strip: Vec<u8> = (0..8u32).flat_map(|y| (0..64u32).flat_map(move |x| [(x * 3) as u8, 40 + (y * 8) as u8, 140 - x as u8])).collect();
    s.extend(kitty_chunks("a=T,f=24,s=64,v=8,o=z,c=60,r=1,z=-1,C=1,q=2", &zlib_compress(&strip)));
    s.extend_from_slice(b"\x1b[1;37m text over a kitty image with z=-1 (RGB, zlib)\x1b[0m\r\n");
    s.extend_from_slice(prompt.as_bytes());
    s
}
