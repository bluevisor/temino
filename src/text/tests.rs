use super::*;

#[test]
fn pictures_are_uploaded_again_after_text_metrics_change() {
    let mut text = TextSystem::new(14.0);
    // Exercise the color atlas on Linux too, where pictures normally use
    // the mosaic fallback instead of a GPU texture.
    text.color_atlas = Atlas::new(COLOR_ATLAS_SIZE, 4);
    let avatar = crate::picture::Picture::new(24, 24, [255, 0, 0, 255].repeat(24 * 24)).unwrap();
    let logo = crate::picture::Picture::new(14, 14, [0, 255, 0, 255].repeat(14 * 14)).unwrap();
    let mut scene = Scene::new();
    scene.reset(100.0, 100.0, 1.0, Color::TRANSPARENT);
    let face = Rect::new(10.0, 60.0, 22.0, 22.0);
    text.draw_picture(&mut scene, &avatar, face);

    // Zoom, font and line-spacing changes reset the shared texture. Agent
    // logos drawn first can then occupy the avatar's old texture slot.
    text.set_size(16.0);
    scene.reset(100.0, 100.0, 1.0, Color::TRANSPARENT);
    text.draw_picture(&mut scene, &logo, Rect::new(10.0, 10.0, 14.0, 14.0));
    text.draw_picture(&mut scene, &avatar, face);
    let uv = scene.layers[0].glyphs.last().unwrap().uv;
    let x = ((uv[0] + uv[2]) * 0.5 * COLOR_ATLAS_SIZE as f32) as usize;
    let y = ((uv[1] + uv[3]) * 0.5 * COLOR_ATLAS_SIZE as f32) as usize;
    let pixel = (y * COLOR_ATLAS_SIZE + x) * 4;
    assert_eq!(&text.color_atlas.pixels[pixel..pixel + 4], &[255, 0, 0, 255], "the avatar sampled another image");
}
