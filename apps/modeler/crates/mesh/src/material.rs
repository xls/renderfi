//! Materials: the glTF metallic-roughness model with its texture maps.
//!
//! A scene keeps its materials in a list (`Scene::materials`); an object
//! names one by its index (`Object::material`). Images are in
//! `Scene::textures`; a map ([`TexRef`]) names an image and says how it is
//! read: the sampler, the UV set and a UV transform.
//!
//! Colors: `base_color` and `emissive` are linear factors, as in glTF. The
//! texels of the base color and the emissive map are sRGB; the other maps
//! hold plain numbers (linear).

/// How texture coordinates outside 0..1 are read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    #[default]
    Repeat,
    Clamp,
    Mirror,
}

impl Wrap {
    pub fn name(self) -> &'static str {
        match self {
            Wrap::Repeat => "repeat",
            Wrap::Clamp => "clamp",
            Wrap::Mirror => "mirror",
        }
    }

    pub fn from_name(name: &str) -> Option<Wrap> {
        [Wrap::Repeat, Wrap::Clamp, Wrap::Mirror]
            .into_iter()
            .find(|w| w.name() == name)
    }
}

/// How the texels of a map are read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sampler {
    /// u, then v.
    pub wrap: [Wrap; 2],
    /// No smoothing between texels (glTF NEAREST).
    pub nearest: bool,
}

/// A change of the texture coordinates before a map is read (the glTF
/// extension KHR_texture_transform): scale, then turn, then move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvTransform {
    pub offset: [f32; 2],
    /// Radians, counter-clockwise in UV space.
    pub rotation: f32,
    pub scale: [f32; 2],
}

impl Default for UvTransform {
    fn default() -> UvTransform {
        UvTransform::IDENTITY
    }
}

impl UvTransform {
    pub const IDENTITY: UvTransform = UvTransform { offset: [0.0; 2], rotation: 0.0, scale: [1.0; 2] };

    pub fn is_identity(&self) -> bool {
        *self == UvTransform::default()
    }

    /// The transformed coordinates of `uv`.
    pub fn apply(&self, uv: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.rotation.sin_cos();
        let (x, y) = (uv[0] * self.scale[0], uv[1] * self.scale[1]);
        // the matrix of the extension: rows (c, s) and (-s, c)
        [
            c * x + s * y + self.offset[0],
            -s * x + c * y + self.offset[1],
        ]
    }
}

/// A texture map of a material: an image and how it is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexRef {
    /// An index into `Scene::textures`.
    pub image: usize,
    pub sampler: Sampler,
    /// Which set of texture coordinates (glTF `TEXCOORD_n`). A mesh in
    /// this crate has one set: the importer keeps the one the base color
    /// map reads.
    pub uv_set: u32,
    pub transform: UvTransform,
}

impl TexRef {
    /// Image `image`, read the default way.
    pub fn new(image: usize) -> TexRef {
        TexRef {
            image,
            sampler: Sampler { wrap: [Wrap::Repeat; 2], nearest: false },
            uv_set: 0,
            transform: UvTransform::IDENTITY,
        }
    }
}

/// How the alpha of the base color is used.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AlphaMode {
    /// Alpha is ignored.
    #[default]
    Opaque,
    /// A pixel shows when its alpha is at least the cutoff, else not.
    Mask(f32),
    /// See-through: blended with what is behind.
    Blend,
}

impl AlphaMode {
    pub fn name(self) -> &'static str {
        match self {
            AlphaMode::Opaque => "opaque",
            AlphaMode::Mask(_) => "mask",
            AlphaMode::Blend => "blend",
        }
    }
}

/// The texture maps of a material, by kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MapSlot {
    BaseColor,
    MetallicRoughness,
    Normal,
    Occlusion,
    Emissive,
}

impl MapSlot {
    pub const ALL: [MapSlot; 5] = [
        MapSlot::BaseColor,
        MapSlot::MetallicRoughness,
        MapSlot::Normal,
        MapSlot::Occlusion,
        MapSlot::Emissive,
    ];

    /// The short name in files and action names.
    pub fn name(self) -> &'static str {
        match self {
            MapSlot::BaseColor => "base",
            MapSlot::MetallicRoughness => "metal-rough",
            MapSlot::Normal => "normal",
            MapSlot::Occlusion => "occlusion",
            MapSlot::Emissive => "emissive",
        }
    }

    pub fn from_name(name: &str) -> Option<MapSlot> {
        MapSlot::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The texels are sRGB colors (base color, emissive), not numbers.
    pub fn is_srgb(self) -> bool {
        matches!(self, MapSlot::BaseColor | MapSlot::Emissive)
    }
}

/// How a surface looks (glTF metallic-roughness).
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// The material name from the file; may be empty.
    pub name: String,
    /// Red, green, blue, alpha in 0..1, linear.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Light the surface gives off, linear red, green, blue.
    pub emissive: [f32; 3],
    pub alpha: AlphaMode,
    /// Both sides are drawn and lit.
    pub double_sided: bool,
    pub base_map: Option<TexRef>,
    /// Green: roughness, blue: metallic (times the factors).
    pub metallic_roughness_map: Option<TexRef>,
    pub normal_map: Option<TexRef>,
    pub normal_scale: f32,
    /// Red: how much ambient light reaches the surface.
    pub occlusion_map: Option<TexRef>,
    pub occlusion_strength: f32,
    pub emissive_map: Option<TexRef>,
}

impl Default for Material {
    fn default() -> Material {
        Material::DEFAULT
    }
}

impl Material {
    /// What an object without a material looks like.
    pub const DEFAULT: Material = Material {
            name: String::new(),
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            alpha: AlphaMode::Opaque,
            double_sided: false,
            base_map: None,
            metallic_roughness_map: None,
            normal_map: None,
            normal_scale: 1.0,
            occlusion_map: None,
            occlusion_strength: 1.0,
            emissive_map: None,
    };

    /// A material with a name and the default values.
    pub fn named(name: impl Into<String>) -> Material {
        Material {
            name: name.into(),
            ..Material::default()
        }
    }

    pub fn map(&self, slot: MapSlot) -> Option<&TexRef> {
        match slot {
            MapSlot::BaseColor => self.base_map.as_ref(),
            MapSlot::MetallicRoughness => self.metallic_roughness_map.as_ref(),
            MapSlot::Normal => self.normal_map.as_ref(),
            MapSlot::Occlusion => self.occlusion_map.as_ref(),
            MapSlot::Emissive => self.emissive_map.as_ref(),
        }
    }

    pub fn map_mut(&mut self, slot: MapSlot) -> &mut Option<TexRef> {
        match slot {
            MapSlot::BaseColor => &mut self.base_map,
            MapSlot::MetallicRoughness => &mut self.metallic_roughness_map,
            MapSlot::Normal => &mut self.normal_map,
            MapSlot::Occlusion => &mut self.occlusion_map,
            MapSlot::Emissive => &mut self.emissive_map,
        }
    }

    /// Every map with its slot.
    pub fn maps(&self) -> impl Iterator<Item = (MapSlot, &TexRef)> {
        MapSlot::ALL
            .into_iter()
            .filter_map(|s| self.map(s).map(|m| (s, m)))
    }

    /// Every map, to change the image indices.
    pub fn maps_mut(&mut self) -> impl Iterator<Item = &mut TexRef> {
        [
            &mut self.base_map,
            &mut self.metallic_roughness_map,
            &mut self.normal_map,
            &mut self.occlusion_map,
            &mut self.emissive_map,
        ]
        .into_iter()
        .flatten()
    }
}

/// sRGB (0..1) to linear light.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light to sRGB (0..1).
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uv_transform_scales_turns_and_moves() {
        let t = UvTransform {
            offset: [0.5, 0.0],
            rotation: std::f32::consts::FRAC_PI_2,
            scale: [2.0, 2.0],
        };
        let [u, v] = t.apply([1.0, 0.0]);
        // (2, 0) turned: (0, -2), then moved
        assert!((u - 0.5).abs() < 1e-6 && (v + 2.0).abs() < 1e-6);
        assert!(UvTransform::default().is_identity());
    }

    #[test]
    fn srgb_round_trip() {
        for i in 0..=255 {
            let c = i as f32 / 255.0;
            assert!((linear_to_srgb(srgb_to_linear(c)) - c).abs() < 1e-5);
        }
        assert!((srgb_to_linear(0.5) - 0.214).abs() < 1e-3);
    }

    #[test]
    fn maps_by_slot() {
        let mut m = Material::named("m");
        *m.map_mut(MapSlot::Normal) = Some(TexRef::new(3));
        assert_eq!(m.maps().map(|(s, t)| (s, t.image)).collect::<Vec<_>>(), [(MapSlot::Normal, 3)]);
        for slot in MapSlot::ALL {
            assert_eq!(MapSlot::from_name(slot.name()), Some(slot));
        }
    }
}
