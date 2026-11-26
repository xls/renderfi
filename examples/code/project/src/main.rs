//! A tiny particle simulation, to show the code editor.

use std::collections::HashMap;

/// One particle: where it is and how fast it goes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
}

/// The world: particles and the forces on them.
pub struct World {
    particles: Vec<Particle>,
    gravity: f32,
    names: HashMap<String, usize>,
}

impl World {
    pub fn new(gravity: f32) -> Self {
        World { particles: Vec::new(), gravity, names: HashMap::new() }
    }

    /// Add a particle with a name; returns its index.
    pub fn spawn(&mut self, name: &str, x: f32, y: f32) -> usize {
        self.particles.push(Particle { x, y, ..Particle::default() });
        let index = self.particles.len() - 1;
        self.names.insert(name.to_string(), index);
        index
    }

    /// Move every particle by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        for p in &mut self.particles {
            p.vy += self.gravity * dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            if p.y > 100.0 {
                // bounce off the floor, losing some speed
                p.y = 100.0;
                p.vy = -p.vy * 0.8;
            }
        }
    }

    pub fn find(&self, name: &str) -> Option<&Particle> {
        self.names.get(name).map(|&i| &self.particles[i])
    }
}

fn main() {
    let mut world = World::new(9.81);
    world.spawn("ball", 0.0, 0.0);
    world.spawn("feather", 10.0, 0.0);
    for frame in 0..120 {
        world.step(1.0 / 60.0);
        if frame % 30 == 0 {
            println!("frame {frame}: {:?}", world.find("ball"));
        }
    }
    // TODO: draw the particles with renderfi
}
