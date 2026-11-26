//! Image tests: the three protocols in, images and placements out.

use crate::graphics::base64::encode;
use crate::graphics::{Event, Payload, Placement, Protocol};
use crate::*;

/// A terminal with 10x20 pixel cells.
fn term(cols: usize, rows: usize) -> Terminal {
    let mut t = Terminal::new(cols, rows, 100);
    t.screen.set_cell_size_px(10.0, 20.0);
    t
}

fn placements(t: &Terminal) -> Vec<Placement> {
    t.screen.graphics().placements().to_vec()
}

/// Decoded pixels of the new images, in order.
fn new_images(t: &mut Terminal) -> Vec<rf_image::ImageBuf> {
    t.screen
        .take_image_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::New(_, p) => Some(p.decode().expect("decodes")),
            Event::Removed(_) => None,
        })
        .collect()
}

/// A zlib stream with one stored (uncompressed) deflate block.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01, 1];
    let n = data.len() as u16;
    z.extend_from_slice(&n.to_le_bytes());
    z.extend_from_slice(&(!n).to_le_bytes());
    z.extend_from_slice(data);
    z.extend_from_slice(&[0, 0, 0, 0]); // Adler-32 is not checked
    z
}

/// A kitty command.
fn kitty(keys: &str, payload: &[u8]) -> Vec<u8> {
    format!("\x1b_G{keys};{}\x1b\\", encode(payload)).into_bytes()
}

const RGBA_2X2: [u8; 16] = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 0];

#[test]
fn kitty_rgba_in_chunks_with_reply() {
    let mut t = term(20, 5);
    t.feed(b"ab");
    // the base64 split in two chunks, each a multiple of 4 characters
    let b64 = encode(&RGBA_2X2);
    let (a, b) = b64.split_at(12);
    t.feed(format!("\x1b_Ga=T,f=32,s=2,v=2,i=7,m=1;{a}\x1b\\\x1b_Gm=0;{b}\x1b\\").as_bytes());
    assert_eq!(t.screen.take_responses(), b"\x1b_Gi=7;OK\x1b\\");
    let imgs = new_images(&mut t);
    assert_eq!(imgs[0].pixels(), &[0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0]);
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.col, p.cols, p.rows, p.size), (0, 2, 1, 1, (2.0, 2.0)));
    // the cursor moved right by the image's width in cells
    assert_eq!(t.screen.cursor(), (3, 0));
}

#[test]
fn kitty_rgb_zlib_and_png() {
    let mut t = term(20, 5);
    let rgb: Vec<u8> = (0..4 * 3 * 3).map(|i| i as u8 * 7).collect();
    t.feed(&kitty("a=t,f=24,s=4,v=3,o=z,i=1", &zlib_stored(&rgb)));
    assert_eq!(t.screen.take_responses(), b"\x1b_Gi=1;OK\x1b\\");
    let img = &new_images(&mut t)[0];
    assert_eq!((img.width(), img.height()), (4, 3));
    assert_eq!(img.pixels()[1], 0xFF00_0000 | 21 << 16 | 28 << 8 | 35);
    // a=t stores only: no placement
    assert!(placements(&t).is_empty());
    // a PNG (f=100), sent zlib-compressed too; q=1 hides the OK
    let png = include_bytes!("../../rf-image/tests/data/c6d8.png");
    t.feed(&kitty("a=T,f=100,i=2,q=1,C=1", png));
    t.feed(&kitty("a=T,f=100,i=3,o=z", &zlib_stored(png)));
    assert_eq!(t.screen.take_responses(), b"\x1b_Gi=3;OK\x1b\\");
    let imgs = new_images(&mut t);
    assert_eq!(imgs.len(), 2);
    assert_eq!(imgs[0], imgs[1]);
}

#[test]
fn kitty_f100_takes_any_rf_image_format() {
    // a 3x2 QOI image: rf-image sniffs the format
    let mut qoi = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    qoi.extend_from_slice(&[0xFE, 10, 20, 30, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    let mut t = term(20, 5);
    t.feed(&kitty("a=T,f=100,i=1", &qoi));
    assert_eq!(t.screen.take_responses(), b"\x1b_Gi=1;OK\x1b\\");
    let img = &new_images(&mut t)[0];
    assert_eq!((img.width(), img.height(), img.pixels()[0]), (3, 2, 0xFF0A_141E));
}

#[test]
fn kitty_errors_and_query() {
    let mut t = term(20, 5);
    // the support query: answered, nothing stored
    t.feed(&kitty("a=q,i=31,s=1,v=1,f=24", &[0, 0, 0]));
    assert_eq!(t.screen.take_responses(), b"\x1b_Gi=31;OK\x1b\\");
    assert!(t.screen.graphics().images().is_empty());
    // too little data, a bad PNG, a missing image, an oversized image
    t.feed(&kitty("a=T,f=32,s=4,v=4,i=1", &[0; 8]));
    t.feed(&kitty("a=T,f=100,i=2", b"not a png"));
    t.feed(b"\x1b_Ga=p,i=99\x1b\\");
    t.feed(b"\x1b_Ga=T,f=32,s=100000,v=100000,i=4;AAAA\x1b\\");
    let r = String::from_utf8(t.screen.take_responses()).unwrap();
    assert!(r.contains("i=1;ENODATA") && r.contains("i=2;EBADPNG") && r.contains("i=99;ENOENT") && r.contains("i=4;EFBIG"), "{r}");
    // q=2 hides errors; no id: no reply
    t.feed(&kitty("a=T,f=32,s=4,v=4,i=1,q=2", &[0; 8]));
    t.feed(&kitty("a=T,f=32,s=4,v=4", &[0; 8]));
    assert!(t.screen.take_responses().is_empty());
}

#[test]
fn kitty_numbers_and_placements() {
    let mut t = term(40, 10);
    t.feed(&kitty("a=t,f=32,s=2,v=2,I=13", &RGBA_2X2));
    // the terminal picks the id and answers with both
    let r = String::from_utf8(t.screen.take_responses()).unwrap();
    let id: u32 = r.strip_prefix("\x1b_Gi=").and_then(|s| s.split(',').next()).and_then(|s| s.parse().ok()).expect(&r);
    assert!(r.ends_with(&format!("i={id},I=13;OK\x1b\\")));
    // put by number: scaled to 4x2 cells, a source rectangle, an offset, a z-index, no cursor move
    t.feed(b"\x1b[3;5H\x1b_Ga=p,I=13,p=1,c=4,r=2,x=1,y=0,w=1,h=2,X=3,Y=4,z=-5,C=1\x1b\\");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.col, p.cols, p.rows, p.id), (2, 4, 4, 2, 1));
    assert_eq!((p.src, p.offset, p.size, p.z), ([1, 0, 1, 2], (3, 4), (40.0, 40.0), -5));
    assert_eq!(t.screen.cursor(), (4, 2));
    // the same placement id replaces it; another id adds one
    t.feed(b"\x1b_Ga=p,I=13,p=1,c=2\x1b\\\x1b_Ga=p,I=13,p=2\x1b\\");
    assert_eq!(placements(&t).len(), 2);
    // only c given: rows follow the aspect ratio (2x2 px image, 20x20 px cells -> 2 cols, 1 row)
    let p1 = placements(&t).into_iter().find(|p| p.id == 1).unwrap();
    assert_eq!((p1.cols, p1.rows, p1.size), (2, 1, (20.0, 20.0)));
}

#[test]
fn kitty_delete() {
    let mut t = term(40, 10);
    t.feed(&kitty("a=t,f=32,s=2,v=2,i=1", &RGBA_2X2));
    t.feed(&kitty("a=t,f=32,s=2,v=2,i=2", &RGBA_2X2));
    t.take_responses_for_test();
    let put = |t: &mut Terminal, row: usize, col: usize, id: u32, z: i32| {
        t.feed(format!("\x1b[{};{}H\x1b_Ga=p,i={id},z={z},C=1\x1b\\", row + 1, col + 1).as_bytes());
    };
    put(&mut t, 0, 0, 1, 0);
    put(&mut t, 1, 5, 1, 3);
    put(&mut t, 2, 9, 2, 0);
    put(&mut t, 3, 2, 2, 7);
    assert_eq!(placements(&t).len(), 4);
    // at a cell (1-based x, y)
    t.feed(b"\x1b_Ga=d,d=p,x=6,y=2\x1b\\");
    assert_eq!(placements(&t).len(), 3);
    // by z-index
    t.feed(b"\x1b_Ga=d,d=z,z=7\x1b\\");
    assert_eq!(placements(&t).len(), 2);
    // in a column
    t.feed(b"\x1b_Ga=d,d=x,x=10\x1b\\");
    assert_eq!(placements(&t).len(), 1);
    // by id, keeping the data; then by id with the data
    t.feed(b"\x1b_Ga=d,d=i,i=1\x1b\\");
    assert!(placements(&t).is_empty());
    assert_eq!(t.screen.graphics().images().len(), 2);
    t.feed(b"\x1b_Ga=d,d=I,i=1\x1b\\");
    assert_eq!(t.screen.graphics().images().len(), 1);
    // at the cursor, then everything with the data (d=A frees unplaced... placed ones)
    put(&mut t, 4, 4, 2, 0);
    put(&mut t, 5, 5, 2, 0);
    t.feed(b"\x1b[5;5H\x1b_Ga=d,d=c\x1b\\");
    assert_eq!(placements(&t).len(), 1);
    t.feed(b"\x1b_Ga=d,d=A\x1b\\");
    assert!(placements(&t).is_empty() && t.screen.graphics().images().is_empty());
    let removed = t.screen.take_image_events().iter().filter(|e| matches!(e, Event::Removed(_))).count();
    assert_eq!(removed, 2);
}

impl Terminal {
    fn take_responses_for_test(&mut self) {
        self.screen.take_responses();
    }
}

#[test]
fn kitty_cursor_moves_and_scrolls() {
    let mut t = term(10, 4);
    t.feed(b"\x1b[3;1H");
    // 30x50 px: 3 cols, 3 rows; placed on row 2 of 4 -> the screen scrolls by 1
    let rgb = vec![0u8; 30 * 50 * 3];
    t.feed(&kitty("a=T,f=24,s=30,v=50,i=1,q=2", &rgb));
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cols, p.rows), (1, 3, 3));
    assert_eq!(t.screen.cursor(), (3, 3));
}

#[test]
fn placements_scroll_into_history_and_out() {
    let mut t = Terminal::new(10, 4, 3);
    t.screen.set_cell_size_px(10.0, 20.0);
    t.feed(&kitty("a=T,f=24,s=10,v=40,i=1,q=2,C=1", &[0; 10 * 40 * 3]));
    assert_eq!(placements(&t)[0].row, 0);
    t.feed(b"\x1b[4;1H\n\n");
    assert_eq!(placements(&t)[0].row, -2);
    // the view scrolled back sees it
    t.screen.scroll_view(2);
    assert_eq!(t.screen.view_offset(), 2);
    t.screen.reset_view();
    // 3 lines of history: its first row leaves the scrollback, the second still shows
    t.feed(b"\n\n");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cut_top), (-4, 1));
    t.feed(b"\n");
    assert!(placements(&t).is_empty());
}

#[test]
fn scroll_regions_move_and_cut() {
    let mut t = term(10, 6);
    // a region of rows 2..5 (1-based); an image of 2 rows at row 3
    t.feed(b"\x1b[2;5r\x1b[3;1H");
    t.feed(&kitty("a=T,f=24,s=10,v=40,i=1,q=2,C=1", &[0; 10 * 40 * 3]));
    t.feed(b"\x1b[5;1H\n");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cut_top), (1, 0));
    t.feed(b"\n");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cut_top), (0, 1));
    t.feed(b"\n");
    assert!(placements(&t).is_empty(), "left the region");
    // insert lines push an image down and cut it at the region's bottom
    t.feed(b"\x1b[r\x1b[4;1H");
    t.feed(&kitty("a=T,f=24,s=10,v=40,i=1,q=2,C=1", &[0; 10 * 40 * 3]));
    t.feed(b"\x1b[2;1H\x1b[1L");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cut_bottom), (4, 0));
    t.feed(b"\x1b[1L");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.cut_bottom), (5, 1));
    // delete lines move it back up
    t.feed(b"\x1b[2;1H\x1b[2M");
    assert_eq!(placements(&t)[0].row, 3);
}

#[test]
fn erase_rules() {
    let mut t = term(20, 6);
    let sixel = b"\x1bPq#1;2;100;0;0!10~\x1b\\";
    let kitty_img = kitty("a=T,f=24,s=10,v=20,i=1,q=2,C=1", &[0; 10 * 20 * 3]);
    // a sixel on row 1 and a kitty image on row 3
    t.feed(b"\x1b[2;1H");
    t.feed(sixel);
    t.feed(b"\x1b[4;1H");
    t.feed(&kitty_img);
    assert_eq!(placements(&t).len(), 2);
    // erasing the line under the sixel removes it; kitty images stay
    t.feed(b"\x1b[2;1H\x1b[2K\x1b[4;1H\x1b[2K");
    let ps = placements(&t);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].protocol, Protocol::Kitty);
    // a partial erase leaves a sixel alone
    t.feed(b"\x1b[2;1H");
    t.feed(sixel);
    t.feed(b"\x1b[2;5H\x1b[K");
    assert_eq!(placements(&t).len(), 2);
    // erase below: sixels after the cursor go
    t.feed(b"\x1b[1;1H\x1b[J");
    assert_eq!(placements(&t).len(), 1);
    // clear screen: all go
    t.feed(b"\x1b[2J");
    assert!(placements(&t).is_empty());
    // the image data stays for kitty (it may be put again)
    assert!(t.screen.graphics().by_id(1).is_some());
}

#[test]
fn alternate_screen_has_its_own_images() {
    let mut t = term(20, 6);
    t.feed(&kitty("a=T,f=24,s=10,v=20,i=1,q=2", &[0; 10 * 20 * 3]));
    t.feed(b"\x1b[?1049h");
    assert!(placements(&t).is_empty());
    assert!(t.screen.graphics().by_id(1).is_none());
    t.feed(&kitty("a=T,f=24,s=10,v=20,i=1,q=2", &[0; 10 * 20 * 3]));
    assert_eq!(placements(&t).len(), 1);
    t.feed(b"\x1b[?1049l");
    assert_eq!(placements(&t).len(), 1);
    assert_eq!(t.screen.graphics().images().len(), 1);
    // RIS removes everything
    t.feed(b"\x1bc");
    assert!(placements(&t).is_empty() && t.screen.graphics().images().is_empty());
}

#[test]
fn budget_drops_the_oldest() {
    let mut t = term(20, 6);
    t.screen.set_image_budget(3 * 10 * 10 * 4);
    for i in 1..=5 {
        t.feed(&kitty(&format!("a=t,f=24,s=10,v=10,i={i},q=2"), &[0; 300]));
    }
    let ids: Vec<u32> = t.screen.graphics().images().iter().map(|i| i.id).collect();
    assert_eq!(ids, [3, 4, 5]);
}

#[test]
fn sixel_image_and_cursor() {
    let mut t = term(20, 6);
    t.feed(b"ab\x1bP0;1;0q\"1;1;15;25#1;2;0;0;100!15~-!15~-!15~-!15~-!15@\x1b\\");
    let p = &placements(&t)[0];
    assert_eq!((p.row, p.col, p.cols, p.rows, p.size, p.protocol), (0, 2, 2, 2, (15.0, 25.0), Protocol::Sixel));
    // the cursor goes under the image, in the same column
    assert_eq!(t.screen.cursor(), (2, 2));
    let img = &new_images(&mut t)[0];
    assert_eq!((img.width(), img.height()), (15, 25));
    assert_eq!(img.pixels()[0], 0xFF00_00FF);
    // DECSDM: at the top left, the cursor stays
    t.feed(b"\x1b[?80h\x1bPq#1~\x1b\\");
    assert_eq!(placements(&t)[1].row, 0);
    assert_eq!(placements(&t)[1].col, 0);
    assert_eq!(t.screen.cursor(), (2, 2));
}

#[test]
fn iterm_inline_images() {
    let mut t = term(40, 10);
    let png = include_bytes!("../../rf-image/tests/data/c6d8.png");
    let (w, h) = crate::graphics::probe(png, None).unwrap();
    // natural size, ended with BEL
    t.feed(format!("\x1b]1337;File=inline=1;size={}:{}\x07", png.len(), encode(png)).as_bytes());
    let p = &placements(&t)[0];
    assert_eq!((p.size, p.protocol), ((w as f32, h as f32), Protocol::Iterm));
    // 10 cells wide, aspect kept; ended with ST, split across feeds
    let seq = format!("\x1b]1337;File=name={};width=10;inline=1:{}\x1b\\", encode(b"x.png"), encode(png));
    let (a, b) = seq.as_bytes().split_at(seq.len() / 2);
    t.feed(a);
    t.feed(b);
    let p = &placements(&t)[1];
    assert_eq!(p.size, (100.0, 100.0 * h as f32 / w as f32));
    assert_eq!(p.cols, 10);
    // 50% of the height (10 rows x 20 px), pixels, multipart
    t.feed(format!("\x1b]1337;File=height=50%;width=30px;preserveAspectRatio=0;inline=1:{}\x07", encode(png)).as_bytes());
    assert_eq!(placements(&t)[2].size, (30.0, 100.0));
    let b64 = encode(png);
    let (a, b) = b64.split_at(b64.len() / 8 * 4);
    t.feed(format!("\x1b]1337;MultipartFile=inline=1;width=2\x07\x1b]1337;FilePart={a}\x07\x1b]1337;FilePart={b}\x07\x1b]1337;FileEnd\x07").as_bytes());
    assert_eq!(placements(&t)[3].size.0, 20.0);
    // not inline: a download, ignored
    t.feed(format!("\x1b]1337;File=name=eA==:{}\x07", encode(png)).as_bytes());
    assert_eq!(placements(&t).len(), 4);
    let imgs = new_images(&mut t);
    assert_eq!(imgs.len(), 4);
    assert!(imgs.iter().all(|i| (i.width(), i.height()) == (w, h)));
}

#[test]
fn window_size_reports() {
    let mut t = term(80, 24);
    t.screen.set_cell_size_px(9.5, 21.0);
    t.feed(b"\x1b[14t\x1b[16t\x1b[18t");
    assert_eq!(t.screen.take_responses(), b"\x1b[4;504;760t\x1b[6;21;10t\x1b[8;24;80t");
}

/// Random bytes into every image path: no panic, and memory stays bounded.
#[test]
fn fuzz_protocols() {
    let mut seed = 0x9E37_79B9u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let png = include_bytes!("../../rf-image/tests/data/c6d8.png").to_vec();
    let rgb = zlib_stored(&[7u8; 300]);
    for round in 0..400 {
        let mut t = term(20, 6);
        // a valid payload with random damage
        let mut data = if round % 2 == 0 { png.clone() } else { rgb.clone() };
        for _ in 0..1 + rnd() % 8 {
            let i = rnd() as usize % data.len();
            data[i] = rnd() as u8;
        }
        if rnd() % 4 == 0 {
            data.truncate(rnd() as usize % data.len());
        }
        let keys = ["a=T,f=100,i=1", "a=T,f=100,o=z,i=1", "a=T,f=24,s=10,v=10,o=z,i=1", "a=T,f=32,s=5,v=5,o=z", "a=q,f=100,i=2"][round % 5];
        t.feed(&kitty(keys, &data));
        t.feed(format!("\x1b]1337;File=inline=1:{}\x07", encode(&data)).as_bytes());
        // random bytes in the protocols' framing
        let junk: Vec<u8> = (0..200).map(|_| b"\x1b_Gq=;,a=Tfi0123456789AQ+/\x1bP;q#!~-$\"\x1b]1337;File=:\x07\\"[rnd() as usize % 46]).collect();
        t.feed(&junk);
        t.feed(b"\x1b\\\x07");
        for e in t.screen.take_image_events() {
            if let Event::New(_, p) = e {
                let _ = p.decode();
            }
        }
    }
    // damaged zlib data straight into the raw decoder
    for _ in 0..300 {
        let mut z = zlib_stored(&[1u8; 64 * 64 * 3]);
        for _ in 0..1 + rnd() % 6 {
            let i = rnd() as usize % z.len();
            z[i] = rnd() as u8;
        }
        let mut c = crate::graphics::raw_header(crate::graphics::RawFormat::Rgb, true, 64, 64, z.len());
        c.extend_from_slice(&z);
        let _ = Payload::Encoded(c).decode();
    }
}
