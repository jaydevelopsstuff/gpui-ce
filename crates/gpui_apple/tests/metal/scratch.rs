use super::*;
use gpui::{
    BackdropFilter, ContentMask, FilterBoundary, Quad, ScaledFilter, point, px, solid_background,
    white,
};
use std::time::Instant;

fn viewport() -> Size<DevicePixels> {
    size(DevicePixels(16), DevicePixels(16))
}

fn boundary(is_start: bool) -> FilterBoundary {
    let bounds = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(16.), ScaledPixels(16.)),
    );
    FilterBoundary {
        bounds,
        is_start,
        order: 0,
        opacity: 0.5,
        content_mask: ContentMask {
            bounds,
            ..Default::default()
        },
        corner_radii: Corners::default(),
        corner_smoothing: 0.,
        filters: SmallVec::new(),
    }
}

fn backdrop() -> BackdropFilter {
    BackdropFilter {
        bounds: boundary(true).bounds,
        content_mask: boundary(true).content_mask,
        filters: smallvec::smallvec![ScaledFilter::Blur(ScaledPixels(2.))],
        opacity: 1.,
        ..Default::default()
    }
}

fn scene(depth: usize, blur: bool) -> Scene {
    let mut scene = Scene::default();
    for _ in 0..depth {
        scene.insert_primitive(boundary(true));
    }
    if blur {
        scene.insert_primitive(backdrop());
    }
    for _ in 0..2 {
        scene.insert_primitive(Quad {
            bounds: boundary(true).bounds,
            content_mask: boundary(true).content_mask,
            background: solid_background(white()),
            ..Default::default()
        });
    }
    for _ in 0..depth {
        scene.insert_primitive(boundary(false));
    }
    scene.finish();
    scene
}

#[test]
fn group_opacity_is_applied_once_without_a_scene_copy() {
    let mut renderer = MetalRenderer::new_headless(Default::default());
    renderer.update_transparency(true);
    let group = scene(1, false);
    let direct = renderer.render_scene_to_image(&group, viewport()).unwrap();
    assert!(renderer.scene_color_texture.is_none());
    assert_eq!(renderer.group_textures.len(), 1);
    assert!(direct.get_pixel(8, 8).0[3].abs_diff(128) <= 1);

    // A previously allocated scene target must not change compositing.
    renderer
        .render_scene_to_image(&scene(2, true), viewport())
        .unwrap();
    assert!(renderer.backdrop_snapshot_texture.is_some());
    assert_eq!(
        renderer.render_scene_to_image(&group, viewport()).unwrap(),
        direct
    );
    renderer.trim_scratch(Instant::now(), true);
    assert_eq!(renderer.group_textures.len(), 1);
    assert!(renderer.scene_color_texture.is_none());
    assert!(renderer.backdrop_snapshot_texture.is_none());
    assert!(renderer.blur_ping_texture.is_none() && renderer.blur_pong_texture.is_none());
    assert_eq!(
        renderer.render_scene_to_image(&group, viewport()).unwrap(),
        direct
    );
}

#[test]
fn snapshots_only_for_backdrops_inheriting_a_parent() {
    let mut renderer = MetalRenderer::new_headless(Default::default());
    let mut separate = scene(1, false);
    separate.insert_primitive(backdrop());
    separate.finish();
    renderer
        .render_scene_to_image(&separate, viewport())
        .unwrap();
    assert!(renderer.backdrop_snapshot_texture.is_none());
    let mut content = scene(1, true);
    content.filter_boundaries[0]
        .filters
        .push(ScaledFilter::Blur(ScaledPixels(1.)));
    content.finish();
    renderer
        .render_scene_to_image(&content, viewport())
        .unwrap();
    assert!(renderer.backdrop_snapshot_texture.is_none());
    renderer
        .render_scene_to_image(&scene(1, true), viewport())
        .unwrap();
    assert!(renderer.backdrop_snapshot_texture.is_some());
}

#[test]
fn deadlines_survive_unrelated_frames_and_cancel_on_reuse_or_resize() {
    let mut renderer = MetalRenderer::new_headless(Default::default());
    let full = scene(3, true);
    let shallow = scene(1, false);
    renderer.prepare_intermediate_textures(&full, viewport());
    let texture = renderer.group_textures[2].clone();
    renderer.prepare_intermediate_textures(&shallow, viewport());
    let deadline = renderer.scratch_deadline().unwrap();
    renderer.prepare_intermediate_textures(&shallow, viewport());
    assert_eq!(renderer.scratch_deadline(), Some(deadline));
    renderer.trim_scratch(deadline - std::time::Duration::from_millis(1), false);
    renderer.prepare_intermediate_textures(&full, viewport());
    assert_eq!(renderer.scratch_deadline(), None);
    renderer.trim_scratch(deadline, false);
    assert_eq!(renderer.group_textures[2].as_ptr(), texture.as_ptr());
    renderer.prepare_intermediate_textures(&shallow, viewport());
    renderer.trim_scratch(renderer.scratch_deadline().unwrap(), false);
    assert_eq!(renderer.group_textures.len(), 1);
    assert!(renderer.blur_ping_texture.is_none());
    renderer.prepare_intermediate_textures(&scene(0, false), viewport());
    renderer.update_drawable_size(size(DevicePixels(32), DevicePixels(32)));
    assert_eq!(renderer.scratch_deadline(), None);
    assert!(renderer.group_textures.is_empty());
}

#[test]
fn path_and_multisample_targets_retire_together() {
    let mut renderer = MetalRenderer::new_headless(Default::default());
    let mut path = Path::new(point(px(1.), px(1.)));
    path.line_to(point(px(7.), px(1.)));
    path.line_to(point(px(4.), px(7.)));
    path.line_to(point(px(1.), px(1.)));
    path.content_mask.bounds = Bounds::new(point(px(0.), px(0.)), size(px(16.), px(16.)));
    let mut paths = Scene::default();
    paths.insert_primitive(path.scale(1.));
    paths.finish();
    renderer.prepare_intermediate_textures(&paths, viewport());
    assert!(renderer.path_intermediate_texture.is_some());
    renderer.prepare_intermediate_textures(&scene(0, true), viewport());
    renderer.trim_scratch(Instant::now(), true);
    assert!(renderer.path_intermediate_texture.is_none());
    assert!(renderer.path_intermediate_msaa_texture.is_none());
    assert!(renderer.scene_color_texture.is_some());
    assert!(renderer.blur_ping_texture.is_some() && renderer.blur_pong_texture.is_some());
}
