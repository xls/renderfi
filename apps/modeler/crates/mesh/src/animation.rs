//! Animations: keys on the properties of objects and materials, and
//! skins that bend a mesh with a tree of joints.
//!
//! The model is the one of glTF, so files go in and out without loss:
//!
//! - An [`Animation`] has a name and [`Channel`]s. A channel animates one
//!   property ([`Property`]) of one object or material ([`Target`]) with
//!   [`Key`]s sorted by time. Times are seconds.
//! - Each key says how the value goes on to the next key ([`Interp`]):
//!   a straight line (rotations turn the short way, `slerp`), a step, or a
//!   cubic curve with the key's tangents (glTF CUBICSPLINE: Hermite
//!   curves, tangents in value per second).
//! - Rotations are quaternions `x y z w`, as in glTF.
//! - A [`Skin`] is a list of joints (objects of the scene) with their
//!   inverse bind matrices; a skinned object has four joints and weights
//!   per vertex ([`SkinWeights`]).

use crate::math::{Mat4, Quat, Vec3};
use crate::scene::{ObjectId, Scene};

/// How the value goes from a key to the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interp {
    #[default]
    Linear,
    /// The value stays until the next key.
    Step,
    /// A cubic curve with the out tangent of this key and the in tangent of
    /// the next one.
    Cubic,
}

impl Interp {
    pub const ALL: [Interp; 3] = [Interp::Linear, Interp::Step, Interp::Cubic];

    pub fn name(self) -> &'static str {
        match self {
            Interp::Linear => "linear",
            Interp::Step => "step",
            Interp::Cubic => "cubic",
        }
    }

    pub fn from_name(name: &str) -> Option<Interp> {
        Interp::ALL.into_iter().find(|i| i.name() == name)
    }
}

/// What a channel animates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Property {
    // of an object
    Translation,
    Rotation,
    Scale,
    // of a material
    BaseColor,
    Metallic,
    Roughness,
    Emissive,
}

impl Property {
    pub const OBJECT: [Property; 3] = [Property::Translation, Property::Rotation, Property::Scale];
    pub const MATERIAL: [Property; 4] = [
        Property::BaseColor,
        Property::Metallic,
        Property::Roughness,
        Property::Emissive,
    ];

    /// How many numbers a value has.
    pub fn dims(self) -> usize {
        match self {
            Property::Translation | Property::Scale | Property::Emissive => 3,
            Property::Rotation | Property::BaseColor => 4,
            Property::Metallic | Property::Roughness => 1,
        }
    }

    /// The short name in files.
    pub fn name(self) -> &'static str {
        match self {
            Property::Translation => "translation",
            Property::Rotation => "rotation",
            Property::Scale => "scale",
            Property::BaseColor => "base-color",
            Property::Metallic => "metallic",
            Property::Roughness => "roughness",
            Property::Emissive => "emissive",
        }
    }

    pub fn from_name(name: &str) -> Option<Property> {
        Property::OBJECT
            .into_iter()
            .chain(Property::MATERIAL)
            .find(|p| p.name() == name)
    }

    /// The name people read.
    pub fn label(self) -> &'static str {
        match self {
            Property::Translation => "Location",
            Property::Rotation => "Quaternion",
            Property::Scale => "Scale",
            Property::BaseColor => "Base Color",
            Property::Metallic => "Metallic",
            Property::Roughness => "Roughness",
            Property::Emissive => "Emissive",
        }
    }

    pub fn of_material(self) -> bool {
        Property::MATERIAL.contains(&self)
    }
}

/// The object or material a channel animates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    Object(ObjectId),
    /// An index into `Scene::materials`.
    Material(usize),
}

/// A value at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    /// Seconds.
    pub time: f32,
    /// The first `Property::dims` numbers are used; the rest are 0.
    pub value: [f32; 4],
    /// How the value goes on to the next key.
    pub interp: Interp,
    /// Value per second, for cubic curves.
    pub in_tangent: [f32; 4],
    pub out_tangent: [f32; 4],
}

impl Key {
    /// A linear key.
    pub fn new(time: f32, value: [f32; 4]) -> Key {
        Key {
            time,
            value,
            interp: Interp::Linear,
            in_tangent: [0.0; 4],
            out_tangent: [0.0; 4],
        }
    }

    pub fn with_interp(mut self, interp: Interp) -> Key {
        self.interp = interp;
        self
    }
}

/// The keys of one property of one target.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub target: Target,
    pub property: Property,
    /// Sorted by time; no two at the same time.
    pub keys: Vec<Key>,
}

/// Two keys closer than this are at the same time (a 100th of a frame at
/// 100 frames per second).
pub const SAME_TIME: f32 = 1e-4;

impl Channel {
    pub fn new(target: Target, property: Property) -> Channel {
        Channel {
            target,
            property,
            keys: Vec::new(),
        }
    }

    /// Sort the keys by time and keep the last of keys at the same time.
    pub fn sort_keys(&mut self) {
        self.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut out: Vec<Key> = Vec::with_capacity(self.keys.len());
        for k in self.keys.drain(..) {
            match out.last_mut() {
                Some(last) if (k.time - last.time).abs() < SAME_TIME => *last = k,
                _ => out.push(k),
            }
        }
        self.keys = out;
    }

    /// Put a key at `time`: a new one, or the value of the one there. A
    /// new key takes the interpolation of the key before it.
    pub fn set_key(&mut self, time: f32, mut value: [f32; 4]) {
        let at = self.keys.partition_point(|k| k.time < time - SAME_TIME);
        if self.property == Property::Rotation {
            // turn the short way from the key before
            let before = at.checked_sub(1).and_then(|i| self.keys.get(i));
            if let Some(b) = before
                && (0..4).map(|d| b.value[d] * value[d]).sum::<f32>() < 0.0
            {
                value = value.map(|v| -v);
            }
        }
        match self.keys.get_mut(at) {
            Some(k) if (k.time - time).abs() < SAME_TIME => k.value = value,
            _ => {
                let interp = at
                    .checked_sub(1)
                    .and_then(|i| self.keys.get(i))
                    .map_or(Interp::Linear, |k| k.interp);
                self.keys.insert(at, Key::new(time, value).with_interp(interp));
            }
        }
    }

    /// The value at `time` (seconds). Before the first key it is the
    /// first value, after the last key the last one. `None` without keys.
    pub fn sample(&self, time: f32) -> Option<[f32; 4]> {
        let (first, last) = (self.keys.first()?, self.keys.last()?);
        if time <= first.time {
            return Some(first.value);
        }
        if time >= last.time {
            return Some(last.value);
        }
        let i = self.keys.partition_point(|k| k.time <= time) - 1;
        let (a, b) = (&self.keys[i], &self.keys[i + 1]);
        let span = b.time - a.time;
        let s = if span > 0.0 { (time - a.time) / span } else { 0.0 };
        let n = self.property.dims();
        let rotation = self.property == Property::Rotation;
        Some(match a.interp {
            Interp::Step => a.value,
            Interp::Linear if rotation => {
                let q = |v: [f32; 4]| Quat::new(v[0], v[1], v[2], v[3]);
                let r = q(a.value).slerp(q(b.value), s);
                [r.x, r.y, r.z, r.w]
            }
            Interp::Linear => {
                let mut v = a.value;
                for (d, x) in v.iter_mut().enumerate().take(n) {
                    *x += (b.value[d] - a.value[d]) * s;
                }
                v
            }
            Interp::Cubic => {
                let (s2, s3) = (s * s, s * s * s);
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                let mut v = [0.0; 4];
                for (d, x) in v.iter_mut().enumerate().take(n) {
                    *x = h00 * a.value[d]
                        + h10 * span * a.out_tangent[d]
                        + h01 * b.value[d]
                        + h11 * span * b.in_tangent[d];
                }
                if rotation {
                    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    if len > 0.0 {
                        v = v.map(|x| x / len);
                    }
                }
                v
            }
        })
    }

    /// The value of this channel's property on its target now, if the
    /// target exists.
    pub fn current(&self, scene: &Scene) -> Option<[f32; 4]> {
        read(scene, self.target, self.property)
    }
}

/// The value of `property` of `target` in `scene`.
pub fn read(scene: &Scene, target: Target, property: Property) -> Option<[f32; 4]> {
    let v3 = |v: Vec3| [v.x, v.y, v.z, 0.0];
    match target {
        Target::Object(id) => {
            let t = scene.get(id)?.transform;
            match property {
                Property::Translation => Some(v3(t.translation)),
                Property::Rotation => Some([t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]),
                Property::Scale => Some(v3(t.scale)),
                _ => None,
            }
        }
        Target::Material(i) => {
            let m = scene.materials.get(i)?;
            match property {
                Property::BaseColor => Some(m.base_color),
                Property::Metallic => Some([m.metallic, 0.0, 0.0, 0.0]),
                Property::Roughness => Some([m.roughness, 0.0, 0.0, 0.0]),
                Property::Emissive => Some([m.emissive[0], m.emissive[1], m.emissive[2], 0.0]),
                _ => None,
            }
        }
    }
}

/// Set `property` of `target` to `v`. True if something changed.
pub fn write(scene: &mut Scene, target: Target, property: Property, v: [f32; 4]) -> bool {
    match target {
        Target::Object(id) => {
            let Some(o) = scene.get_mut(id) else { return false };
            let t = &mut o.transform;
            let before = *t;
            match property {
                Property::Translation => t.translation = Vec3::new(v[0], v[1], v[2]),
                Property::Rotation => t.rotation = Quat::new(v[0], v[1], v[2], v[3]).normalize(),
                Property::Scale => t.scale = Vec3::new(v[0], v[1], v[2]),
                _ => return false,
            }
            *t != before
        }
        Target::Material(i) => {
            let Some(m) = scene.materials.get_mut(i) else { return false };
            let before = m.clone();
            match property {
                Property::BaseColor => m.base_color = v,
                Property::Metallic => m.metallic = v[0],
                Property::Roughness => m.roughness = v[0],
                Property::Emissive => m.emissive = [v[0], v[1], v[2]],
                _ => return false,
            }
            *m != before
        }
    }
}

/// A named set of channels that play together.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: String,
    pub channels: Vec<Channel>,
    /// The part that plays, in seconds: first and last time.
    pub range: (f32, f32),
}

impl Animation {
    /// An empty animation that plays from 0 to `end` seconds.
    pub fn new(name: impl Into<String>, end: f32) -> Animation {
        Animation {
            name: name.into(),
            channels: Vec::new(),
            range: (0.0, end),
        }
    }

    /// The time of the last key (0 without keys).
    pub fn duration(&self) -> f32 {
        self.channels
            .iter()
            .filter_map(|c| c.keys.last())
            .map(|k| k.time)
            .fold(0.0, f32::max)
    }

    /// The first and last key time of all channels.
    pub fn key_span(&self) -> Option<(f32, f32)> {
        let first = self.channels.iter().filter_map(|c| c.keys.first()).map(|k| k.time);
        let last = self.channels.iter().filter_map(|c| c.keys.last()).map(|k| k.time);
        Some((first.reduce(f32::min)?, last.reduce(f32::max)?))
    }

    pub fn channel(&self, target: Target, property: Property) -> Option<&Channel> {
        self.channels.iter().find(|c| c.target == target && c.property == property)
    }

    /// The channel of `property` of `target`, made when there is none.
    pub fn channel_mut(&mut self, target: Target, property: Property) -> &mut Channel {
        let at = match self.channels.iter().position(|c| c.target == target && c.property == property) {
            Some(at) => at,
            None => {
                self.channels.push(Channel::new(target, property));
                self.channels.len() - 1
            }
        };
        &mut self.channels[at]
    }

    /// Put a key with the current value of `property` of `target` at
    /// `time`. False when the target does not have the property.
    pub fn key_current(&mut self, scene: &Scene, target: Target, property: Property, time: f32) -> bool {
        let Some(v) = read(scene, target, property) else { return false };
        self.channel_mut(target, property).set_key(time, v);
        true
    }

    /// Give every animated property its value at `time`. True if
    /// something changed.
    pub fn apply(&self, scene: &mut Scene, time: f32) -> bool {
        let mut changed = false;
        for c in &self.channels {
            if let Some(v) = c.sample(time) {
                changed |= write(scene, c.target, c.property, v);
            }
        }
        changed
    }

    /// The targets with keys, in the order they first appear.
    pub fn targets(&self) -> Vec<Target> {
        let mut out: Vec<Target> = Vec::new();
        for c in &self.channels {
            if !out.contains(&c.target) {
                out.push(c.target);
            }
        }
        out
    }
}

/// The joints of a skin: objects of the scene, with the matrices that take
/// a mesh from its bind pose into the space of each joint.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: String,
    pub joints: Vec<ObjectId>,
    /// One per joint; identity when the file gave none.
    pub inverse_bind: Vec<Mat4>,
}

/// Per vertex of a mesh: four joints (indices into `Skin::joints`) and
/// their weights. The lists are as long as the mesh has vertices; after an
/// edit that adds or removes vertices they do not fit and the mesh is
/// drawn without skinning.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinWeights {
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

impl SkinWeights {
    /// The weights fit a mesh with `vertices` vertices.
    pub fn fits(&self, vertices: usize) -> bool {
        self.joints.len() == vertices && self.weights.len() == vertices
    }

    /// The skinning matrix of vertex `v`: the sum of the joint matrices
    /// times their weights.
    pub fn matrix(&self, v: usize, joint_matrices: &[Mat4]) -> Mat4 {
        let mut out = [0.0f32; 16];
        let mut total = 0.0;
        for (j, w) in self.joints[v].iter().zip(self.weights[v]) {
            let Some(m) = joint_matrices.get(*j as usize).filter(|_| w != 0.0) else { continue };
            for (o, x) in out.iter_mut().zip(m.0) {
                *o += x * w;
            }
            total += w;
        }
        if total <= 0.0 {
            return Mat4::IDENTITY;
        }
        // weights that do not add up to 1 are made to
        Mat4(out.map(|x| x / total))
    }
}

/// The skin of an object: which skin, and the weights of its vertices.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinBinding {
    /// An index into `Scene::skins`.
    pub skin: usize,
    pub weights: std::sync::Arc<SkinWeights>,
}

impl Scene {
    /// Give the properties animation `index` animates their values at
    /// `time` (seconds). True if something changed.
    pub fn play(&mut self, index: usize, time: f32) -> bool {
        let animations = std::mem::take(&mut self.animations);
        let changed = animations.get(index).is_some_and(|a| a.apply(self, time));
        self.animations = animations;
        changed
    }

    /// The joint matrices of a skinned object, in the space of the object:
    /// `inverse(world(object)) * world(joint) * inverse_bind`. `None` when
    /// the object has no skin.
    pub fn joint_matrices(&self, id: ObjectId) -> Option<Vec<Mat4>> {
        let binding = self.get(id)?.skin.as_ref()?;
        let skin = self.skins.get(binding.skin)?;
        let to_object = self.world_matrix(id).inverse().unwrap_or(Mat4::IDENTITY);
        Some(
            skin.joints
                .iter()
                .zip(&skin.inverse_bind)
                .map(|(&j, ibm)| to_object.mul(&self.world_matrix(j)).mul(ibm))
                .collect(),
        )
    }

    /// The positions of a skinned object's mesh in its current pose, in
    /// object space. `None` when it has no skin or the weights do not fit.
    pub fn skinned_positions(&self, id: ObjectId) -> Option<Vec<Vec3>> {
        let o = self.get(id)?;
        let mesh = o.mesh.as_deref()?;
        let weights = &o.skin.as_ref()?.weights;
        if !weights.fits(mesh.vertex_count()) {
            return None;
        }
        let mats = self.joint_matrices(id)?;
        Some(
            mesh.positions()
                .iter()
                .enumerate()
                .map(|(v, p)| weights.matrix(v, &mats).transform_point(*p))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Object;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn linear_step_and_cubic() {
        let mut c = Channel::new(Target::Object(ObjectId(0)), Property::Translation);
        c.keys = vec![Key::new(0.0, [0.0, 0.0, 0.0, 0.0]), Key::new(2.0, [4.0, 2.0, 0.0, 0.0])];
        assert!(close(c.sample(1.0).unwrap(), [2.0, 1.0, 0.0, 0.0]));
        assert!(close(c.sample(-1.0).unwrap(), [0.0; 4]));
        assert!(close(c.sample(5.0).unwrap(), [4.0, 2.0, 0.0, 0.0]));
        c.keys[0].interp = Interp::Step;
        assert!(close(c.sample(1.9).unwrap(), [0.0; 4]));
        // cubic with tangents of the straight line is the straight line
        c.keys[0].interp = Interp::Cubic;
        c.keys[0].out_tangent = [2.0, 1.0, 0.0, 0.0];
        c.keys[1].in_tangent = [2.0, 1.0, 0.0, 0.0];
        assert!(close(c.sample(0.5).unwrap(), [1.0, 0.5, 0.0, 0.0]));
        // flat tangents: an ease, a quarter of the way in at s = 0.25 is less
        c.keys[0].out_tangent = [0.0; 4];
        c.keys[1].in_tangent = [0.0; 4];
        let v = c.sample(0.5).unwrap();
        assert!((v[0] - 4.0 * (3.0 * 0.0625 - 2.0 * 0.015625)).abs() < 1e-5);
        assert!(c.sample(0.5).unwrap()[0] < 1.0);
        assert!(Channel::new(Target::Material(0), Property::Metallic).sample(0.0).is_none());
    }

    #[test]
    fn rotations_turn_the_short_way() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let mut c = Channel::new(Target::Object(ObjectId(0)), Property::Rotation);
        c.set_key(0.0, [0.0, 0.0, 0.0, 1.0]);
        // a quarter turn around y, given with the sign of the long way
        c.set_key(1.0, [0.0, -half, 0.0, -half]);
        assert!(c.keys[1].value[3] > 0.0, "flipped to the short way");
        let mid = c.sample(0.5).unwrap();
        let eighth = (std::f32::consts::PI / 8.0).sin();
        assert!((mid[1] - eighth).abs() < 1e-5, "{mid:?}");
        // the same time again sets the value
        c.set_key(1.0, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(c.keys.len(), 2);
    }

    #[test]
    fn apply_and_key_current() {
        let mut scene = Scene::new();
        let id = scene.add(Object::new("a"), None);
        let mat = scene.add_material(crate::Material::named("m"));
        let mut anim = Animation::new("Action", 2.0);
        assert!(anim.key_current(&scene, Target::Object(id), Property::Translation, 0.0));
        anim.channel_mut(Target::Object(id), Property::Translation).set_key(1.0, [2.0, 0.0, 0.0, 0.0]);
        anim.channel_mut(Target::Material(mat), Property::Roughness).set_key(1.0, [0.9, 0.0, 0.0, 0.0]);
        assert!(!anim.key_current(&scene, Target::Object(id), Property::Metallic, 0.0));
        assert!(anim.apply(&mut scene, 0.5));
        assert_eq!(scene.get(id).unwrap().transform.translation, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(scene.materials[mat].roughness, 0.9);
        assert!(!anim.apply(&mut scene, 0.5), "nothing changed");
        assert_eq!(anim.duration(), 1.0);
        assert_eq!(anim.key_span(), Some((0.0, 1.0)));
        assert_eq!(anim.targets(), [Target::Object(id), Target::Material(mat)]);
    }

    #[test]
    fn skin_bends_a_mesh() {
        use crate::polymesh::PolyMesh;
        use std::sync::Arc;
        // two joints: a root at the origin and a tip one unit up
        let mut scene = Scene::new();
        let root = scene.add(Object::new("root"), None);
        let mut tip = Object::new("tip");
        tip.transform.translation = Vec3::Y;
        let tip = scene.add(tip, Some(root));
        let mut mesh = PolyMesh::new();
        for y in [0.0, 1.0, 2.0] {
            mesh.add_vertex(Vec3::new(0.0, y, 0.0));
        }
        let mut body = Object::with_mesh("body", mesh);
        let weights = SkinWeights {
            joints: vec![[0, 0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0]],
            weights: vec![[1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]],
        };
        body.skin = Some(SkinBinding { skin: 0, weights: Arc::new(weights) });
        let body = scene.add(body, None);
        scene.skins.push(Skin {
            name: "skin".into(),
            joints: vec![root, tip],
            inverse_bind: vec![Mat4::IDENTITY, Mat4::translation(-Vec3::Y)],
        });
        // the bind pose gives the mesh as it is
        let rest = scene.skinned_positions(body).unwrap();
        assert!(rest.iter().zip([0.0, 1.0, 2.0]).all(|(p, y)| p.distance(Vec3::new(0.0, y, 0.0)) < 1e-5));
        // turn the tip a quarter around z: the top vertex swings to -x
        scene.get_mut(tip).unwrap().transform.rotation = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
        let bent = scene.skinned_positions(body).unwrap();
        assert!(bent[0].distance(Vec3::ZERO) < 1e-5);
        assert!(bent[2].distance(Vec3::new(-1.0, 1.0, 0.0)) < 1e-5, "{:?}", bent[2]);
        // the middle vertex is half way between the two poses of its point
        assert!(bent[1].distance(Vec3::new(0.0, 1.0, 0.0)) < 1e-5);
        // moving the whole body moves nothing in its own space
        scene.get_mut(body).unwrap().transform.translation = Vec3::X * 5.0;
        scene.get_mut(root).unwrap().transform.translation = Vec3::X * 5.0;
        assert!(scene.skinned_positions(body).unwrap()[2].distance(Vec3::new(-1.0, 1.0, 0.0)) < 1e-4);
    }
}
