//! The bookkeeping of render targets, the same for every GPU backend.
//!
//! A backend keeps a [`TargetTable`] and gives it its texture type `T` and
//! its pass type `P` (see [`RenderTargets::Pass`](super::RenderTargets::Pass)).
//! The table knows the names, sizes and states of the targets and decides
//! what a frame must do. The backend only makes textures and records passes.

use super::TargetRenderer;
use crate::Image;
use crate::scene3d::Scene3d;
use std::collections::HashMap;
use std::sync::Arc;

/// Most render targets at one time.
pub const MAX_TARGETS: u32 = 64;

/// How a target gets its content when it is dirty.
pub enum TargetFill<P> {
    /// Only by `render_to_target`.
    None,
    /// The backend's built-in 3D pipeline.
    Scene(Scene3d),
    /// App code with the native API.
    Custom(TargetRenderer<P>),
}

/// One render target. `T` is the backend's texture.
pub struct Target<T, P> {
    /// `None` until a size is known.
    pub texture: Option<T>,
    pub width: u32,
    pub height: u32,
    /// The texture has content and can be read by the UI pass.
    pub ready: bool,
    /// The scene or custom renderer must draw again.
    pub dirty: bool,
    pub fill: TargetFill<P>,
}

impl<T, P> Default for Target<T, P> {
    fn default() -> Self {
        Target { texture: None, width: 0, height: 0, ready: false, dirty: false, fill: TargetFill::None }
    }
}

/// What a dirty target needs in this frame: given to the backend's closure
/// by [`TargetTable::fill_shown`].
pub struct FillJob<'a, T, P> {
    pub texture: &'a T,
    pub width: u32,
    pub height: u32,
    /// False the first time and after a resize: the texture has no content.
    pub ready: bool,
    /// Never `TargetFill::None`.
    pub fill: &'a mut TargetFill<P>,
}

/// All render targets of a renderer, by name.
pub struct TargetTable<T, P> {
    map: HashMap<String, Target<T, P>>,
}

impl<T, P> Default for TargetTable<T, P> {
    fn default() -> Self {
        TargetTable { map: HashMap::new() }
    }
}

impl<T, P> TargetTable<T, P> {
    pub fn get(&self, name: &str) -> Option<&Target<T, P>> {
        self.map.get(name)
    }

    /// The first step of `create_target`: the size the new texture must
    /// have, or `None` when the target already has this size. An error when
    /// there are too many targets.
    pub fn needs_texture(&self, name: &str, width: u32, height: u32) -> Result<Option<(u32, u32)>, String> {
        let size = (width.max(1), height.max(1));
        match self.map.get(name) {
            Some(t) if t.texture.is_some() && (t.width, t.height) == size => Ok(None),
            Some(_) => Ok(Some(size)),
            None if self.map.len() as u32 >= MAX_TARGETS => Err(format!("more than {MAX_TARGETS} render targets")),
            None => Ok(Some(size)),
        }
    }

    /// Take the texture out of a target that gets a new one (or `None`).
    /// The backend frees it, or uses parts of it again, once the GPU is idle.
    pub fn take_texture(&mut self, name: &str) -> Option<T> {
        self.map.get_mut(name).and_then(|t| t.texture.take())
    }

    /// The last step of `create_target`: the target has a new, empty
    /// texture of this size. It is dirty.
    pub fn set_texture(&mut self, name: &str, texture: T, width: u32, height: u32) {
        let target = self.entry(name);
        (target.texture, target.width, target.height) = (Some(texture), width, height);
        (target.ready, target.dirty) = (false, true);
    }

    /// Forget the target. The backend frees the returned texture.
    pub fn remove(&mut self, name: &str) -> Option<T> {
        self.map.remove(name).and_then(|t| t.texture)
    }

    /// Forget all targets and give their textures back, to free them.
    pub fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.map.drain().filter_map(|(_, t)| t.texture)
    }

    /// Size of the target's texture in device pixels.
    pub fn size(&self, name: &str) -> Option<(u32, u32)> {
        self.map.get(name).filter(|t| t.texture.is_some()).map(|t| (t.width, t.height))
    }

    pub fn mark_dirty(&mut self, name: &str) {
        if let Some(target) = self.map.get_mut(name) {
            target.dirty = true;
        }
    }

    /// Set how the target is filled. Makes the entry if it is missing (the
    /// texture may come later) and marks the target dirty.
    pub fn set_fill(&mut self, name: &str, fill: TargetFill<P>) {
        let target = self.entry(name);
        (target.fill, target.dirty) = (fill, true);
    }

    /// `render_to_target` drew into the target: it has content now.
    pub fn filled(&mut self, name: &str) {
        if let Some(target) = self.map.get_mut(name) {
            (target.ready, target.dirty) = (true, false);
        }
    }

    fn entry(&mut self, name: &str) -> &mut Target<T, P> {
        // no `String` is made for a target that exists
        if !self.map.contains_key(name) {
            self.map.insert(name.to_string(), Target::default());
        }
        self.map.get_mut(name).expect("just added")
    }

    /// The size the shared 3D images need in this frame: the largest dirty
    /// scene among the targets the frame shows (`Builder::targets`). `None`
    /// when no scene draws.
    pub fn scene_size(&self, shown: &[Arc<Image>]) -> Option<(u32, u32)> {
        let mut size = None::<(u32, u32)>;
        for image in shown {
            let Some(target) = image.target_name().and_then(|name| self.map.get(&**name)) else { continue };
            if target.dirty && matches!(target.fill, TargetFill::Scene(_)) {
                let (w, h) = size.unwrap_or((0, 0));
                size = Some((w.max(target.width), h.max(target.height)));
            }
        }
        size
    }

    /// Inside a frame, before the UI pass: run the scenes and custom
    /// renderers of the dirty targets the frame shows.
    ///
    /// - `shown` is `Builder::targets`. `bindings` gets, for each of them,
    ///   what the UI pass binds to show it: `binding(texture)`, or `empty`
    ///   (a transparent texture) for a target without content.
    /// - `usable(texture)` is false for the texture the frame itself draws
    ///   into: a target cannot show itself.
    /// - `fill(job)` records the pass that fills one target. An error stops
    ///   the frame; the target still counts as drawn, so a failing scene is
    ///   not tried again in every frame.
    ///
    /// Returns how many targets were filled.
    pub fn fill_shown<B: Copy, E>(
        &mut self,
        shown: &[Arc<Image>],
        bindings: &mut Vec<B>,
        empty: B,
        usable: impl Fn(&T) -> bool,
        binding: impl Fn(&T) -> B,
        mut fill: impl FnMut(FillJob<T, P>) -> Result<(), E>,
    ) -> Result<usize, E> {
        bindings.clear();
        let mut filled = 0;
        for image in shown {
            let target = image.target_name().and_then(|name| self.map.get_mut(&**name));
            let Some(target) = target else {
                bindings.push(empty);
                continue;
            };
            let Some(texture) = target.texture.as_ref().filter(|t| usable(t)) else {
                bindings.push(empty);
                continue;
            };
            if target.dirty && !matches!(target.fill, TargetFill::None) {
                let job = FillJob { texture, width: target.width, height: target.height, ready: target.ready, fill: &mut target.fill };
                let drawn = fill(job);
                (target.ready, target.dirty) = (true, false);
                drawn?;
                filled += 1;
            }
            bindings.push(if target.ready { binding(texture) } else { empty });
        }
        Ok(filled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Table = TargetTable<u32, ()>;

    fn shown(names: &[&str]) -> Vec<Arc<Image>> {
        names.iter().map(|n| Arc::new(Image::target(n, 8, 8))).collect()
    }

    #[test]
    fn a_target_gets_a_texture_once_per_size() {
        let mut t = Table::default();
        assert_eq!(t.needs_texture("a", 0, 5), Ok(Some((1, 5))));
        t.set_texture("a", 7, 1, 5);
        assert_eq!((t.needs_texture("a", 1, 5), t.size("a")), (Ok(None), Some((1, 5))));
        assert_eq!(t.needs_texture("a", 2, 5), Ok(Some((2, 5))));
        assert_eq!(t.take_texture("a"), Some(7));
        assert_eq!(t.size("a"), None);
        // a fill alone makes an entry without a texture
        t.set_fill("b", TargetFill::Scene(Scene3d::default()));
        assert_eq!((t.size("b"), t.needs_texture("b", 4, 4)), (None, Ok(Some((4, 4)))));
        for i in 2..MAX_TARGETS {
            t.set_texture(&format!("t{i}"), i, 1, 1);
        }
        assert!(t.needs_texture("one too many", 1, 1).is_err());
        assert!(t.needs_texture("a", 9, 9).is_ok(), "a known target can still change its size");
        assert_eq!(t.remove("t2"), Some(2));
        assert_eq!(t.drain().count() as u32, MAX_TARGETS - 3);
    }

    #[test]
    fn only_dirty_targets_with_a_fill_are_filled() {
        let mut t = Table::default();
        t.set_texture("scene", 1, 30, 20);
        t.set_fill("scene", TargetFill::Scene(Scene3d::default()));
        t.set_texture("plain", 2, 10, 10); // dirty, but nothing fills it
        t.set_texture("self", 3, 10, 10);
        t.set_fill("self", TargetFill::Scene(Scene3d::default()));
        let frame = shown(&["scene", "plain", "missing", "self"]);
        assert_eq!(t.scene_size(&frame), Some((30, 20)));
        let mut bindings = Vec::new();
        let mut calls = Vec::new();
        let run = |t: &mut Table, bindings: &mut Vec<u32>, calls: &mut Vec<(u32, bool)>| {
            t.fill_shown(&frame, bindings, 0, |tex| *tex != 3, |tex| *tex * 10, |job| {
                calls.push((*job.texture, job.ready));
                Ok::<(), ()>(())
            })
        };
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        // "plain" has no content yet, "self" is the frame's own texture
        assert_eq!((bindings.clone(), calls.clone()), (vec![10, 0, 0, 0], vec![(1, false)]));
        // not dirty: nothing runs
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(calls.len(), 1);
        t.filled("plain");
        t.mark_dirty("scene");
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        assert_eq!((bindings, calls), (vec![10, 20, 0, 0], vec![(1, false), (1, true)]));
        t.mark_dirty("scene");
        let failed = t.fill_shown(&frame, &mut Vec::new(), 0, |_| true, |tex| *tex, |_| Err("no"));
        assert_eq!(failed, Err("no"));
        assert!(!t.get("scene").unwrap().dirty, "a failed fill is not tried again");
    }
}
