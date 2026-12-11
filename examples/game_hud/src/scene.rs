//! The game's own picture under the HUD: the arena seen from above. One
//! display list, made again each frame for the render target `scene`.
//! Everything is rectangles with round corners (a circle is a square with
//! a corner radius of half its size), some of them turned: the GPU draws
//! these as boxes, with no path to fill and no texture to make. Things
//! outside the window are not drawn. Coordinates are logical pixels.

use crate::game::{AIMING, ARC_LIFE, ARENA, BEAM_WIDTH, CRUSH_RADIUS, Enemy, FUSED, Game, TETHER_MAX, Item, Kind, Look, Loot, MINE_LURE, PLAYER_R, RAMMING, V, WINDING, v};
use renderfi::{DisplayList, Fill, Rect};
use std::f32::consts::{FRAC_PI_4, TAU};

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

/// A straight line from `a` to `b`, `width` wide, with round ends.
fn line(list: &mut DisplayList, a: V, b: V, width: f32, color: u32) {
    let d = b - a;
    let len = d.length();
    if len < 0.5 {
        return;
    }
    turn(list, a, d.y.atan2(d.x));
    list.rect(Rect::new(a.x - width / 2.0, a.y - width / 2.0, len + width, width), width / 2.0, Fill::Solid(color));
    list.pop_transform();
}

/// A small number from `seed` and `i`, from -1 to 1 (for zigzags).
fn wiggle(seed: u32, i: u32) -> f32 {
    let mut x = seed ^ i.wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 32768.0 - 1.0
}

/// The picture of `game` for a window of `game.view`.
pub fn scene(game: &Game) -> DisplayList {
    let mut list = DisplayList::new();
    let (w, h) = game.view;
    let z = game.zoom();
    let at = |p: V| game.to_screen(p);
    let visible = |p: V, r: f32| p.x > -r && p.y > -r && p.x < w + r && p.y < h + r;
    let t = game.time as f32;

    // the floor, its grid and its walls
    list.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::Solid(0xFF03050A));
    let (a, b) = (at(V::default()), at(ARENA));
    list.rect(Rect::new(a.x, a.y, b.x - a.x, b.y - a.y), 0.0, Fill::VerticalGradient(0xFF0C131C, 0xFF070B11));
    grid(&mut list, game, a, b);
    for (x, y, rw, rh) in [(a.x - 3.0, a.y - 3.0, b.x - a.x + 6.0, 3.0), (a.x - 3.0, b.y, b.x - a.x + 6.0, 3.0), (a.x - 3.0, a.y, 3.0, b.y - a.y), (b.x, a.y, 3.0, b.y - a.y)] {
        list.rect(Rect::new(x, y, rw, rh), 0.0, Fill::Solid(0xC05CE1E6));
    }

    // mines: the lure's reach, faint; the mine, with a light that blinks
    // faster as its fuse runs out
    for m in &game.mines {
        let c = at(m.pos);
        let lure = MINE_LURE * z;
        if !visible(c, lure) {
            continue;
        }
        circle(&mut list, c, lure, 0x0CFF5A52);
        ring(&mut list, c, lure, 1.0, 0x30FF5A52);
        let pace = if m.fuse < 2.0 { 12.0 } else { 4.0 };
        let on = (m.age * pace) as i32 % 2 == 0;
        circle(&mut list, c, 11.0 * z, 0xFF2A1416);
        ring(&mut list, c, 11.0 * z, 2.0 * z, 0xFFFFC54D);
        circle(&mut list, c, 4.0 * z, if on { 0xFFFF5A52 } else { 0xFF5A2020 });
        if on {
            circle(&mut list, c, 9.0 * z, 0x40FF5A52);
        }
    }

    // pickups: a soft light and a mark that bobs; they blink before they go
    for p in &game.pickups {
        let c = at(p.pos);
        if !visible(c, 30.0) || (p.life < 3.0 && (p.life * 8.0) as i32 % 2 == 0) {
            continue;
        }
        let bob = ((t + p.pos.x) * 4.0).sin() * 3.0 * z;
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
        turn(&mut list, c, FRAC_PI_4);
        list.rect(Rect::new(c.x - s, c.y - s, s * 2.0, s * 2.0), s * 0.3, Fill::Solid(color));
        list.pop_transform();
        if p.loot == Loot::Item(Item::Medkit) {
            list.rect(Rect::new(c.x - s * 0.55, c.y - s * 0.16, s * 1.1, s * 0.32), 0.0, Fill::Solid(0xFFFFFFFF));
            list.rect(Rect::new(c.x - s * 0.16, c.y - s * 0.55, s * 0.32, s * 1.1), 0.0, Fill::Solid(0xFFFFFFFF));
        }
    }

    // rings: a spawn, a death, a pulse, a burst
    for r in &game.rings {
        let k = r.age / r.life;
        let radius = r.radius * z * (1.0 - (1.0 - k) * (1.0 - k));
        ring(&mut list, at(r.pos), radius.max(1.0), 3.0 * z * (1.0 - k) + 1.0, fade(r.color, 1.0 - k));
    }

    // a core about to burst: its reach, closing in as the moment comes
    for b in &game.blasts {
        let c = at(b.pos);
        let k = (b.delay / b.wait).clamp(0.0, 1.0);
        circle(&mut list, c, b.radius * z * (1.0 - k), 0x40FF6CF0);
        ring(&mut list, c, b.radius * z, 2.0 * z, 0xA0FF6CF0);
    }

    // a sniper's aim: a red line that grows stronger until it fires
    for e in game.enemies.iter().filter(|e| e.kind == Kind::Sniper && e.state == AIMING) {
        let k = 1.0 - e.timer / 0.9;
        let from = at(e.pos);
        line(&mut list, from, at(e.pos + e.dir * 1000.0), (1.0 + 2.0 * k) * z, fade(0xFFFF3B3B, 0.25 + 0.6 * k));
    }

    // tethers: a glowing beam between two linkers that pulses and
    // crackles; it dims as the group's shield runs down
    for g in &game.groups {
        let k = g.pool / g.pool_max.max(1.0);
        for (i, (a, b)) in g.links().enumerate() {
            let (Some(a), Some(b)) = (game.enemies.iter().find(|e| e.id == a), game.enemies.iter().find(|e| e.id == b)) else { continue };
            if (b.pos - a.pos).length() > TETHER_MAX {
                continue;
            }
            let (a, b) = (at(a.pos), at(b.pos));
            if !visible((a + b) * 0.5, (b - a).length()) {
                continue;
            }
            let pulse = 0.75 + 0.25 * (t * 9.0 + i as f32).sin();
            line(&mut list, a, b, 14.0 * z * pulse, fade(0xFF2EE6B0, 0.12 + 0.2 * k));
            line(&mut list, a, b, 5.0 * z * pulse, fade(0xFF7CFFD4, 0.3 + 0.5 * k));
            // the crackle: a few short zigzags along the beam, new each frame
            let d = b - a;
            let side = v(-d.y, d.x).norm() * (5.0 * z);
            let seed = (t * 30.0) as u32 ^ g.id.wrapping_mul(0x9E37) ^ i as u32;
            let mut last = a;
            for j in 1..=5u32 {
                let p = if j == 5 { b } else { a + d * (j as f32 / 5.0) + side * wiggle(seed, j) };
                line(&mut list, last, p, 2.0 * z, fade(0xFFF0FFF8, 0.45 + 0.55 * k));
                last = p;
            }
        }
    }

    for e in &game.enemies {
        let c = at(e.pos);
        let r = e.kind.radius() * z;
        if !visible(c, r * 2.0) {
            continue;
        }
        enemy(&mut list, t, e, c, r, z);
    }

    // the beam: a wide violet glow with a white core, to the wall
    if game.beaming() {
        let (from, to) = (at(game.muzzle()), at(game.beam_end));
        let flicker = 0.85 + 0.15 * (t * 60.0).sin();
        line(&mut list, from, to, BEAM_WIDTH * z * 1.6 * flicker, 0x30B46CFF);
        line(&mut list, from, to, BEAM_WIDTH * z, 0x90C08CFF);
        line(&mut list, from, to, BEAM_WIDTH * z * 0.35, 0xFFF4E8FF);
        circle(&mut list, from, BEAM_WIDTH * z * 0.7, 0xA0E0C8FF);
    }

    // the arc caster's lightning: zigzags that fade
    for arc in &game.arcs {
        let k = 1.0 - arc.age / ARC_LIFE;
        let (a, b) = (at(arc.from), at(arc.to));
        let d = b - a;
        let side = v(-d.y, d.x).norm() * (d.length() * 0.12).min(26.0 * z);
        let mut last = a;
        for i in 1..=6u32 {
            let f = i as f32 / 6.0;
            let p = if i == 6 { b } else { a + d * f + side * wiggle(arc.seed, i) };
            line(&mut list, last, p, 5.0 * z, fade(0x60B46CFF, k));
            line(&mut list, last, p, 1.8 * z, fade(0xFFF4E8FF, k));
            last = p;
        }
        circle(&mut list, b, 8.0 * z, fade(0x80C08CFF, k));
    }

    for b in &game.bullets {
        let c = at(b.pos);
        if !visible(c, 30.0) {
            continue;
        }
        bullet(&mut list, game, b.look, c, b.vel, z, t);
    }

    for p in &game.particles {
        let c = at(p.pos);
        let k = p.life / p.max;
        let s = p.size * z * (0.4 + 0.6 * k);
        if visible(c, s) {
            list.rect(Rect::new(c.x - s / 2.0, c.y - s / 2.0, s, s), s * 0.25, Fill::Solid(fade(p.color, k)));
        }
    }

    // the range of the weapon in hand, faint, when the tuning panel turns
    // it on: a ring at the range, a fainter one where the falloff starts
    if game.tune.range_ring {
        let w = &game.tune.arms[game.weapon];
        if w.fire != crate::game::Fire::Mine {
            let c = at(game.pos);
            ring(&mut list, c, w.range * z, 1.5, 0x405CE1E6);
            if w.falloff_start < w.range {
                ring(&mut list, c, w.falloff_start * z, 1.0, 0x245CE1E6);
            }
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
/// Around it its layers: a blue bubble for a shield (it ripples when hit),
/// amber plates for armor (they fall off as the armor goes), and small
/// bars over it for each layer it has.
fn enemy(list: &mut DisplayList, t: f32, e: &Enemy, c: V, r: f32, z: f32) {
    let white = |color: u32| if e.flash > 0.0 { 0xFFFFFFFF } else { color };
    let heading = e.vel.y.atan2(e.vel.x);
    match e.kind {
        Kind::Drone => {
            circle(list, c, r * 1.5, 0x30FF8A5C);
            circle(list, c, r, white(0xFFFF8A5C));
            circle(list, c, r * 0.4, 0xFF1A0A08);
        }
        Kind::Raider => {
            turn(list, c, heading + FRAC_PI_4);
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
            turn(list, c, t * 0.8);
            list.rect(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r * 0.35, Fill::Solid(white(0xFFB8323A)));
            list.border(Rect::new(c.x - r, c.y - r, r * 2.0, r * 2.0), r * 0.35, 3.0, 0xFFFF7A52);
            list.rect(Rect::new(c.x - r * 0.45, c.y - r * 0.45, r * 0.9, r * 0.9), r * 0.2, Fill::Solid(0xFF2A0A0C));
            list.pop_transform();
        }
        Kind::Splitter => {
            // a green blob with the three mites inside
            let wob = 1.0 + 0.06 * (t * 5.0 + e.pos.x).sin();
            circle(list, c, r * 1.3 * wob, 0x2878E07A);
            circle(list, c, r * wob, white(0xFF5FC46A));
            for i in 0..3 {
                let p = c + V::angle(t * 2.0 + i as f32 * TAU / 3.0) * (r * 0.42);
                circle(list, p, r * 0.22, 0xFF13301A);
            }
        }
        Kind::Mite => {
            circle(list, c, r * 1.6, 0x309CF05A);
            circle(list, c, r, white(0xFFB8F06A));
        }
        Kind::Sniper => {
            // a slim body with a long barrel toward its aim
            let aim = if e.state == AIMING { e.dir.y.atan2(e.dir.x) } else { heading };
            turn(list, c, aim);
            list.rect(Rect::new(c.x, c.y - r * 0.16, r * 2.1, r * 0.32), r * 0.1, Fill::Solid(0xFFFFB0A8));
            list.pop_transform();
            circle(list, c, r, white(0xFF3FA7A0));
            circle(list, c, r * 0.45, if e.state == AIMING { 0xFFFF3B3B } else { 0xFF0B2A28 });
        }
        Kind::Charger => {
            // a spiked diamond that glows as it winds up and leaves a
            // trail when it rams
            let dir = if e.state == 0 { heading } else { e.dir.y.atan2(e.dir.x) };
            if e.state == WINDING {
                let k = 1.0 - e.timer / 0.55;
                circle(list, c, r * (1.4 + 0.5 * k), fade(0xFFFF9A3C, 0.2 + 0.4 * k));
            } else if e.state == RAMMING {
                for i in 1..4 {
                    circle(list, c - e.dir * (r * 0.9 * i as f32), r * (1.0 - 0.2 * i as f32), fade(0xFFFF9A3C, 0.4 - 0.1 * i as f32));
                }
            }
            turn(list, c, dir + FRAC_PI_4);
            list.rect(Rect::new(c.x - r * 0.8, c.y - r * 0.8, r * 1.6, r * 1.6), r * 0.15, Fill::Solid(white(0xFFFF9A3C)));
            list.rect(Rect::new(c.x - r * 0.3, c.y - r * 0.3, r * 0.6, r * 0.6), 0.0, Fill::Solid(0xFF3A1A06));
            list.pop_transform();
            turn(list, c, dir);
            list.rect(Rect::new(c.x + r * 0.7, c.y - r * 0.15, r * 0.6, r * 0.3), 0.0, Fill::Solid(0xFFFFE0B0));
            list.pop_transform();
        }
        Kind::Carrier => {
            // a big hull with two bays that light up before it launches
            turn(list, c, heading);
            list.rect(Rect::new(c.x - r, c.y - r * 0.75, r * 2.0, r * 1.5), r * 0.3, Fill::Solid(white(0xFF7A4A9C)));
            list.border(Rect::new(c.x - r, c.y - r * 0.75, r * 2.0, r * 1.5), r * 0.3, 2.0 * z, 0xFFC08CFF);
            for side in [-1.0, 1.0] {
                list.rect(Rect::new(c.x - r * 0.5, c.y + side * r * 0.42 - r * 0.15, r, r * 0.3), r * 0.1, Fill::Solid(0xFF1E0E2A));
            }
            list.rect(Rect::new(c.x + r * 0.55, c.y - r * 0.2, r * 0.3, r * 0.4), r * 0.1, Fill::Solid(0xFFF4E8FF));
            list.pop_transform();
        }
        Kind::Wisp => {
            turn(list, c, t * 3.0);
            list.rect(Rect::new(c.x - r * 0.7, c.y - r * 0.7, r * 1.4, r * 1.4), r * 0.2, Fill::Solid(white(0xFFD8F4FF)));
            list.pop_transform();
            circle(list, c, r * 0.35, 0xFF2C6CC8);
        }
        Kind::Zealot => {
            // a dark red dart; with its fuse lit it flashes red and white
            // faster and faster, in a growing glow
            let lit = e.state == FUSED;
            let blink = lit && (t * 14.0) as i32 % 2 == 0;
            if lit {
                circle(list, c, r * (1.8 + 0.3 * (t * 20.0).sin()), 0x50FF3030);
            }
            turn(list, c, heading);
            list.rect(Rect::new(c.x - r, c.y - r * 0.6, r * 2.0, r * 1.2), r * 0.6, Fill::Solid(white(if blink { 0xFFFFFFFF } else { 0xFFB0283C })));
            list.pop_transform();
        }
        Kind::Bloater => {
            // a swollen, glowing sack: a bomb
            let swell = 1.0 + 0.08 * (t * 3.0 + e.pos.y * 0.01).sin();
            circle(list, c, r * 1.9 * swell, 0x30C8FF5A);
            circle(list, c, r * swell, white(0xFF8FB83C));
            ring(list, c, r * swell, 2.0 * z, 0xFFE4FF8A);
            for i in 0..3 {
                let p = c + V::angle(i as f32 * TAU / 3.0 + 0.5) * (r * 0.45);
                circle(list, p, r * 0.18, 0xFFF4FFC0);
            }
        }
        Kind::Linker => {
            // a pylon: a dark hexagon-ish body with a bright node
            turn(list, c, t * 1.5);
            list.rect(Rect::new(c.x - r * 0.8, c.y - r * 0.8, r * 1.6, r * 1.6), r * 0.25, Fill::Solid(white(0xFF1F7A66)));
            list.pop_transform();
            ring(list, c, r * 0.95, 1.5 * z, 0xFF7CFFD4);
            circle(list, c, r * 0.35, 0xFFD8FFF0);
        }
        Kind::Bulwark => {
            turn(list, c, heading);
            list.rect(Rect::new(c.x - r, c.y - r * 0.85, r * 2.0, r * 1.7), r * 0.25, Fill::Solid(white(0xFF5E6A52)));
            list.rect(Rect::new(c.x - r * 0.4, c.y - r * 0.4, r * 0.8, r * 0.8), r * 0.15, Fill::Solid(0xFF20261C));
            list.rect(Rect::new(c.x + r * 0.3, c.y - r * 0.12, r * 1.0, r * 0.24), 0.0, Fill::Solid(0xFFB8C0A8));
            list.pop_transform();
        }
    }
    // an energy core glows in the middle: it bursts when the enemy dies
    if matches!(e.kind, Kind::Wisp | Kind::Carrier | Kind::Zealot) {
        let glow = 0.7 + 0.3 * (t * 6.0 + e.pos.x * 0.01).sin();
        let k = if e.kind == Kind::Carrier { 0.32 } else { 0.42 };
        circle(list, c, r * k * 1.9 * glow, 0x60FF6CF0);
        circle(list, c, r * k, 0xFFFFC8F8);
    }
    let l = &e.life;
    // armor: an amber ring that hugs the body, inside the shield's
    // bubble; it fades as the armor goes, as the shield's ring does
    if l.armor_max > 0.0 && l.armor > 0.0 {
        let k = l.armor / l.armor_max;
        ring(list, c, r * 1.12, 2.5 * z, fade(0xFFE0B860, 0.3 + 0.6 * k));
    }
    // shield: a bubble, brighter while it holds more, and a ripple on a hit
    if l.shield > 0.0 {
        let k = l.shield / l.shield_max.max(1.0);
        circle(list, c, r * 1.4, fade(0xFF4C9DFF, 0.08 + 0.12 * k));
        ring(list, c, r * 1.4, 1.5 * z, fade(0xFF6CB4FF, 0.35 + 0.5 * k));
    }
    if e.ripple > 0.0 {
        let k = e.ripple / 0.18;
        ring(list, c, r * (1.4 + 0.5 * (1.0 - k)), 2.5 * z, fade(0xFFB8DCFF, k));
    }
    // small bars over it: health, armor, shield, for the layers it has
    let layered = l.shield_max > 0.0 || l.armor_max > 0.0;
    if e.hurt() || layered {
        let (bw, bh) = (r * 2.0, 3.0 * z);
        let mut y = c.y - r * 1.4 - 7.0 * z;
        for (value, max, color) in [(l.hp, l.max_hp, 0xFFFF5A52), (l.armor, l.armor_max, 0xFFE0B860), (l.shield, l.shield_max, 0xFF6CB4FF)] {
            if max <= 0.0 {
                continue;
            }
            list.rect(Rect::new(c.x - r, y, bw, bh), 0.0, Fill::Solid(0xA0000000));
            list.rect(Rect::new(c.x - r, y, bw * (value / max).max(0.0), bh), 0.0, Fill::Solid(color));
            y -= bh + 1.5 * z;
        }
    }
}

/// One bullet in its weapon's look.
fn bullet(list: &mut DisplayList, game: &Game, look: Look, c: V, vel: V, z: f32, t: f32) {
    let back = |s: f32| c - vel.norm() * (vel.length() * s * game.zoom());
    match look {
        Look::Slug | Look::Pellet => {
            let k = if look == Look::Pellet { 0.75 } else { 1.0 };
            circle(list, back(0.018), 2.0 * z * k, 0x60FFD27A);
            circle(list, c, 5.0 * z * k, 0x48FFE08A);
            circle(list, c, 2.4 * z * k, 0xFFFFF6D8);
        }
        Look::Disc => {
            circle(list, c, 9.0 * z, 0x305CE1E6);
            ring(list, c, 6.0 * z, 2.5 * z, 0xFF8EF0F3);
            turn(list, c, t * 20.0);
            list.rect(Rect::new(c.x - 6.0 * z, c.y - 1.0 * z, 12.0 * z, 2.0 * z), 0.0, Fill::Solid(0xFFEEF3F7));
            list.pop_transform();
        }
        Look::Tracer => {
            line(list, back(0.03), c, 2.6 * z, 0xC0FFB03B);
            circle(list, c, 2.2 * z, 0xFFFFF0C8);
        }
        Look::Rail => {
            // a thick, long streak of light
            line(list, back(0.06), c, 16.0 * z, 0x304C9DFF);
            line(list, back(0.05), c, 8.0 * z, 0x808CC8FF);
            line(list, back(0.04), c, 3.4 * z, 0xFFF4FAFF);
            circle(list, c, 6.0 * z, 0xFFFFFFFF);
        }
        Look::Missile => {
            line(list, back(0.05), c, 3.0 * z, 0x80FF9A3C);
            circle(list, c, 4.0 * z, 0xFFFFD0A0);
        }
        Look::Rocket => {
            // a grey body with a red tip, and a flame behind it
            let a = vel.y.atan2(vel.x);
            let flame = 0.8 + 0.2 * (t * 50.0).sin();
            circle(list, back(0.04), 6.0 * z * flame, 0xC0FF9A3C);
            circle(list, back(0.035), 3.0 * z, 0xFFFFE8A0);
            turn(list, c, a);
            list.rect(Rect::new(c.x - 9.0 * z, c.y - 3.5 * z, 15.0 * z, 7.0 * z), 3.0 * z, Fill::Solid(0xFFC8CDD2));
            list.rect(Rect::new(c.x + 3.0 * z, c.y - 3.5 * z, 5.0 * z, 7.0 * z), 3.0 * z, Fill::Solid(0xFFFF5A52));
            list.pop_transform();
        }
        Look::Orb => {
            circle(list, c, 8.0 * z, 0x50FF4FD8);
            circle(list, c, 4.0 * z, 0xFFFFB0F0);
        }
        Look::Bolt => {
            line(list, back(0.04), c, 6.0 * z, 0x50FF3B3B);
            line(list, back(0.04), c, 2.4 * z, 0xFFFFD0D0);
        }
    }
}

/// The player: a light disc with a barrel toward the aim, a thin bubble
/// while the shield holds, and in overdrive the crush shield: a wide
/// amber ring with teeth that turn, brighter while it grinds.
fn player(list: &mut DisplayList, game: &Game, c: V, z: f32) {
    let r = PLAYER_R * z;
    let t = game.time as f32;
    if game.crushing {
        let reach = CRUSH_RADIUS * z;
        let grind = if game.crushed > 0 { 1.0 } else { 0.0 };
        let pulse = 1.0 + 0.03 * (t * 18.0).sin();
        circle(list, c, reach * pulse, fade(0xFFFFC54D, 0.10 + 0.08 * grind));
        ring(list, c, reach * pulse, (3.0 + 2.0 * grind) * z, fade(0xFFFFC54D, 0.75 + 0.25 * grind));
        ring(list, c, reach * 0.82, 1.0 * z, 0x60FFC54D);
        // twelve teeth on the ring, turning
        for i in 0..12 {
            let a = t * 3.0 + i as f32 * TAU / 12.0;
            let p = c + V::angle(a) * reach;
            turn(list, p, a + FRAC_PI_4);
            let s = (5.0 + 2.0 * grind) * z;
            list.rect(Rect::new(p.x - s, p.y - s, s * 2.0, s * 2.0), 1.5 * z, Fill::Solid(0xFFFFD98A));
            list.pop_transform();
        }
        // the moment it opens: a bright flash
        let open = (game.time - game.crush_at) as f32;
        if open < 0.3 {
            circle(list, c, reach, fade(0xFFFFF0C0, 0.5 * (1.0 - open / 0.3)));
        }
    }
    if game.shield > 0.0 {
        ring(list, c, r * 1.6, 1.5, fade(0xFF8EF0F3, 0.25 + 0.5 * game.shield as f32 / 100.0));
    }
    turn(list, c, game.aim);
    list.rect(Rect::new(c.x, c.y - r * 0.28, r * 1.75, r * 0.56), r * 0.12, Fill::Solid(0xFF5CE1E6));
    list.pop_transform();
    circle(list, c, r, if game.dashing() { 0xFF8EF0F3 } else { 0xFFEEF3F7 });
    circle(list, c, r * 0.5, if game.crushing { 0xFFFFC54D } else { 0xFF0B1219 });
}
