//! A frame's draw list: instanced rectangles and glyph quads, in layers
//! (each layer draws its rectangles, then its glyphs, over the one below).
//! Callers draw in logical pixels relative to an origin (each pane draws
//! as if it had the window to itself); instances come out in physical
//! pixels, `scale` per logical one.

use crate::theme::Color;
use crate::units::{Layout, Pixels, Point, Scale};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RectInstance {
    pub bounds: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub border_color: [f32; 4],
    pub radii: [f32; 4],
    pub params: [f32; 4],
    pub clip: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GlyphInstance {
    pub rect: [f32; 4],
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub clip: [f32; 4],
}

#[derive(Default)]
pub struct Layer {
    pub rects: Vec<RectInstance>,
    pub glyphs: Vec<GlyphInstance>,
}

pub const LAYER_CONTENT: usize = 0;
pub const LAYER_OVERLAY: usize = 1;

pub struct Scene {
    pub layers: [Layer; 2],
    pub clear: Color,
    pub width: f32,
    pub height: f32,
    /// Physical pixels per layout point (see `pixels`).
    scale: f32,
    origin: (f32, f32),
    layer: usize,
    /// How opaque what's drawn next is, of its own opacity: under 1 while
    /// a menu or a toast fades in or out.
    fade: f32,
    /// In logical pixels, window-relative.
    clips: Vec<[f32; 4]>,
    /// Where the focused text cursor is (logical pixels, window-relative),
    /// for an input method to put its candidates beside.
    pub caret: Option<Rect>,
}

/// A rounded rectangle, optionally bordered or with a vertical gradient.
#[derive(Clone, Copy)]
pub struct Quad {
    pub rect: Rect,
    pub color: Color,
    pub color2: Option<Color>,
    pub border: f32,
    pub border_color: Color,
    pub radius: [f32; 4],
}

impl Quad {
    pub fn new(rect: Rect, color: Color) -> Quad {
        Quad { rect, color, color2: None, border: 0.0, border_color: Color::TRANSPARENT, radius: [0.0; 4] }
    }
    pub fn radius(mut self, r: f32) -> Quad {
        self.radius = [r; 4];
        self
    }
    pub fn border(mut self, width: f32, color: Color) -> Quad {
        self.border = width;
        self.border_color = color;
        self
    }
}

impl Scene {
    pub fn new() -> Scene {
        Scene {
            layers: [Layer::default(), Layer::default()],
            clear: Color::TRANSPARENT,
            width: 0.0,
            height: 0.0,
            scale: 1.0,
            origin: (0.0, 0.0),
            caret: None,
            layer: 0,
            fade: 1.0,
            clips: Vec::new(),
        }
    }

    pub fn reset(&mut self, width: f32, height: f32, scale: Scale<Layout, Pixels>, clear: Color) {
        self.scale = scale.factor();
        self.origin = (0.0, 0.0);
        for layer in &mut self.layers {
            layer.rects.clear();
            layer.glyphs.clear();
        }
        self.width = width;
        self.height = height;
        self.clear = clear;
        self.layer = LAYER_CONTENT;
        self.fade = 1.0;
        self.clips.clear();
        self.caret = None;
    }

    pub fn mark_caret(&mut self, rect: Rect) {
        self.caret = Some(self.place(rect));
    }

    /// The frame's size in physical pixels.
    pub fn pixel_size(&self) -> (u32, u32) {
        (((self.width * self.scale).round() as u32).max(1), ((self.height * self.scale).round() as u32).max(1))
    }

    /// Draws what follows `fade` as opaque as its colors say (1 again to
    /// stop), so a whole menu can fade as one.
    pub fn set_fade(&mut self, fade: f32) {
        self.fade = fade.clamp(0.0, 1.0);
    }

    pub fn set_layer(&mut self, layer: usize) {
        self.layer = layer;
    }

    /// Where (0, 0) is for what's drawn next, in window coordinates.
    pub fn set_origin(&mut self, x: f32, y: f32) {
        self.origin = (x, y);
    }

    /// The point nearest (x, y) that sits on a whole physical pixel. A grid
    /// of cells placed from it tiles exactly. Placed from a point half a
    /// pixel off (zoom 1.1 puts one there every tenth pixel), each row
    /// rounds on its own and one can land a pixel away from its neighbor,
    /// showing as a thin line through block characters.
    pub fn snap(&self, at: Point<Layout>) -> Point<Layout> {
        let (ox, oy) = self.origin;
        let window = self.pixel_scale().snap_point(Point::new(at.x + ox, at.y + oy));
        Point::new(window.x - ox, window.y - oy)
    }

    /// Layout points to the frame's physical pixels.
    pub fn pixel_scale(&self) -> Scale<Layout, Pixels> {
        Scale::new(self.scale)
    }

    fn clip(&self) -> [f32; 4] {
        *self.clips.last().unwrap_or(&[0.0, 0.0, self.width, self.height])
    }

    /// The current clip in physical pixels, for the shaders.
    fn pixel_clip(&self) -> [f32; 4] {
        self.clip().map(|v| v * self.scale)
    }

    pub fn push_clip(&mut self, rect: Rect) {
        let rect = self.place(rect);
        let [x0, y0, x1, y1] = self.clip();
        self.clips.push([x0.max(rect.x), y0.max(rect.y), x1.min(rect.right()), y1.min(rect.bottom())]);
    }

    /// A local rectangle in window coordinates.
    fn place(&self, rect: Rect) -> Rect {
        Rect::new(rect.x + self.origin.0, rect.y + self.origin.1, rect.w, rect.h)
    }

    fn pixels(&self, rect: Rect) -> [f32; 4] {
        let s = self.scale;
        [rect.x * s, rect.y * s, rect.w * s, rect.h * s]
    }

    /// Pixel-aligned bounds for a plain fill. Two fills that meet at a
    /// fractional pixel would each cover part of it, letting the background
    /// show through as a one-pixel seam (between terminal rows, at
    /// fractional zoom); rounded to the same pixel edge, they tile exactly.
    fn fill_pixels(&self, rect: Rect) -> [f32; 4] {
        let s = self.scale;
        let left = (rect.x * s).round();
        let top = (rect.y * s).round();
        let right = ((rect.x + rect.w) * s).round();
        let bottom = ((rect.y + rect.h) * s).round();
        [left, top, right - left, bottom - top]
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn visible(&self, rect: &Rect) -> bool {
        let [x0, y0, x1, y1] = self.clip();
        rect.w > 0.0 && rect.h > 0.0 && rect.right() > x0 && rect.x < x1 && rect.bottom() > y0 && rect.y < y1
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.quad(Quad::new(rect, color));
    }

    pub fn quad(&mut self, quad: Quad) {
        let rect = self.place(quad.rect);
        if !self.visible(&rect) || (quad.color.a <= 0.0 && quad.border_color.a <= 0.0) {
            return;
        }
        let clip = self.pixel_clip();
        let s = self.scale;
        // A plain fill has no rounded edge to anti-alias, so snapping its
        // bounds keeps adjacent fills seamless.
        let plain = quad.radius == [0.0; 4] && quad.border == 0.0;
        let bounds = if plain { self.fill_pixels(rect) } else { self.pixels(rect) };
        self.layers[self.layer].rects.push(RectInstance {
            bounds,
            color: quad.color.alpha(self.fade).to_array(),
            color2: quad.color2.unwrap_or(quad.color).alpha(self.fade).to_array(),
            border_color: quad.border_color.alpha(self.fade).to_array(),
            radii: quad.radius.map(|r| r * s),
            params: [quad.border * s, 0.0, 0.0, 0.0],
            clip,
        });
    }

    /// A soft drop shadow under a rounded rectangle.
    pub fn shadow(&mut self, rect: Rect, color: Color, radius: f32, sigma: f32) {
        let rect = self.place(rect);
        let clip = self.pixel_clip();
        let s = self.scale;
        let color = color.alpha(self.fade);
        self.layers[self.layer].rects.push(RectInstance {
            bounds: self.pixels(rect),
            color: color.to_array(),
            color2: color.to_array(),
            border_color: [0.0; 4],
            radii: [radius * s; 4],
            params: [0.0, (sigma * s).max(0.5), 0.0, 0.0],
            clip,
        });
    }

    /// A glyph bitmap; its top-left snaps to a physical pixel so the atlas
    /// texels land 1:1.
    pub fn glyph(&mut self, rect: Rect, uv: [f32; 4], color: Color) {
        let rect = self.place(rect);
        if !self.visible(&rect) {
            return;
        }
        let clip = self.pixel_clip();
        let s = self.scale;
        self.layers[self.layer].glyphs.push(GlyphInstance {
            rect: [(rect.x * s).round(), (rect.y * s).round(), (rect.w * s).round(), (rect.h * s).round()],
            uv,
            color: color.alpha(self.fade).to_array(),
            clip,
        });
    }

    /// A color emoji from the color atlas (macOS), faded by `alpha`.
    pub fn color_glyph(&mut self, rect: Rect, uv: [f32; 4], alpha: f32) {
        // The shaders take a negative red as "sample the color atlas".
        self.glyph(rect, uv, Color { r: -1.0, g: 0.0, b: 0.0, a: alpha });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At a fractional zoom, adjacent row fills must land on whole pixels
    /// and share an edge, or a one-pixel seam shows the background through.
    #[test]
    fn plain_fills_snap_and_tile_at_fractional_scale() {
        let mut scene = Scene::new();
        scene.reset(800.0, 600.0, Scale::new(1.21), Color::TRANSPARENT);
        scene.set_origin(14.0, 60.0);
        let height = 25.0 / 1.21;
        let color = Color::hex(0xffffff);
        scene.fill(Rect::new(0.0, 0.0, 500.0, height), color);
        scene.fill(Rect::new(0.0, height, 500.0, height), color);

        let rects = &scene.layers[LAYER_CONTENT].rects;
        assert_eq!(rects.len(), 2);
        for rect in rects {
            for value in rect.bounds {
                assert_eq!(value, value.round(), "fill bounds {value} is not on a pixel");
            }
        }
        let first = rects[0].bounds;
        let second = rects[1].bounds;
        assert_eq!(first[1] + first[3], second[1], "rows do not share an edge");
    }

    /// Rows of cell-sized glyphs (block characters) must step by exactly
    /// one cell wherever the grid starts, or a one-pixel line shows between
    /// two of them. At zoom 1.1 a grid starting on a logical pixel ending in
    /// 5 starts half a physical pixel off, the case this covers.
    #[test]
    fn glyph_rows_tile_from_a_half_pixel_origin() {
        let scale = 1.1;
        let (cell_w, cell_h) = (10.0 / scale, 25.0 / scale);
        for start in 0..400 {
            let mut scene = Scene::new();
            scene.reset(1600.0, 4000.0, Scale::new(scale), Color::TRANSPARENT);
            scene.set_origin(280.0, 40.0);
            let Point { x: x0, y: y0, .. } = scene.snap(Point::new(14.0, start as f32));
            for row in 0..120 {
                let rect = Rect::new(x0 + row as f32 * cell_w, y0 + row as f32 * cell_h, cell_w, cell_h);
                scene.glyph(rect, [0.0; 4], Color::hex(0xffffff));
            }
            let glyphs = &scene.layers[LAYER_CONTENT].glyphs;
            assert_eq!(glyphs.len(), 120);
            for pair in glyphs.windows(2) {
                assert_eq!(pair[1].rect[0] - pair[0].rect[0], 10.0, "columns apart, grid at y {start}");
                assert_eq!(pair[1].rect[1] - pair[0].rect[1], 25.0, "rows apart, grid at y {start}");
            }
        }
    }

    /// A faded group keeps its colors and loses only opacity, glyphs from
    /// the color atlas (a negative red) included.
    #[test]
    fn fade_scales_opacity_only() {
        let mut scene = Scene::new();
        scene.reset(100.0, 100.0, Scale::new(1.0), Color::TRANSPARENT);
        scene.set_fade(0.5);
        scene.quad(Quad::new(Rect::new(0.0, 0.0, 10.0, 10.0), Color::hex(0xffffff)).border(1.0, Color::hex(0xff0000)));
        scene.color_glyph(Rect::new(0.0, 0.0, 10.0, 10.0), [0.0; 4], 1.0);
        let rect = scene.layers[LAYER_CONTENT].rects[0];
        assert_eq!((rect.color, rect.border_color[3]), ([1.0, 1.0, 1.0, 0.5], 0.5));
        assert_eq!(scene.layers[LAYER_CONTENT].glyphs[0].color, [-1.0, 0.0, 0.0, 0.5]);
        scene.reset(100.0, 100.0, Scale::new(1.0), Color::TRANSPARENT);
        scene.fill(Rect::new(0.0, 0.0, 10.0, 10.0), Color::hex(0xffffff));
        assert_eq!(scene.layers[LAYER_CONTENT].rects[0].color[3], 1.0, "a new frame starts opaque");
    }

    /// Rounded or bordered quads keep their fractional bounds for the
    /// shader to anti-alias.
    #[test]
    fn rounded_quads_are_not_snapped() {
        let mut scene = Scene::new();
        scene.reset(800.0, 600.0, Scale::new(1.21), Color::TRANSPARENT);
        scene.quad(Quad::new(Rect::new(0.0, 0.0, 10.5, 10.5), Color::hex(0xffffff)).radius(3.0));
        let bounds = scene.layers[LAYER_CONTENT].rects[0].bounds;
        assert_eq!(bounds[0], 0.0);
        assert_ne!(bounds[2], (10.5f32 * 1.21).round());
    }
}
