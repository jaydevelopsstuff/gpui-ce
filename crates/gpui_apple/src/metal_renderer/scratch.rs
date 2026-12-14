//! Keep a target through short gaps between effects. A continuously drawing
//! window must not extend the lifetime of targets that it no longer uses.
use super::MetalRenderer;
use gpui::ScenePlanRequirements;
use smallvec::SmallVec;
use std::time::{Duration, Instant};

const REUSE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
enum Target {
    Path,
    Scene,
    Blur,
    Snapshot,
    Group(usize),
}

#[derive(Default, PartialEq)]
struct Demand {
    path: bool,
    scene: bool,
    blur: bool,
    snapshot: bool,
    groups: usize,
}

impl Demand {
    fn needs(&self, target: Target) -> bool {
        match target {
            Target::Path => self.path,
            Target::Scene => self.scene,
            Target::Blur => self.blur,
            Target::Snapshot => self.snapshot,
            Target::Group(depth) => depth < self.groups,
        }
    }
}

#[derive(Default)]
pub(super) struct Scratch {
    active: Demand,
    // One entry per idle target, ordered by retirement time. The MSAA and
    // resolve textures are a pair, as are the blur ping and pong textures.
    idle: SmallVec<[(Target, Instant); 6]>,
}

impl Scratch {
    pub(super) fn update(&mut self, plan: &ScenePlanRequirements) {
        let next = Demand {
            path: plan.uses_path_target,
            scene: plan.backdrop_filter_count > 0,
            blur: plan.uses_blur_target,
            snapshot: plan.uses_backdrop_snapshot,
            groups: plan.isolated_target_count,
        };
        if next == self.active {
            return;
        }

        self.idle.retain(|&mut (target, _)| !next.needs(target));
        let deadline = Instant::now() + REUSE;
        for target in [Target::Path, Target::Scene, Target::Blur, Target::Snapshot] {
            if self.active.needs(target) && !next.needs(target) {
                self.idle.push((target, deadline));
            }
        }
        for depth in next.groups..self.active.groups {
            self.idle.push((Target::Group(depth), deadline));
        }
        self.active = next;
    }
}

impl MetalRenderer {
    /// The first time any currently unused intermediate can be reclaimed.
    pub fn scratch_deadline(&self) -> Option<Instant> {
        self.scratch.idle.first().map(|&(_, deadline)| deadline)
    }

    /// Drop expired intermediates, or all unused intermediates under pressure.
    /// Normal Metal command buffers retain encoded resources until completion.
    /// No GPU wait or follow-up presentation is needed.
    pub fn trim_scratch(&mut self, now: Instant, pressure: bool) {
        self.scratch.idle.retain(|&mut (target, deadline)| {
            if !pressure && deadline > now {
                return true;
            }
            match target {
                Target::Path => {
                    self.path_intermediate_texture = None;
                    self.path_intermediate_msaa_texture = None;
                }
                Target::Scene => self.scene_color_texture = None,
                Target::Blur => {
                    self.blur_ping_texture = None;
                    self.blur_pong_texture = None;
                }
                Target::Snapshot => self.backdrop_snapshot_texture = None,
                // Deeper targets became idle at the same time or earlier.
                Target::Group(depth) => self.group_textures.truncate(depth),
            }
            false
        });
    }
}
