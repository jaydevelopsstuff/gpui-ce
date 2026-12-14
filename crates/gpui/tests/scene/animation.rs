use super::*;
use crate::{AtlasTextureKind, TileId, px, size};
use std::time::Duration;

fn bounds() -> Bounds<ScaledPixels> {
    Bounds::new(
        Point::default(),
        size(ScaledPixels(100.), ScaledPixels(40.)),
    )
}

fn quad() -> Quad {
    Quad {
        bounds: bounds(),
        content_mask: ContentMask {
            bounds: bounds(),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn animate(scene: &mut Scene, primitive: impl Into<Primitive>, start: Instant, geometry: Geometry) {
    scene.insert(
        primitive.into(),
        Some(Rc::new(AnimatedPrimitive {
            timing: SceneAnimation::new(start, Motion::new(Duration::from_secs(1))),
            bounds: bounds(),
            geometry,
        })),
    );
}

#[test]
fn replay_rebinds_the_animation_and_delivers_the_final_value() {
    let mut scene = Scene::default();
    let start = Instant::now();
    scene.insert_primitive(quad());
    scene.push_layer(bounds());
    animate(
        &mut scene,
        quad(),
        start,
        Geometry::Quad(Box::new(|t| {
            let mut area = bounds();
            area.size.width.0 *= t;
            area
        })),
    );
    scene.pop_layer();
    scene.insert_primitive(quad());
    scene.finish();
    assert!(scene.advance_animations(start, false));
    assert_eq!(scene.quads[1].bounds.size.width.0, 0.);
    assert_eq!(scene.quads[2].bounds, bounds());
    let mut replay = Scene::default();
    replay.replay(1..4, &scene);
    replay.finish();
    assert!(replay.advance_animations(start + Duration::from_millis(500), false));
    assert_eq!(replay.quads[0].bounds.size.width.0, 50.);
    assert!(!replay.advance_animations(start + Duration::from_secs(1), false));
    assert_eq!(replay.quads[0].bounds, bounds());
    assert!(!scene.advance_animations(start, true));
    assert_eq!(scene.quads[1].bounds, bounds());
    scene.clear();
    assert!(!scene.advance_animations(start, false));
}

#[test]
fn varying_vertex_counts_match_a_fresh_plan_including_empty_batches() {
    let start = Instant::now();
    let mut scene = Scene::default();
    let mut path = Path::new(Point::default()).scale(1.);
    path.bounds = bounds();
    path.content_mask = quad().content_mask;
    animate(
        &mut scene,
        path,
        start,
        Geometry::Path(
            Box::new(|t| {
                let mut p = Path::new(Point::default());
                for i in 0..((t * 10.) as usize % 5) {
                    p.line_to(point(px(i as f32), px(2.)));
                }
                p
            }),
            2.,
        ),
    );
    scene.finish();
    for millis in [0, 200, 400, 500, 800, 1000] {
        let pending = scene.advance_animations(start + Duration::from_millis(millis), false);
        assert_eq!(pending, millis < 1000);
        let fresh = ScenePlan::build(&scene, Vec::new());
        assert_eq!(scene.render_plan().requirements(), fresh.requirements());
        assert_eq!(scene.render_commands(), fresh.commands());
    }
}

#[test]
fn rotation_preserves_center_and_wraps_without_accumulating_error() {
    let mut scene = Scene::default();
    let start = Instant::now();
    let center = bounds().center();
    let sprite = MonochromeSprite {
        order: 0,
        padding: 0,
        bounds: bounds(),
        content_mask: quad().content_mask,
        color: Default::default(),
        tile: AtlasTile {
            texture_id: AtlasTextureId {
                index: 0,
                kind: AtlasTextureKind::Monochrome,
            },
            tile_id: TileId(0),
            padding: 0,
            bounds: Default::default(),
        },
        transformation: TransformationMatrix::unit(),
    };
    scene.insert(
        sprite.into(),
        Some(Rc::new(AnimatedPrimitive {
            timing: SceneAnimation::new(
                start,
                Motion::new(Duration::from_secs(1)).repeat_forever(),
            ),
            bounds: bounds(),
            geometry: Geometry::Rotate {
                base: sprite.transformation,
                center,
            },
        })),
    );
    scene.finish();
    assert!(scene.advance_animations(start + Duration::from_millis(250), false));
    let matrix = scene.monochrome_sprites[0].transformation;
    let rotated = matrix.apply(point(px(51.), px(20.)));
    assert!((rotated.x.0 - 50.).abs() < 0.001);
    assert!((rotated.y.0 - 21.).abs() < 0.001);
    assert!(scene.advance_animations(start + Duration::from_secs(1), false));
    assert_eq!(
        scene.monochrome_sprites[0].transformation,
        sprite.transformation
    );
    assert!(!scene.advance_animations(start, true));
}

#[test]
fn clip_changes_leave_tessellation_and_batches_intact() {
    let start = Instant::now();
    let mut scene = Scene::default();
    let mut path = Path::new(Point::default());
    path.line_to(point(px(60.), px(20.)));
    path.line_to(point(px(50.), px(30.)));
    let mut path = path.scale(1.);
    path.content_mask = quad().content_mask;
    animate(
        &mut scene,
        path,
        start,
        Geometry::Clip(Box::new(|t| {
            let mut clip = bounds();
            clip.size.width.0 *= t;
            clip
        })),
    );
    scene.finish();
    let commands = scene.render_commands().to_vec();
    assert!(scene.advance_animations(start + Duration::from_millis(250), false));
    assert_eq!(scene.paths[0].clipped_bounds().size.width.0, 25.);
    assert!(!scene.advance_animations(start + Duration::from_secs(1), false));
    assert_eq!(scene.paths[0].clipped_bounds(), scene.paths[0].bounds);
    assert_eq!(scene.render_commands(), commands);
}

#[gpui::test]
fn presentation_rearms_without_invalidating_a_view(cx: &mut crate::TestAppContext) {
    use crate::{
        Context, IntoElement, PaintQuad, Render, RequestFrameOptions, Styled, Window, canvas,
    };

    #[derive(Default)]
    struct View {
        renders: usize,
        stopped: bool,
    }
    impl Render for View {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            let stopped = self.stopped;
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    if !stopped {
                        window.paint_animated_quad(
                            PaintQuad::new(bounds).background(crate::white()),
                            SceneAnimation::repeating(cx, Motion::new(Duration::from_secs(1))),
                            move |_| bounds,
                        );
                    }
                },
            )
            .size(px(10.))
        }
    }

    let handle = cx.add_window(|_, _| View::default());
    let platform = cx.test_window(handle.into());
    let tick = || {
        platform.simulate_frame_request(RequestFrameOptions {
            require_presentation: true,
            ..Default::default()
        })
    };
    tick();
    let initial = handle.update(cx, |view, _, _| view.renders).unwrap();
    let wakes = platform.frame_wake_count();
    tick();
    assert!(platform.frame_wake_count() > wakes);
    assert_eq!(
        handle.update(cx, |view, _, _| view.renders).unwrap(),
        initial
    );
    handle
        .update(cx, |view, window, cx| {
            assert!(!window.frame_pending());
            view.stopped = true;
            cx.notify();
        })
        .unwrap();
    tick();
    let wakes = platform.frame_wake_count();
    platform.simulate_frame_request(RequestFrameOptions::default());
    assert_eq!(platform.frame_wake_count(), wakes);
}

fn group(opacity: f32, is_start: bool) -> FilterBoundary {
    FilterBoundary {
        order: 0,
        bounds: bounds(),
        content_mask: quad().content_mask,
        corner_radii: Corners::default(),
        corner_smoothing: 0.,
        filters: SmallVec::new(),
        opacity,
        is_start,
    }
}

#[test]
fn invisible_nested_group_suppresses_backdrops_and_animation_until_replayed() {
    let start = Instant::now();
    let mut scene = Scene::default();
    let backdrop = BackdropFilter {
        bounds: bounds(),
        content_mask: quad().content_mask,
        opacity: 1.,
        filters: smallvec::smallvec![ScaledFilter::Blur(ScaledPixels(4.))],
        ..Default::default()
    };
    scene.insert_primitive(group(0., true));
    let child_start = scene.len();
    scene.insert_primitive(group(0.5, true));
    scene.insert_primitive(backdrop.clone());
    let mut path = Path::new(Point::default()).scale(1.);
    path.bounds = bounds();
    path.content_mask = quad().content_mask;
    animate(
        &mut scene,
        path,
        start,
        Geometry::Path(
            Box::new(|_| {
                let mut p = Path::new(Point::default());
                p.line_to(point(px(5.), px(3.)));
                p.line_to(point(px(1.), px(4.)));
                p
            }),
            1.,
        ),
    );
    scene.insert_primitive(group(0.5, false));
    let child_end = scene.len();
    scene.insert_primitive(group(0., false));
    scene.finish();
    assert!(scene.render_commands().is_empty());
    assert_eq!(
        *scene.render_plan().requirements(),
        ScenePlanRequirements::default()
    );
    assert_eq!(scene.visible_backdrop_filters().count(), 0);
    assert!(!scene.advance_animations(start, false));

    let mut replay = Scene::default();
    replay.replay(child_start..child_end, &scene);
    replay.finish();
    assert_eq!(replay.visible_backdrop_filters().count(), 1);
    assert!(replay.advance_animations(start, false));
    assert!(replay.render_plan().requirements().uses_path_target);

    scene.clear();
    scene.insert_primitive(backdrop);
    scene.finish();
    assert_eq!(scene.visible_backdrop_filters().count(), 1);
}

#[test]
fn zero_groups_leave_siblings_fractional_opacity_and_unmatched_starts_intact() {
    let mut scene = Scene::default();
    scene.insert_primitive(group(0., true)); // unmatched, so inline
    scene.insert_primitive(quad());
    scene.insert_primitive(group(f32::EPSILON, true));
    for _ in 0..6 {
        scene.insert_primitive(group(0., true));
        scene.insert_primitive(quad());
        scene.insert_primitive(group(0., false));
    }
    scene.insert_primitive(quad());
    scene.insert_primitive(group(f32::EPSILON, false));
    scene.insert_primitive(quad());
    scene.finish();
    let req = scene.render_plan().requirements();
    assert_eq!(
        (req.isolated_filter_count, req.isolated_target_count),
        (1, 1)
    );
    let ranges: Vec<_> = scene
        .batches()
        .filter_map(|batch| match batch {
            PrimitiveBatch::Quads { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    assert_eq!(ranges, [0..1, 7..8, 8..9]);
}
