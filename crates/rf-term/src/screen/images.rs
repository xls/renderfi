//! Images on the screen: the three protocols applied to the cursor and the
//! grid, and placements that follow the text when it scrolls or is erased.
//!
//! Rules (after kitty for its protocol, and xterm for sixel):
//! - A placement is anchored to the cell where it was put. It scrolls with
//!   the text into the scrollback and is dropped when its last row leaves
//!   the scrollback.
//! - A scroll region (and insert / delete line) moves the placements whose
//!   top is inside it; rows that leave the region are cut.
//! - Clearing the screen (`CSI 2 J`) removes every placement on it;
//!   `CSI 3 J` removes those in the scrollback. Other erases (`CSI J` 0/1,
//!   `CSI K`, `CSI X`) remove sixel and iTerm2 images that lie entirely in
//!   the erased cells; kitty images stay, as in kitty.
//! - The primary and the alternate screen have their own images.
//! - All images together keep under a byte budget: the oldest go first.

use super::Screen;
use crate::graphics::kitty::{self, Command, Transfer};
use crate::graphics::sixel::Sixel;
use crate::graphics::{self, Event, Graphics, Payload, Placement, Protocol, RAW_HEADER, RawFormat, base64, iterm};
use crate::parser::Params;

/// The APC string being read.
#[derive(Default)]
pub(super) enum Apc {
    #[default]
    Off,
    /// The keys so far (before ';').
    Keys(Vec<u8>),
    /// Payload bytes go to the kitty transfer.
    Transfer,
    /// A command without payload, run at the end.
    Command(Box<Command>),
    /// Not a kitty command, or a bad one: skip it.
    Ignore,
}

/// An iTerm2 image being received.
pub(super) struct ItermLoad {
    args: iterm::Args,
    data: Vec<u8>,
    b64: base64::Decoder,
    /// Sent with `MultipartFile` / `FilePart` / `FileEnd`.
    multipart: bool,
}

/// The longest kitty key string.
const MAX_KEYS: usize = 4096;

impl Screen {
    // ---- for the app -------------------------------------------------------

    /// Images and placements of the screen in use.
    pub fn graphics(&self) -> &Graphics {
        &self.graphics
    }

    /// New and removed images (of both screens) since the last call: decode
    /// new ones (on any thread) and free removed ones.
    pub fn take_image_events(&mut self) -> Vec<Event> {
        let mut e = self.graphics.take_events();
        e.extend(self.other_graphics.take_events());
        e
    }

    /// The cell size in device pixels. Image sizes, the pixel size reports
    /// (`CSI 14/16 t`) and the pty's pixel size come from it.
    pub fn set_cell_size_px(&mut self, width: f32, height: f32) {
        if width > 0.0 && height > 0.0 {
            self.cell_px = (width, height);
        }
    }

    pub fn cell_size_px(&self) -> (f32, f32) {
        self.cell_px
    }

    /// Bytes all images may use (default [`graphics::DEFAULT_BUDGET`]).
    pub fn set_image_budget(&mut self, bytes: usize) {
        self.image_budget = bytes;
        self.enforce_budget(0);
    }

    // ---- placing ---------------------------------------------------------------

    fn enforce_budget(&mut self, keep: u64) {
        graphics::enforce_budget(&mut self.graphics, &mut self.other_graphics, self.image_budget, keep);
    }

    /// Add an image to the screen in use.
    fn add_image(&mut self, id: u32, number: u32, w: u32, h: u32, payload: Payload) -> u64 {
        let uid = self.graphics.add(id, number, w, h, payload);
        self.enforce_budget(uid);
        self.version += 1;
        uid
    }

    /// Cells covered by `size` device pixels shown `offset` pixels into the first cell.
    fn cells_for(&self, size: (f32, f32), offset: (u32, u32)) -> (usize, usize) {
        let (cw, ch) = self.cell_px;
        let cols = ((offset.0 as f32 + size.0) / cw - 0.01).ceil().max(1.0) as usize;
        let rows = ((offset.1 as f32 + size.1) / ch - 0.01).ceil().max(1.0) as usize;
        (cols, rows)
    }

    /// A placement at the cursor.
    fn placement_here(&self, uid: u64, protocol: Protocol, size: (f32, f32), cells: (usize, usize)) -> Placement {
        Placement {
            uid,
            id: 0,
            protocol,
            row: self.cursor.y as i64,
            col: self.cursor.x,
            cols: cells.0,
            rows: cells.1,
            cut_top: 0,
            cut_bottom: 0,
            src: [0; 4],
            offset: (0, 0),
            size,
            z: 0,
        }
    }

    /// Put a placement on the screen. `cursor`: move the cursor to the
    /// right of the image on its last row (kitty, iTerm2).
    fn put_placement(&mut self, p: Placement, cursor: bool) {
        let (cols, rows) = (p.cols, p.rows);
        self.graphics.place(p);
        self.version += 1;
        if cursor {
            for _ in 1..rows {
                self.index();
            }
            let x = self.cursor.x + cols;
            if x >= self.cols {
                self.cursor.x = self.cols - 1;
                self.cursor.pending_wrap = self.modes.autowrap;
            } else {
                self.cursor.x = x;
            }
        }
    }

    // ---- scrolling and erasing ---------------------------------------------

    /// Placements of the screen in use: `f` changes them; those it cuts
    /// away completely are removed.
    fn move_placements(&mut self, mut f: impl FnMut(&mut Placement)) {
        if self.graphics.placements().is_empty() {
            return;
        }
        self.graphics.update_placements(|p| {
            f(p);
            p.cut_top + p.cut_bottom < p.rows
        });
        self.version += 1;
    }

    /// The whole primary screen scrolled up `n` lines into the scrollback.
    pub(super) fn images_scrolled_into_history(&mut self, n: usize) {
        let first = -(self.scrollback.len() as i64);
        self.move_placements(|p| {
            p.row -= n as i64;
            // rows that left the scrollback are cut
            p.cut_top = p.cut_top.max((first - p.row).max(0) as usize);
        });
    }

    /// Rows `top..=bottom` moved by `n` (positive: up). Placements whose
    /// first shown row is in the region move; rows that leave it are cut.
    pub(super) fn images_scrolled_in_region(&mut self, top: usize, bottom: usize, n: isize) {
        let (top, bottom) = (top as i64, bottom as i64);
        self.move_placements(|p| {
            let first = p.row + p.cut_top as i64;
            if first < top || first > bottom {
                return;
            }
            p.row -= n as i64;
            if n > 0 {
                p.cut_top = p.cut_top.max((top - p.row).max(0) as usize);
            } else {
                let end = p.row + p.rows as i64;
                p.cut_bottom = p.cut_bottom.max((end - bottom - 1).max(0) as usize);
            }
        });
    }

    /// Shift every placement of a store by `n` rows (resize).
    pub(super) fn shift_images(g: &mut Graphics, n: i64, first: i64) {
        g.update_placements(|p| {
            p.row += n;
            p.cut_top = p.cut_top.max((first - p.row).max(0) as usize);
            p.cut_top + p.cut_bottom < p.rows
        });
    }

    /// Erase in display (`CSI n J`) at cursor `(x, y)`.
    pub(super) fn images_erase_display(&mut self, how: u16, x: usize, y: usize) {
        if self.graphics.placements().is_empty() {
            return;
        }
        let (rows, y, x) = (self.rows as i64, y as i64, x);
        let removed = match how {
            // from the cursor: images that start after it
            0 => self.graphics.remove_placements(|p, _| p.protocol != Protocol::Kitty && p.visible_rows().0 >= y && (p.visible_rows().0 > y || p.col >= x) && p.visible_rows().1 <= rows, false),
            // up to the cursor: images that end before it
            1 => self.graphics.remove_placements(|p, _| p.protocol != Protocol::Kitty && p.visible_rows().0 >= 0 && (p.visible_rows().1 <= y || (p.visible_rows().1 == y + 1 && p.col + p.cols <= x + 1)), false),
            // the screen: everything on it
            2 => self.graphics.remove_placements(|p, _| p.touches(0, rows, 0, usize::MAX), false),
            // the scrollback: images in it, cut where they reach the screen
            3 => {
                let r = self.graphics.remove_placements(|p, _| p.visible_rows().1 <= 0, false);
                self.graphics.update_placements(|p| {
                    p.cut_top = p.cut_top.max((-p.row).max(0) as usize);
                    true
                });
                r
            }
            _ => false,
        };
        if removed {
            self.version += 1;
        }
    }

    /// Cells `from..to` of row `y` were erased (`CSI K`, `CSI X`).
    pub(super) fn images_erase_cells(&mut self, y: usize, from: usize, to: usize) {
        if self.graphics.placements().is_empty() {
            return;
        }
        let y = y as i64;
        if self.graphics.remove_placements(|p, _| p.protocol != Protocol::Kitty && p.inside(y, y + 1, from, to), false) {
            self.version += 1;
        }
    }

    // ---- kitty -------------------------------------------------------------

    pub(super) fn kitty_apc_start(&mut self) {
        self.apc = Apc::Keys(Vec::new());
    }

    pub(super) fn kitty_apc_put(&mut self, bytes: &[u8]) {
        match &mut self.apc {
            Apc::Keys(keys) => {
                if keys.is_empty() && bytes.first().is_some_and(|&b| b != b'G') {
                    self.apc = Apc::Ignore;
                    return;
                }
                let semi = bytes.iter().position(|&b| b == b';');
                let head = &bytes[..semi.unwrap_or(bytes.len())];
                if keys.len() + head.len() > MAX_KEYS {
                    self.apc = Apc::Ignore;
                    return;
                }
                keys.extend_from_slice(head);
                if let Some(s) = semi {
                    let keys = std::mem::take(keys);
                    self.kitty_begin(&keys[1..]);
                    self.kitty_apc_put(&bytes[s + 1..]);
                }
            }
            Apc::Transfer => {
                if let Some(t) = &mut self.kitty {
                    t.feed(bytes);
                }
            }
            Apc::Off | Apc::Command(_) | Apc::Ignore => {}
        }
    }

    pub(super) fn kitty_apc_end(&mut self, aborted: bool) {
        if let Apc::Keys(keys) = &mut self.apc
            && !keys.is_empty()
        {
            let keys = std::mem::take(keys);
            self.kitty_begin(&keys[1..]);
        }
        match std::mem::take(&mut self.apc) {
            Apc::Transfer if aborted => self.kitty = None,
            Apc::Transfer => {
                let Some(t) = &mut self.kitty else { return };
                t.end_chunk();
                if !t.cmd.more {
                    let t = self.kitty.take().unwrap();
                    self.kitty_finish(t);
                }
            }
            Apc::Command(cmd) if !aborted => self.kitty_command(&cmd),
            _ => {}
        }
    }

    /// The keys of a command were read: start or continue a transfer, or
    /// keep the command for the end.
    fn kitty_begin(&mut self, keys: &[u8]) {
        let cmd = match kitty::parse(keys) {
            Ok(c) => c,
            Err(_) => {
                self.apc = Apc::Ignore;
                return;
            }
        };
        if let Some(t) = &mut self.kitty {
            // a later chunk: only `m` (and `q`) count
            t.cmd.more = cmd.more;
            if cmd.quiet != 0 {
                t.cmd.quiet = cmd.quiet;
            }
            self.apc = Apc::Transfer;
            return;
        }
        if !matches!(cmd.action, b't' | b'T' | b'q') {
            self.apc = Apc::Command(Box::new(cmd));
            return;
        }
        if matches!(cmd.format, 24 | 32)
            && let Err(e) = graphics::check_size(cmd.width, cmd.height)
        {
            self.kitty_reply(&cmd, cmd.id, Err(e));
            self.apc = Apc::Ignore;
            return;
        }
        self.kitty = Some(Transfer::new(cmd));
        self.apc = Apc::Transfer;
    }

    fn kitty_reply(&mut self, cmd: &Command, id: u32, r: Result<(), &str>) {
        if cmd.id == 0 && cmd.number == 0 {
            return;
        }
        let msg = match r {
            Ok(()) if cmd.quiet == 0 => "OK",
            Err(e) if cmd.quiet < 2 => e,
            _ => return,
        };
        let s = kitty::reply(id, cmd.number, cmd.placement, msg);
        self.report(&s);
    }

    /// A free image id for a command that gave only a number (`I`).
    fn free_kitty_id(&self) -> u32 {
        let max = self.graphics.images().iter().chain(self.other_graphics.images()).map(|i| i.id).max().unwrap_or(0);
        max.checked_add(1).unwrap_or(1)
    }

    /// All chunks are in: check the data, store the image, maybe show it.
    fn kitty_finish(&mut self, t: Transfer) {
        let cmd = t.cmd.clone();
        let r = self.kitty_store(t);
        let id = r.as_ref().map_or(cmd.id, |&(id, _)| id);
        let r = r.and_then(|(_, uid)| match uid {
            Some(uid) if cmd.action == b'T' => self.kitty_place(&cmd, uid),
            _ => Ok(()),
        });
        self.kitty_reply(&cmd, id, r);
    }

    /// Returns the image id and the new image's uid (None for a query).
    fn kitty_store(&mut self, t: Transfer) -> Result<(u32, Option<u64>), &'static str> {
        let cmd = &t.cmd;
        if t.bad() {
            return Err("EINVAL:bad base64 data");
        }
        if t.too_big {
            return Err("EFBIG:too much data");
        }
        let zlib = match cmd.compression {
            0 => false,
            b'z' => true,
            _ => return Err("EINVAL:unknown compression"),
        };
        let mut data = match cmd.medium {
            b'd' => t.data,
            m => kitty::read_medium(m, t.payload(), cmd.offset, cmd.size)?,
        };
        let body = &data[RAW_HEADER..];
        let (w, h, payload) = match cmd.format {
            24 | 32 => {
                let (w, h) = (cmd.width, cmd.height);
                let need = graphics::check_size(w, h)? / 4 * if cmd.format == 24 { 3 } else { 4 };
                if !zlib && body.len() < need {
                    return Err("ENODATA:not enough data");
                }
                let fmt = if cmd.format == 24 { RawFormat::Rgb } else { RawFormat::Rgba };
                data[..RAW_HEADER].copy_from_slice(&graphics::raw_header(fmt, zlib, w, h, 0));
                (w, h, Payload::Encoded(data))
            }
            100 => {
                // the size from the file's header; for zlib data only the start is inflated
                let head;
                let file = if zlib {
                    head = graphics::inflate(body, 1 << 16, 1 << 16).map_err(|_| "EINVAL:bad zlib data")?;
                    &head[..]
                } else {
                    body
                };
                let (w, h) = graphics::probe(file, None).ok_or("EBADPNG:not an image rf-image can read")?;
                graphics::check_size(w, h)?;
                // in a container too, so the file is not moved to drop the spare header
                data[..RAW_HEADER].copy_from_slice(&graphics::raw_header(RawFormat::File, zlib, w, h, 0));
                (w, h, Payload::Encoded(data))
            }
            _ => return Err("EINVAL:unknown format"),
        };
        if cmd.action == b'q' {
            return Ok((cmd.id, None));
        }
        let id = if cmd.id == 0 && cmd.number != 0 { self.free_kitty_id() } else { cmd.id };
        let uid = self.add_image(id, cmd.number, w, h, payload);
        Ok((id, Some(uid)))
    }

    /// Show image `uid` at the cursor as `cmd` says (`a=T` or `a=p`).
    fn kitty_place(&mut self, cmd: &Command, uid: u64) -> Result<(), &'static str> {
        let img = self.graphics.image(uid).ok_or("ENOENT:no such image")?;
        let (iw, ih) = (img.width, img.height);
        if cmd.unicode {
            // a virtual placement: placeholder cells in the text show it
            let (cw, ch) = self.cell_px;
            let cols = if cmd.cols > 0 { cmd.cols } else { (iw as f32 / cw).ceil().max(1.0) as u32 };
            let rows = if cmd.rows > 0 { cmd.rows } else { (ih as f32 / ch).ceil().max(1.0) as u32 };
            self.graphics.place_virtual(graphics::VirtualPlacement { uid, id: cmd.placement, cols, rows });
            self.version += 1;
            return Ok(());
        }
        let [x, y, w, h] = cmd.src;
        let (x, y) = (x.min(iw), y.min(ih));
        // (`w > iw - x`, not `x + w > iw`: the sum can be more than a u32 holds)
        let w = if w == 0 || w > iw - x { iw - x } else { w };
        let h = if h == 0 || h > ih - y { ih - y } else { h };
        if w == 0 || h == 0 {
            return Err("EINVAL:empty source rectangle");
        }
        let (cw, ch) = self.cell_px;
        let (sw, sh) = (w as f32, h as f32);
        let size = match (cmd.cols, cmd.rows) {
            (0, 0) => (sw, sh),
            (c, 0) => (c as f32 * cw, sh * c as f32 * cw / sw),
            (0, r) => (sw * r as f32 * ch / sh, r as f32 * ch),
            (c, r) => (c as f32 * cw, r as f32 * ch),
        };
        let offset = ((cmd.cell_offset.0 as f32).min(cw - 1.0) as u32, (cmd.cell_offset.1 as f32).min(ch - 1.0) as u32);
        let (mut cols, mut rows) = self.cells_for(size, offset);
        if cmd.cols > 0 {
            cols = cmd.cols as usize;
        }
        if cmd.rows > 0 {
            rows = cmd.rows as usize;
        }
        let p = Placement { id: cmd.placement, src: [x, y, w, h], offset, z: cmd.z, ..self.placement_here(uid, Protocol::Kitty, size, (cols, rows)) };
        self.put_placement(p, !cmd.no_move);
        Ok(())
    }

    /// A command without payload: put (`a=p`), delete (`a=d`), others.
    fn kitty_command(&mut self, cmd: &Command) {
        match cmd.action {
            b'p' => {
                let img = if cmd.id != 0 { self.graphics.by_id(cmd.id) } else { self.graphics.by_number(cmd.number) };
                let (id, r) = match img.map(|i| (i.id, i.uid)) {
                    Some((id, uid)) => (id, self.kitty_place(cmd, uid)),
                    None => (cmd.id, Err("ENOENT:no such image")),
                };
                self.kitty_reply(cmd, id, r);
            }
            b'd' => self.kitty_delete(cmd),
            _ => self.kitty_reply(cmd, cmd.id, Err("EINVAL:not supported")),
        }
    }

    fn kitty_delete(&mut self, cmd: &Command) {
        let free = cmd.delete.is_ascii_uppercase();
        let (cx, cy) = (self.cursor.x, self.cursor.y as i64);
        let rows = self.rows as i64;
        // x and y keys: 1-based cell, or an id range for d=r
        let (kx, ky) = (cmd.src[0], cmd.src[1]);
        let cell = (kx.saturating_sub(1) as usize, ky.saturating_sub(1) as i64);
        let on_screen = |p: &Placement| p.touches(0, rows, 0, usize::MAX);
        let at = |p: &Placement, x: usize, y: i64| p.touches(y, y + 1, x, x + 1);
        let pid = cmd.placement;
        let g = &mut self.graphics;
        let changed = match cmd.delete.to_ascii_lowercase() {
            b'a' => g.remove_placements(|p, _| on_screen(p), free),
            b'i' | b'n' => {
                let img = if cmd.delete.eq_ignore_ascii_case(&b'i') { g.by_id(cmd.id) } else { g.by_number(cmd.number) };
                match img.map(|i| i.uid) {
                    Some(uid) if free && pid == 0 => {
                        g.remove_image(uid);
                        true
                    }
                    Some(uid) => g.remove_virtual(uid, pid) | g.remove_placements(|p, _| p.uid == uid && (pid == 0 || p.id == pid), free),
                    None => false,
                }
            }
            b'c' => g.remove_placements(|p, _| at(p, cx, cy), free),
            b'p' => g.remove_placements(|p, _| at(p, cell.0, cell.1), free),
            b'q' => g.remove_placements(|p, _| at(p, cell.0, cell.1) && p.z == cmd.z, free),
            b'x' => g.remove_placements(|p, _| p.touches(i64::MIN / 2, i64::MAX / 2, cell.0, cell.0 + 1), free),
            b'y' => g.remove_placements(|p, _| p.touches(cell.1, cell.1 + 1, 0, usize::MAX), free),
            b'z' => g.remove_placements(|p, _| p.z == cmd.z, free),
            b'r' => g.remove_placements(|_, img| img.id >= kx && img.id <= ky && img.id != 0, free),
            _ => false,
        };
        if changed {
            self.version += 1;
        }
    }

    // ---- sixel -------------------------------------------------------------

    pub(super) fn sixel_hook(&mut self, params: &Params, inter: &[u8], action: u8) {
        self.sixel = (action == b'q' && inter.is_empty()).then(|| Sixel::new(params.get(1)));
    }

    pub(super) fn sixel_put(&mut self, bytes: &[u8]) {
        if let Some(s) = &mut self.sixel {
            s.put(bytes);
        }
    }

    pub(super) fn sixel_unhook(&mut self) {
        let Some(img) = self.sixel.take().and_then(Sixel::finish) else { return };
        let (w, h) = (img.width(), img.height());
        if graphics::check_size(w, h).is_err() {
            return;
        }
        let uid = self.add_image(0, 0, w, h, Payload::Pixels(img));
        let size = (w as f32, h as f32);
        let cells = self.cells_for(size, (0, 0));
        if !self.sixel_scrolling {
            // DECSDM: at the top left corner, the cursor stays
            let p = Placement { row: 0, col: 0, ..self.placement_here(uid, Protocol::Sixel, size, cells) };
            self.put_placement(p, false);
            return;
        }
        let p = self.placement_here(uid, Protocol::Sixel, size, cells);
        self.put_placement(p, false);
        // the cursor goes to the line under the image, in the same column
        for _ in 0..cells.1 {
            self.index();
        }
    }

    // ---- iTerm2 ------------------------------------------------------------

    pub(super) fn iterm_payload_start(&mut self, params: &[&[u8]], sep: u8) -> bool {
        match (params, sep) {
            ([b"1337", args @ ..], b':') if args.first().is_some_and(|a| a.starts_with(b"File=")) => {
                let args = iterm::parse_args(args);
                let data = Vec::with_capacity(args.size.min(graphics::MAX_PAYLOAD));
                self.iterm = Some(ItermLoad { args, data, b64: base64::Decoder::new(), multipart: false });
                true
            }
            ([b"1337", b"FilePart="], b'=') => self.iterm.as_ref().is_some_and(|l| l.multipart),
            _ => false,
        }
    }

    pub(super) fn iterm_payload(&mut self, bytes: &[u8]) {
        if let Some(l) = &mut self.iterm {
            l.b64.feed(bytes, &mut l.data, graphics::MAX_PAYLOAD);
        }
    }

    pub(super) fn iterm_payload_end(&mut self, aborted: bool) {
        match &mut self.iterm {
            _ if aborted => self.iterm = None,
            Some(l) if l.multipart => l.b64.finish(&mut l.data, graphics::MAX_PAYLOAD),
            Some(_) => {
                let l = self.iterm.take().unwrap();
                self.iterm_show(l);
            }
            None => {}
        }
    }

    /// `OSC 1337 ; MultipartFile=...` and `OSC 1337 ; FileEnd`.
    pub(super) fn iterm_osc(&mut self, params: &[&[u8]]) {
        match params {
            [b"1337", args @ ..] if args.first().is_some_and(|a| a.starts_with(b"MultipartFile=")) => {
                let args = iterm::parse_args(args);
                let data = Vec::with_capacity(args.size.min(graphics::MAX_PAYLOAD));
                self.iterm = Some(ItermLoad { args, data, b64: base64::Decoder::new(), multipart: true });
            }
            [b"1337", b"FileEnd"] => {
                if let Some(l) = self.iterm.take().filter(|l| l.multipart) {
                    self.iterm_show(l);
                }
            }
            _ => {}
        }
    }

    fn iterm_show(&mut self, mut l: ItermLoad) {
        l.b64.finish(&mut l.data, graphics::MAX_PAYLOAD);
        if !l.args.inline || l.b64.is_bad() {
            return;
        }
        let name = l.args.name.as_deref();
        let Some((w, h)) = graphics::probe(&l.data, name) else { return };
        if graphics::check_size(w, h).is_err() {
            return;
        }
        let reg = graphics::registry();
        // a format known only by its extension (TGA) is decoded now: the
        // payload has no name
        let payload = if reg.decoder_for(&rf_image::Source::from_bytes(&l.data, None)).is_some() {
            Payload::Encoded(l.data)
        } else {
            let src = rf_image::Source::from_bytes(&l.data, name.map(Into::into));
            match reg.decode(&src, &rf_image::DecodeOptions::default()) {
                Ok(img) => Payload::Pixels(img),
                Err(_) => return,
            }
        };
        let screen = (self.cols as f32 * self.cell_px.0, self.rows as f32 * self.cell_px.1);
        let size = iterm::display_size(&l.args, (w, h), self.cell_px, screen);
        let uid = self.add_image(0, 0, w, h, payload);
        let cells = self.cells_for(size, (0, 0));
        let p = self.placement_here(uid, Protocol::Iterm, size, cells);
        self.put_placement(p, !l.args.no_move);
    }

    // ---- reports -----------------------------------------------------------

    /// XTWINOPS reports: `CSI 14 t` (text area in pixels), `CSI 16 t` (cell
    /// in pixels), `CSI 18 t` (text area in cells).
    pub(super) fn window_report(&mut self, what: u16) {
        let (cw, ch) = self.cell_px;
        let s = match what {
            14 => format!("\x1b[4;{};{}t", (self.rows as f32 * ch).round() as u32, (self.cols as f32 * cw).round() as u32),
            16 => format!("\x1b[6;{};{}t", ch.round() as u32, cw.round() as u32),
            18 => format!("\x1b[8;{};{}t", self.rows, self.cols),
            _ => return,
        };
        self.report(&s);
    }
}
