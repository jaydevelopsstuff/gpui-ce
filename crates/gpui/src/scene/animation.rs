//! Presentation-only animation. A scene owns all its geometry, including the
//! maximum painted bounds. No layout, event dispatch or entity access on a tick.
use super::*;
use crate::Motion;
use scheduler::Instant;
use std::rc::Rc;

/// A motion sampled at presentation time. Reuse the same start time across
/// renders and across primitives that need to move together.
#[derive(Clone)]
pub struct SceneAnimation {
    start: Instant,
    motion: Motion,
}

impl SceneAnimation {
    /// Play a motion relative to a monotonic timestamp.
    pub fn new(start: Instant, motion: Motion) -> Self {
        Self { start, motion }
    }

    /// Repeat in sync with the app's other periodic animations.
    pub fn repeating(cx: &crate::App, motion: Motion) -> Self {
        Self::new(cx.synced_animation_epoch, motion.repeat_forever())
    }
}

pub(crate) enum Geometry {
    Rotate {
        base: TransformationMatrix,
        center: Point<ScaledPixels>,
    },
    Quad(Box<dyn Fn(f32) -> Bounds<ScaledPixels> + Send + Sync>),
    Clip(Box<dyn Fn(f32) -> Bounds<ScaledPixels> + Send + Sync>),
    Path(Box<dyn Fn(f32) -> Path<Pixels> + Send + Sync>, f32),
}

pub(crate) struct AnimatedPrimitive {
    pub timing: SceneAnimation,
    pub bounds: Bounds<ScaledPixels>,
    pub geometry: Geometry,
}

/// The operation holds the original geometry for replay. Only this scene's
/// sorted primitive and its batch count change during presentation.
pub(super) struct Binding {
    pub animation: Rc<AnimatedPrimitive>,
    pub order: DrawOrder,
    pub index: usize,
    pub active: bool,
}

impl Scene {
    pub(super) fn bind_animations(&mut self) {
        for binding in &mut self.animations {
            let order = binding.order;
            binding.index = match binding.animation.geometry {
                Geometry::Quad(_) => self.quads.binary_search_by_key(&order, |q| q.order),
                Geometry::Clip(_) | Geometry::Path(..) => {
                    self.paths.binary_search_by_key(&order, |p| p.order)
                }
                Geometry::Rotate { .. } => self
                    .monochrome_sprites
                    .binary_search_by_key(&order, |s| s.order),
            }
            .expect("each animated primitive has its own draw order");
        }
    }

    /// Update just the animated primitives, including the exact final sample
    /// of a finite run. Returns whether another presentation is needed.
    pub(crate) fn advance_animations(&mut self, now: Instant, reduce_motion: bool) -> bool {
        let mut pending = false;
        for binding in &mut self.animations {
            // Invisible paths have no rasterization batch to resize and
            // invisible loops must not request another presentation.
            if !binding.active || self.render_plan.is_hidden(binding.order) {
                continue;
            }
            let animation = &binding.animation;
            let timing = &animation.timing;
            let t = if reduce_motion {
                binding.active = false;
                timing.motion.resting_progress().get()
            } else {
                let sample = timing
                    .motion
                    .sample(now.saturating_duration_since(timing.start));
                binding.active = sample.is_active;
                sample.progress.get()
            };
            pending |= binding.active;
            let index = binding.index;
            match &animation.geometry {
                Geometry::Rotate { base, center } => {
                    self.monochrome_sprites[index].transformation = TransformationMatrix::unit()
                        .translate(*center)
                        .rotate(crate::radians(t.fract() * std::f32::consts::TAU))
                        .translate(center.map(|p| ScaledPixels(-p.0)))
                        .compose(*base);
                }
                Geometry::Quad(sample) => {
                    self.quads[index].bounds = sample(t).intersect(&animation.bounds);
                }
                Geometry::Clip(sample) => {
                    self.paths[index].content_mask.bounds = sample(t);
                }
                Geometry::Path(sample, scale) => {
                    let path = &mut self.paths[index];
                    let before = path.vertices.len();
                    let geometry = sample(t);
                    path.vertices.clear();
                    path.vertices
                        .extend(geometry.vertices.iter().map(|v| v.scale(*scale)));
                    if path.vertices.len() != before {
                        self.render_plan
                            .resize_path(index, before, path.vertices.len());
                    }
                }
            }
        }
        pending
    }
}

#[cfg(test)]
#[path = "../../tests/scene/animation.rs"]
mod tests;
