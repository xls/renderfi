//! The game's own picture under the HUD: the arena seen from above. One
//! display list, made again each frame for the render target `scene`.
//! Everything is rectangles with round corners (a circle is a square with
//! a corner radius of half its size), some of them turned: the GPU draws
//! these as boxes, with no path to fill and no texture to make. Things
//! outside the window are not drawn. Coordinates are logical pixels.

use crate::game::{ARENA, Game, Item, Kind, Loot, PLAYER_R, V, v};
use renderfi::{DisplayList, Fill, Rect};

/// World units between two grid lines.
const GRID: f32 = 100.0;

/// `color` with its alpha times `a` (0..1).
fn fade(color: u32, a: f32) -> u32 {
    let alpha = ((color >> 24) as f32 * a.clamp(0.0, 1.0)) as u32;
    (alpha << 24) | (color & 0x00FF_FFFF)
}

/// A filled circle at `c` with radius `r` (screen pixels).
fn circle(list: &mut DisplayList, c: V, r: f32, color: u32) {
    list.rect(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r, Fill::Solid(color));
}

/// A ring at `c` with radius `r` and line `width`.
fn ring(list: &mut DisplayList, c: V, r: f32, width: f32, color: u32) {
    list.border(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r, width, color);
}

/// Draw what follows turned by `angle` radians around `c`.
fn turn(list: &mut DisplayList, c: V, angle: f32) {
    let (s, k) = angle.sin_cos();
    list.push_transform([k, s, -s, k, c.x - k * c.x + s * c.y, c.y - s * c.x - k * c.y], false);
}

/// The picture of `game` for a window of `game.view`.
pub fn scene(game: &Game) -> DisplayList {
    let mut list = DisplayList::new();
    let (w, h) = game.view;
    let z = game.zoom();
    let at = |p: V| game.to_screen(p);
    let visible = |p: V, r: f32| p.x > -r && p.y > -r && p.x < w + r && p.y < h + r;

    // the floor, its grid and its walls
    list.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF03050A));
    let (a, b) = (at(V::default()), at(ARENA));
    list.rect(Rect::new(a.x, a.y, b.x - a.x, b.y - a.y), 0.0, Fill::VerticalGradient(0xFF0C131C, 0xFF070B11));
    grid(&mut list, game, a, b);
    for (x, y, rw, rh) in [(a.x - 3.0, a.y - 3.0, b.x - a.x + 6.0, 3.0), (a.x - 3.0, b.y, b.x - a.x + 6.0, 3.0), (a.x - 3.0, a.y, 3.0, b.y - a.y), (b.x, a.y, 3.0, b.y - a.y)] {
        list.rect(Rect::new(x, y, rw, rh), 0.0, Fill::Solid(0xC05CE1E6));
    }

    // pickups: a soft light and a mark that bobs; they blink before they go
    for p in &game.pickups {
        let c = at(p.pos);
        if !visible(c, 30.0) || (p.life < 3.0 && (p.life * 8.0) as i32 % 2 == 0) {
            continue;
        }
        let bob = ((game.time as f32 + p.pos.x) * 4.0).sin() * 3.0 * z;
        let c = v(c.x, c.y + bob);
        let (color, s) = match p.loot {
            Loot::Ammo => (0xFFFFD34D, 7.0),
            Loot::Item(Item::Medkit) => (0xFFFF5A52, 9.0),
            Loot::Item(Item::ShieldCell) => (0xFF5CE1E6, 9.0),
            Loot::Item(Item::ChargeCell) => (0xFFB46CFF, 9.0),
            Loot::Item(Item::Weapon(_)) => (0xFFFFB03B, 12.0),
        };
        let s = s * z;
        circle(&mut list, c, s * 2.4, fade(color, 0.16));
        turn(&mut list, c, std::f32::consts::FRAC_PI_4);
        list.rect(Rect::new(c.x - s, c.y - s, s * 2.0, s * 2.0), s * 0.3, Fill::Solid(color));
        list.pop_transform();
        if p.loot == Loot::Item(Item::Medkit) {
            list.rect(Rect::new(c.x - s * 0.55, c.y - s * 0.16, s * 1.1, s * 0.32), 0.0, Fill::Solid(0xFFFFFFFF));
            list.rect(Rect::new(c.x - s * 0.16, c.y - s * 0.55, s * 0.32, s * 1.1), 0.0, Fill::Solid(0xFFFFFFFF));
        }
    }

    // rings: a spawn, a death, a pulse
    for r in &game.rings {
        let t = r.age / r.life;
        let radius = r.radius * z * (1.0 - (1.0 - t) * (1.0 - t));
        ring(&mut list, at(r.pos), radius.max(1.0), 3.0 * z * (1.0 - t) + 1.0, fade(r.color, 1.0 - t));
    }

    for e in &game.enemies {
        let c = at(e.pos);
        let r = e.kind.radius() * z;
        if !visible(c, r * 2.0) {
            continue;
        }
        enemy(&mut list, game, e.kind, c, r, e.vel, e.flash > 0.0);
        if e.hp < e.max_hp {
            let bw = r * 2.0;
            list.rect(Rect::new(c.x - r, c.y - r - 9.0 * z, bw, 3.0 * z), 0.0, Fill::Solid(0xA0000000));
            list.rect(Rect::new(c.x - r, c.y - r - 9.0 * z, bw * (e.hp / e.max_hp).max(0.0), 3.0 * z), 0.0, Fill::Solid(0xFFFF5A52));
        }
    }

    for b in &game.bullets {
        let c = at(b.pos);
        if !visible(c, 10.0) {
            continue;
        }
        if b.foe {
            circle(&mut list, c, 8.0 * z, 0x50FF4FD8);
            circle(&mut list, c, 4.0 * z, 0xFFFFB0F0);
        } else {
            // a short streak along the way it flies
            let tail = at(b.pos - b.vel * 0.018);
            circle(&mut list, tail, 2.0 * z, 0x60FFD27A);
            circle(&mut list, c, 5.0 * z, 0x48FFE08A);
            circle(&mut list, c, 2.4 * z, 0xFFFFF6D8);
        }
    }

    for p in &game.particles {
        let c = at(p.pos);
        let t = p.life / p.max;
        let s = p.size * z * (0.4 + 0.6 * t);
        if visible(c, s) {
            list.rect(Rect::new(c.x - s / 2.0, c.y - s / 2.0, s, s), s * 0.25, Fill::Solid(fade(p.color, t)));
        }
    }

    player(&mut list, game, at(game.pos), z);

    // a red flash when the player is hit
    let hurt = (game.time - game.hurt_at) as f32;
    if hurt < 0.2 {
        list.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(fade(0x40FF2B2B, 1.0 - hurt / 0.2)));
    }
    list
}

/// Grid lines over the floor, only those on the screen; a brighter line
/// each fifth.
fn grid(list: &mut DisplayList, game: &Game, a: V, b: V) {
    let (w, h) = game.view;
    let step = GRID * game.zoom();
    let (x0, x1, y0, y1) = (a.x.max(0.0), b.x.min(w), a.y.max(0.0), b.y.min(h));
    let first = ((x0 - a.x) / step).ceil() as i32;
    for i in first.. {
        let x = a.x + i as f32 * step;
        if x >= x1 {
            break;
        }
        let color = if i % 5 == 0 { 0x22A8E6FF } else { 0x0FA8E6FF };
        list.rect(Rect::new(x, y0, 1.0, y1 - y0), 0.0, Fill::Solid(color));
    }
    let first = ((y0 - a.y) / step).ceil() as i32;
    for i in first.. {
        let y = a.y + i as f32 * step;
        if y >= y1 {
            break;
        }
        let color = if i % 5 == 0 { 0x22A8E6FF } else { 0x0FA8E6FF };
        list.rect(Rect::new(x0, y, x1 - x0, 1.0), 0.0, Fill::Solid(color));
    }
}

/// One enemy: each kind has its own shape and colour; white while hit.
fn enemy(list: &mut DisplayList, game: &Game, kind: Kind, c: V, r: f32, vel: V, flash: bool) {
    let white = |color: u32| if flash { 0xFFFFFFFF } else { color };
    match kind {
        Kind::Drone => {
            circle(list, c, r * 1.5, 0x30FF8A5C);
            circle(list, c, r, white(0xFFFF8A5C));
            circle(list, c, r * 0.4, 0xFF1A0A08);
        }
        Kind::Raider => {
            turn(list, c, vel.y.atan2(vel.x) + std::f32::consts::FRAC_PI_4);
            list.rect(Rect::new(c.x - r * 0.85, c.y - r * 0.85, r * 1.7, r * 1.7), r * 0.3, Fill::Solid(white(0xFFFF5A52)));
            list.rect(Rect::new(c.x - r * 0.35, c.y - r * 0.35, r * 0.7, r * 0.7), r * 0.1, Fill::Solid(0xFF2A0C0C));
            list.pop_transform();
        }
        Kind::Spitter => {
            circle(list, c, r, white(0xFFD86CFF));
            ring(list, c, r * 1.45, 2.0, 0x90D86CFF);
            circle(list, c, r * 0.45, 0xFFFFE0FF);
        }
        Kind::Brute => {
            turn(list, c, game.time as f32 * 0.8);
            list.rect(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r * 0.35, Fill::Solid(white(0xFFB8323A)));
            list.border(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r * 0.35, 3.0, 0xFFFF7A52);
            list.rect(Rect::new(c.x - r * 0.45, c.y - r * 0.45, r * 0.9, r * 0.9), r * 0.2, Fill::Solid(0xFF2A0A0C));
            list.pop_transform();
        }
    }
}

/// The player: a light disc with a barrel toward the aim, a shield bubble
/// while the shield holds, and an amber glow during overdrive.
fn player(list: &mut DisplayList, game: &Game, c: V, z: f32) {
    let r = PLAYER_R * z;
    if game.overdrive() {
        let pulse = 1.0 + 0.12 * (game.time as f32 * 14.0).sin();
        circle(list, c, r * 2.6 * pulse, 0x30FFC54D);
        ring(list, c, r * 2.0 * pulse, 2.0, 0xC0FFC54D);
    }
    if game.shield > 0.0 {
        ring(list, c, r * 1.6, 1.5, fade(0xFF8EF0F3, 0.25 + 0.5 * game.shield as f32 / 100.0));
    }
    turn(list, c, game.aim);
    list.rect(Rect::new(c.x, c.y - r * 0.28, r * 1.75, r * 0.56), r * 0.12, Fill::Solid(0xFF5CE1E6));
    list.pop_transform();
    circle(list, c, r, if game.dashing() { 0xFF8EF0F3 } else { 0xFFEEF3F7 });
    circle(list, c, r * 0.5, if game.overdrive() { 0xFFFFC54D } else { 0xFF0B1219 });
}
