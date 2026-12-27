//! Fonts, glyph rasterization (fontdue) and the R8 glyph atlas the GPU
//! samples. Box-drawing and block characters are drawn procedurally so they
//! join seamlessly across cells, as in Alacritty and Warp.

use std::collections::HashMap;

use fontdue::{Font, FontSettings};

use crate::scene::{Rect, Scene};
use crate::theme::Color;
use crate::units::{pieces, Cells, Layout, Pixels, Scale};

mod builtin;
use builtin::*;

pub const ATLAS_SIZE: usize = 2048;
/// The RGBA atlas for color emoji, drawn by CoreText on macOS.
pub const COLOR_ATLAS_SIZE: usize = 2048;

const MONO_FONTS: [&[u8]; 4] = [
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
];

const EMOJI: &str = "NotoEmoji-Regular.ttf";
const EMOJI_FONT: &[u8] = include_bytes!("../../assets/fonts/NotoEmoji-Regular.ttf");

/// Where each system keeps the UI and fallback faces, searched in order.
/// `~` is $HOME.
const SYSTEM_FONTS: &[&str] = &[
    "/boot/system/data/fonts/ttfonts",
    "~/config/non-packaged/data/fonts/ttfonts",
    "~/config/non-packaged/data/fonts",
    "/boot/system/non-packaged/data/fonts/ttfonts",
    "/usr/share/fonts/truetype/noto",
    "/usr/share/fonts/noto",
    "/usr/share/fonts/truetype/dejavu",
    // Inter, CuteFish's UI face (Debian's fonts-inter).
    "/usr/share/fonts/opentype/inter",
    "/usr/share/fonts/TTF",
    "/System/Library/Fonts/Supplemental",
    "/System/Library/Fonts",
    "/Library/Fonts",
];

/// Chinese, Japanese and Korean faces: (path, face in the collection). The
/// monospace Noto CJK SC face first; it's large, so it loads the first time
/// so it parses on a thread at startup (a quarter second on an M5) and joins
/// the fallbacks when the first CJK character is drawn. `~` is $HOME.
const CJK_FONTS: &[(&str, u32)] = &[
    ("~/config/non-packaged/data/fonts/NotoSansCJK/NotoSansCJK-Regular.ttc", 7),
    ("/boot/system/non-packaged/data/fonts/NotoSansCJK/NotoSansCJK-Regular.ttc", 7),
    ("/boot/system/data/fonts/otfonts/NotoSansCJK-Regular.ttc", 7),
    ("/boot/system/data/fonts/ttfonts/NotoSansCJK-Regular.ttc", 7),
    // Stock Haiku: Japanese-default variable fonts (weight axis defaults to 400).
    ("/boot/system/data/fonts/otfonts/NotoSansMonoCJKjp-VF.otf", 0),
    ("/boot/system/data/fonts/otfonts/NotoSansCJKjp-VF.otf", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 7),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 7),
    ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 7),
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/STHeiti Light.ttc", 0),
];

fn load_cjk_font() -> Option<Font> {
    let home = std::env::var("HOME").unwrap_or_default();
    CJK_FONTS.iter().find_map(|(path, index)| {
        let path = path.replacen('~', &home, 1);
        let data = std::fs::read(path).ok()?;
        Font::from_bytes(data, FontSettings { collection_index: *index, ..FontSettings::default() }).ok()
    })
}

/// Whether `c` is from the CJK blocks (or fullwidth forms) the CJK font covers.
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xfe30..=0xfe4f
        | 0xff00..=0xffef | 0x20000..=0x3134f)
}

/// Index of a font in `TextSystem::fonts`.
pub type FontId = u8;
pub const UI: FontId = 4;
pub const UI_BOLD: FontId = 5;
const BUILTIN: FontId = 255;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
}

impl Style {
    pub const BOLD: Style = Style { bold: true, italic: false };

    fn mono_font(self) -> FontId {
        self.bold as u8 | (self.italic as u8) << 1
    }
}

/// Settings ▸ Text ▸ Line spacing: its choices, as multiples of the
/// font's own line height. The second, a little extra, is the default.
pub const LINE_SPACINGS: [(&str, f32); 4] = [("Tight", 1.0), ("Default", 1.12), ("Roomy", 1.25), ("Airy", 1.4)];

#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    /// Distance from the cell top to the baseline.
    pub baseline: f32,
    pub size: f32,
    pub underline: f32,
    pub stroke: f32,
}

#[derive(Clone, Copy)]
struct CachedGlyph {
    uv: [f32; 4],
    width: f32,
    height: f32,
    /// Offset of the bitmap's left edge from the pen.
    left: f32,
    /// Offset of the bitmap's top edge from the baseline (negative = above).
    top: f32,
    advance: f32,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GlyphKey {
    font: FontId,
    glyph: u32,
    size: u32,
}

/// A color emoji's place in the color atlas, and its width and height in
/// logical pixels.
type Emoji = ([f32; 4], f32, f32);

/// The CPU copy of an atlas, `channels` bytes a texel (1 for coverage, 4
/// for color); the renderer uploads `dirty` rows.
pub struct Atlas {
    pub pixels: Vec<u8>,
    pub dirty: Option<(usize, usize)>,
    pub size: usize,
    channels: usize,
    shelf_x: usize,
    shelf_y: usize,
    shelf_height: usize,
    pub generation: u64,
}

impl Atlas {
    fn new(size: usize, channels: usize) -> Atlas {
        Atlas {
            pixels: vec![0; size * size * channels],
            dirty: Some((0, size)),
            size,
            channels,
            shelf_x: 1,
            shelf_y: 1,
            shelf_height: 0,
            generation: 0,
        }
    }

    /// Has the renderer upload all of it again: its texture was made anew.
    pub fn resend(&mut self) {
        self.dirty = Some((0, self.size));
    }

    fn clear(&mut self) {
        self.pixels.fill(0);
        self.dirty = Some((0, self.size));
        self.shelf_x = 1;
        self.shelf_y = 1;
        self.shelf_height = 0;
        self.generation += 1;
    }

    /// Reserves a `w`x`h` slot (1 px apart); `None` when the atlas is full.
    fn allocate(&mut self, w: usize, h: usize) -> Option<(usize, usize)> {
        if w + 2 > self.size || h + 2 > self.size {
            return None;
        }
        if self.shelf_x + w + 1 > self.size {
            self.shelf_y += self.shelf_height + 1;
            self.shelf_x = 1;
            self.shelf_height = 0;
        }
        if self.shelf_y + h + 1 > self.size {
            return None;
        }
        let slot = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_height = self.shelf_height.max(h);
        Some(slot)
    }

    fn write(&mut self, x: usize, y: usize, w: usize, h: usize, texels: &[u8]) {
        let (row_bytes, c) = (w * self.channels, self.channels);
        for row in 0..h {
            let start = ((y + row) * self.size + x) * c;
            self.pixels[start..start + row_bytes].copy_from_slice(&texels[row * row_bytes..(row + 1) * row_bytes]);
        }
        let (lo, hi) = self.dirty.unwrap_or((y, y + h));
        self.dirty = Some((lo.min(y), hi.max(y + h)));
    }
}

pub struct TextSystem {
    fonts: Vec<Font>,
    /// Fonts searched, in order, for characters the primary font lacks.
    fallbacks: Vec<FontId>,
    cache: HashMap<GlyphKey, Option<CachedGlyph>>,
    lookup: HashMap<(char, FontId), (FontId, u16)>,
    /// The CJK font, still parsing until the first CJK character asks.
    cjk_loading: Option<std::sync::mpsc::Receiver<Option<Font>>>,
    pub atlas: Atlas,
    /// Color emoji (macOS): by text and physical size, where they are in
    /// `color_atlas` and their size in logical pixels; `None` when Apple
    /// Color Emoji has no glyph for the text.
    pub color_atlas: Atlas,
    emoji: HashMap<(String, u32), Option<Emoji>>,
    /// In logical pixels, though each is a whole number of physical ones.
    pub cell: CellMetrics,
    /// Physical pixels per logical one: glyphs rasterize at this density.
    scale: f32,
    /// The mono faces for shaping, their ligatures on, and runs shaped
    /// already: the glyph each character becomes.
    shapers: Vec<rustybuzz::Face<'static>>,
    pub ligatures: bool,
    /// How tall a line is, as a multiple of the font's own line height.
    leading: f32,
    shaped: HashMap<(String, FontId), Option<Vec<u16>>>,
    /// Inline images in the color atlas, by picture and physical size
    /// (macOS); elsewhere their mosaics, averaged down.
    pictures: HashMap<(u64, usize, usize), Option<[f32; 4]>>,
    mosaics: HashMap<(u64, usize, usize), std::rc::Rc<Vec<u8>>>,
}

/// A font file's data and the face's index in it.
type Face = (&'static [u8], u32);

/// A family's four styles, read once and kept for the life of the process:
/// the shaper borrows its font data, so switching back costs nothing more.
fn kept_styles(family: &str) -> Result<Vec<Face>, String> {
    static KEPT: std::sync::Mutex<Vec<(String, Vec<Face>)>> = std::sync::Mutex::new(Vec::new());
    let mut kept = crate::Locked::locked(&KEPT);
    if let Some((_, faces)) = kept.iter().find(|(name, _)| name == family) {
        return Ok(faces.clone());
    }
    let styles = crate::fonts::styles(family).ok_or_else(|| format!("{family} isn't installed"))?;
    // The same file serves several styles when some are missing: kept once.
    let mut files: Vec<(*const u8, &'static [u8])> = Vec::new();
    let faces: Vec<(&'static [u8], u32)> = styles
        .into_iter()
        .map(|(data, index)| {
            let same = files.iter().find(|(_, kept)| **kept == data[..]).map(|(_, kept)| *kept);
            let data: &'static [u8] = same.unwrap_or_else(|| {
                let leaked: &'static [u8] = Box::leak(data.into_boxed_slice());
                files.push((leaked.as_ptr(), leaked));
                leaked
            });
            (data, index)
        })
        .collect();
    kept.push((family.to_owned(), faces.clone()));
    Ok(faces)
}

fn load_system_font(name: &str) -> Option<Font> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data =
        SYSTEM_FONTS.iter().find_map(|dir| std::fs::read(format!("{}/{name}", dir.replacen('~', &home, 1))).ok())?;
    Font::from_bytes(data, FontSettings::default()).ok()
}

/// The first of `names` that loads.
fn first_font(names: &[&str]) -> Option<Font> {
    names.iter().find_map(|name| load_system_font(name))
}

impl TextSystem {
    pub fn new(size: f32) -> TextSystem {
        let mut fonts: Vec<Font> =
            MONO_FONTS.iter().map(|data| Font::from_bytes(*data, FontSettings::default()).unwrap()).collect();
        // The UI face; the bundled mono stands in when Noto Sans is missing.
        // CuteFish's own is Inter, as its apps use.
        let inter = crate::platform::cutefish();
        let ui = inter
            .then(|| load_system_font("Inter-Regular.otf"))
            .flatten()
            .or_else(|| first_font(&["NotoSans-Regular.ttf", "Ubuntu-R.ttf", "DejaVuSans.ttf", "Arial.ttf"]))
            .unwrap_or_else(|| Font::from_bytes(MONO_FONTS[0], FontSettings::default()).unwrap());
        let ui_bold = inter
            .then(|| load_system_font("Inter-SemiBold.otf"))
            .flatten()
            .or_else(|| first_font(&["NotoSans-Bold.ttf", "Ubuntu-B.ttf", "DejaVuSans-Bold.ttf", "Arial Bold.ttf"]))
            .unwrap_or_else(|| Font::from_bytes(MONO_FONTS[1], FontSettings::default()).unwrap());
        fonts.push(ui);
        fonts.push(ui_bold);
        let mut fallbacks = Vec::new();
        for name in [
            "NotoSansSymbols-Regular.ttf",
            "NotoSansSymbols2-Regular.ttf",
            "NotoSans-Regular.ttf",
            "NotoMono-Regular.ttf",
            "DejaVuSans.ttf",
            "DejaVuSansMono.ttf",
            EMOJI,
            "Apple Symbols.ttf",
            "Arial Unicode.ttf",
            // macOS: the Apple logo (U+F8FF, private use) is only in Apple's
            // own faces; SF Mono matches the terminal's look.
            "SFNSMono.ttf",
        ] {
            // Monochrome Noto Emoji is bundled: fontdue can't draw color
            // emoji fonts, and macOS has only Apple Color Emoji.
            let font = if name == EMOJI {
                Font::from_bytes(EMOJI_FONT, FontSettings::default()).ok()
            } else {
                load_system_font(name)
            };
            if let Some(font) = font {
                fallbacks.push(fonts.len() as FontId);
                fonts.push(font);
            }
        }
        let mut system = TextSystem {
            fonts,
            fallbacks,
            cache: HashMap::new(),
            lookup: HashMap::new(),
            cjk_loading: {
                let (sender, receiver) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = sender.send(load_cjk_font());
                });
                Some(receiver)
            },
            atlas: Atlas::new(ATLAS_SIZE, 1),
            color_atlas: Atlas::new(if cfg!(target_os = "macos") { COLOR_ATLAS_SIZE } else { 0 }, 4),
            emoji: HashMap::new(),
            shapers: MONO_FONTS.iter().filter_map(|data| rustybuzz::Face::from_slice(data, 0)).collect(),
            ligatures: true,
            leading: LINE_SPACINGS[1].1,
            shaped: HashMap::new(),
            pictures: HashMap::new(),
            mosaics: HashMap::new(),
            cell: CellMetrics { width: 0.0, height: 0.0, baseline: 0.0, size, underline: 0.0, stroke: 1.0 },
            scale: 1.0,
        };
        system.set_size(size);
        system
    }

    /// Draws the terminal in `family`'s four styles (fonts::styles), or in
    /// the bundled JetBrains Mono for None. Fails, changing nothing, when a
    /// face won't load.
    pub fn set_mono(&mut self, family: Option<&str>) -> Result<(), String> {
        let faces: Vec<(&'static [u8], u32)> = match family {
            None => MONO_FONTS.iter().map(|data| (*data, 0)).collect(),
            Some(family) => kept_styles(family)?,
        };
        let mut fonts = Vec::with_capacity(4);
        let mut shapers = Vec::with_capacity(4);
        for &(data, index) in &faces {
            let settings = FontSettings { collection_index: index, ..FontSettings::default() };
            fonts.push(Font::from_bytes(data, settings).map_err(|e| e.to_string())?);
            shapers.push(rustybuzz::Face::from_slice(data, index).ok_or("its shaping tables don't read")?);
        }
        for (slot, font) in self.fonts.iter_mut().zip(fonts) {
            *slot = font;
        }
        self.shapers = shapers;
        self.lookup.clear();
        self.shaped.clear();
        self.set_size(self.cell.size);
        Ok(())
    }

    /// Settings ▸ Text ▸ Line spacing: lines this many times the font's own
    /// height.
    pub fn set_leading(&mut self, leading: f32) {
        if leading > 0.0 && leading != self.leading {
            self.leading = leading;
            self.set_size(self.cell.size);
        }
    }

    pub fn leading(&self) -> f32 {
        self.leading
    }

    pub fn set_scale(&mut self, scale: Scale<Layout, Pixels>) {
        let scale = scale.factor();
        if scale > 0.0 && scale != self.scale {
            self.scale = scale;
            self.set_size(self.cell.size);
        }
    }

    /// The density glyphs rasterize at: physical pixels per layout point.
    pub fn pixel_scale(&self) -> Scale<Layout, Pixels> {
        Scale::new(self.scale)
    }

    /// Rounds a layout coordinate to the nearest physical pixel.
    fn snap(&self, v: f32) -> f32 {
        self.pixel_scale().snap(v)
    }

    pub fn set_size(&mut self, size: f32) {
        // Metrics are worked out in physical pixels, so cells tile exactly.
        let s = self.scale;
        let physical = size * s;
        let font = &self.fonts[0];
        let line = font.horizontal_line_metrics(physical).expect("mono font has horizontal metrics");
        let width = font.metrics('M', physical).advance_width.round().max(1.0);
        // A little extra leading reads better than the font's tight default.
        let height = (line.new_line_size * self.leading).round();
        let extra = height - (line.ascent - line.descent);
        let baseline = (extra / 2.0 + line.ascent).round();
        self.cell = CellMetrics {
            width: width / s,
            height: height / s,
            baseline: baseline / s,
            size,
            underline: (baseline + (physical * 0.12).max(1.0)).round() / s,
            stroke: (physical / 14.0).round().max(1.0) / s,
        };
        self.cache.clear();
        self.atlas.clear();
        self.emoji.clear();
        // Pictures live in the color atlas too: forget where they were, or
        // the account photo points at an emptied spot and draws nothing.
        self.pictures.clear();
        self.color_atlas.clear();
    }

    /// Which font draws `c` for a request in `primary`.
    fn resolve(&mut self, c: char, primary: FontId) -> (FontId, u16) {
        if let Some(found) = self.lookup.get(&(c, primary)) {
            return *found;
        }
        if is_cjk(c) {
            if let Some(loading) = self.cjk_loading.take() {
                if let Ok(Some(font)) = loading.recv() {
                    // Ahead of the other fallbacks: Noto Sans has a few CJK
                    // punctuation marks in another style.
                    self.fallbacks.insert(0, self.fonts.len() as FontId);
                    self.fonts.push(font);
                }
            }
        }
        let mut found = self.find(c, primary);
        if found.1 == 0 {
            // No installed font has it: draw the nearest symbol one does.
            if let Some(substitute) = substitute(c) {
                found = self.find(substitute, primary);
            }
        }
        self.lookup.insert((c, primary), found);
        found
    }

    fn find(&self, c: char, primary: FontId) -> (FontId, u16) {
        let index = self.fonts[primary as usize].lookup_glyph_index(c);
        if index != 0 || c == ' ' {
            return (primary, index);
        }
        let candidates = std::iter::once(0).chain(self.fallbacks.iter().copied());
        for font in candidates {
            let index = self.fonts[font as usize].lookup_glyph_index(c);
            if index != 0 {
                return (font, index);
            }
        }
        (primary, 0)
    }

    pub fn has_glyph(&mut self, c: char, font: FontId) -> bool {
        self.resolve(c, font).1 != 0
    }

    fn glyph(&mut self, font: FontId, glyph: u16, size: f32) -> Option<CachedGlyph> {
        let s = self.scale;
        let key = GlyphKey { font, glyph: glyph as u32, size: (size * s * 8.0) as u32 };
        if let Some(cached) = self.cache.get(&key) {
            return *cached;
        }
        let (metrics, coverage) = self.fonts[font as usize].rasterize_indexed(glyph, size * s);
        let entry = self.store(metrics.width, metrics.height, &coverage).map(|uv| CachedGlyph {
            uv,
            width: metrics.width as f32 / s,
            height: metrics.height as f32 / s,
            left: metrics.xmin as f32 / s,
            top: -(metrics.ymin as f32 + metrics.height as f32) / s,
            advance: metrics.advance_width / s,
        });
        let entry = entry.or({
            // Zero-size glyphs (spaces) still need their advance.
            Some(CachedGlyph {
                uv: [0.0; 4],
                width: 0.0,
                height: 0.0,
                left: 0.0,
                top: 0.0,
                advance: metrics.advance_width / s,
            })
        });
        self.cache.insert(key, entry);
        entry
    }

    fn store(&mut self, w: usize, h: usize, coverage: &[u8]) -> Option<[f32; 4]> {
        if w == 0 || h == 0 {
            return None;
        }
        let (x, y) = match self.atlas.allocate(w, h) {
            Some(slot) => slot,
            None => {
                // Full: start over. Glyphs come back as they are drawn.
                self.cache.clear();
                self.atlas.clear();
                self.atlas.allocate(w, h)?
            }
        };
        self.atlas.write(x, y, w, h, coverage);
        let s = ATLAS_SIZE as f32;
        Some([x as f32 / s, y as f32 / s, (x + w) as f32 / s, (y + h) as f32 / s])
    }

    /// Draws one terminal cell's character with its top-left at (x, y).
    /// `span` is 2 for wide characters.
    pub fn draw_cell(&mut self, scene: &mut Scene, c: char, x: f32, y: f32, style: Style, color: Color, span: Cells) {
        // alacritty_terminal leaves '\t' in the cell a tab starts from.
        if c == ' ' || c.is_control() {
            return;
        }
        let cell = self.cell;
        if let Some(glyph) = self.builtin(c) {
            scene.glyph(Rect::new(x, y, glyph.width, glyph.height), glyph.uv, color);
            return;
        }
        let (font, index) = self.resolve(c, style.mono_font());
        // Fallback faces are scaled so their capitals match the mono font.
        let size = if font < 4 { cell.size } else { cell.size * 0.95 };
        let Some(glyph) = self.glyph(font, index, size) else { return };
        if glyph.width == 0.0 {
            return;
        }
        let mut gx = x + glyph.left;
        let slot = span.in_points(cell.width);
        if glyph.advance > slot + 0.5 || font >= 4 {
            // Center glyphs that don't share the mono advance.
            gx = x + ((slot - glyph.width) / 2.0).max(0.0);
        }
        let gy = y + cell.baseline + glyph.top;
        scene.glyph(Rect::new(self.snap(gx), self.snap(gy), glyph.width, glyph.height), glyph.uv, color);
    }

    /// Ligatures in a run of characters in one style: per character, the
    /// glyph it becomes where that's not its own (None: draw it as usual).
    /// The mono font's ligatures keep one glyph a cell, each drawn over its
    /// neighbors, so they slot into the grid as they are.
    pub fn ligatures(&mut self, run: &[char], style: Style) -> Vec<Option<u16>> {
        let none = vec![None; run.len()];
        // Every ligature in the font joins symbols ("->", "!=", "</>"…).
        let worth = self.ligatures
            && run.len() >= 2
            && run.windows(2).any(|w| w.iter().all(|c| c.is_ascii_punctuation()))
            && run.iter().all(|&c| c.is_ascii_graphic() || c == ' ');
        if !worth {
            return none;
        }
        let font = style.mono_font();
        let text: String = run.iter().collect();
        let key = (text, font);
        if !self.shaped.contains_key(&key) {
            if self.shaped.len() > 4096 {
                self.shaped.clear();
            }
            let shaped = self.shapers.get(font as usize).and_then(|face| {
                let mut buffer = rustybuzz::UnicodeBuffer::new();
                buffer.push_str(&key.0);
                let output = rustybuzz::shape(face, &[], buffer);
                let glyphs: Vec<u16> = output.glyph_infos().iter().map(|g| g.glyph_id as u16).collect();
                (glyphs.len() == run.len()).then_some(glyphs)
            });
            self.shaped.insert(key.clone(), shaped);
        }
        let Some(glyphs) = &self.shaped[&key] else { return none };
        let mono = &self.fonts[font as usize];
        run.iter().zip(glyphs).map(|(&c, &g)| (mono.lookup_glyph_index(c) != g).then_some(g)).collect()
    }

    /// Draws a glyph of a mono face in a cell, as the font places it.
    pub fn draw_mono_glyph(&mut self, scene: &mut Scene, glyph: u16, x: f32, y: f32, style: Style, color: Color) {
        let cell = self.cell;
        let Some(g) = self.glyph(style.mono_font(), glyph, cell.size) else { return };
        if g.width == 0.0 {
            return;
        }
        let rect = Rect::new(self.snap(x + g.left), self.snap(y + cell.baseline + g.top), g.width, g.height);
        scene.glyph(rect, g.uv, color);
    }

    /// Draws an inline image filling `rect`: from the color atlas where
    /// there is one (Metal), else as a mosaic of small squares.
    pub fn draw_picture(&mut self, scene: &mut Scene, picture: &crate::picture::Picture, rect: Rect) {
        let s = self.scale;
        if self.color_atlas.size > 0 {
            // At most half the atlas a side; bigger ones are drawn stretched.
            let fit = (1024.0 / (rect.w * s).max(rect.h * s)).min(1.0);
            let w = ((rect.w * s * fit).round() as usize).clamp(1, picture.width.max(1));
            let h = ((rect.h * s * fit).round() as usize).clamp(1, picture.height.max(1));
            let key = (picture.id, w, h);
            if !self.pictures.contains_key(&key) {
                let pixels = picture.scaled(w, h);
                let slot = self.color_atlas.allocate(w, h).or_else(|| {
                    self.emoji.clear();
                    self.pictures.clear();
                    self.color_atlas.clear();
                    self.color_atlas.allocate(w, h)
                });
                let uv = slot.map(|(x, y)| {
                    self.color_atlas.write(x, y, w, h, &pixels);
                    let n = COLOR_ATLAS_SIZE as f32;
                    [x as f32 / n, y as f32 / n, (x + w) as f32 / n, (y + h) as f32 / n]
                });
                self.pictures.insert(key, uv);
            }
            if let Some(uv) = self.pictures[&key] {
                scene.color_glyph(rect, uv, 1.0);
            }
            return;
        }
        // A square per physical pixel, as sharp as the Metal texture (two
        // a square blurred a small photo, the account face, into blocks),
        // at most 240 across. On the pixel grid, so none is cut short.
        let rect = Rect::new(self.snap(rect.x), self.snap(rect.y), rect.w, rect.h);
        let step = (1.0 / s).max(rect.w / 240.0).max(rect.h / 240.0);
        let (w, h) = (((rect.w / step).ceil() as usize).max(1), ((rect.h / step).ceil() as usize).max(1));
        let key = (picture.id, w, h);
        if self.mosaics.len() > 64 {
            self.mosaics.clear();
        }
        let pixels = self.mosaics.entry(key).or_insert_with(|| std::rc::Rc::new(picture.scaled(w, h))).clone();
        let (sw, sh) = (rect.w / w as f32, rect.h / h as f32);
        for y in 0..h {
            for x in 0..w {
                let p = &pixels[(y * w + x) * 4..][..4];
                if p[3] == 0 {
                    continue;
                }
                // Premultiplied: back to straight color for a fill.
                let a = p[3] as f32 / 255.0;
                let color =
                    Color { r: p[0] as f32 / 255.0 / a, g: p[1] as f32 / 255.0 / a, b: p[2] as f32 / 255.0 / a, a };
                scene.fill(Rect::new(rect.x + x as f32 * sw, rect.y + y as f32 * sh, sw + 0.01, sh + 0.01), color);
            }
        }
    }

    /// A character and the zero-width marks on it (variation selectors,
    /// skin tones, joined emoji): a color emoji where there is one, else
    /// each drawn in its cell.
    pub fn draw_cluster(
        &mut self,
        scene: &mut Scene,
        c: char,
        marks: &[char],
        x: f32,
        y: f32,
        style: Style,
        color: Color,
        span: Cells,
    ) {
        let slot = span.in_points(self.cell.width);
        if let Some((uv, w, h)) = self.color_emoji(c, marks, self.cell.size, slot, self.cell.height) {
            let rect = Rect::new(self.snap(x + (slot - w) / 2.0), self.snap(y + (self.cell.height - h) / 2.0), w, h);
            scene.color_glyph(rect, uv, color.a);
            return;
        }
        self.draw_cell(scene, c, x, y, style, color, span);
        for &mark in marks {
            self.draw_cell(scene, mark, x, y, style, color, span);
        }
    }

    /// `c` (with `marks`) in Apple Color Emoji at `size`, fit in `max_w` x
    /// `max_h`: its place in the color atlas and its size. Only on macOS,
    /// and only for wide (emoji-presentation) characters or ones asking for
    /// emoji with U+FE0F.
    fn color_emoji(&mut self, c: char, marks: &[char], size: f32, max_w: f32, max_h: f32) -> Option<Emoji> {
        #[cfg(target_os = "macos")]
        {
            let wide = Cells::of_char(c).get() == 2 && !is_cjk(c);
            if !wide && !marks.contains(&'\u{fe0f}') {
                return None;
            }
            let s = self.scale;
            let text: String = std::iter::once(c).chain(marks.iter().copied()).collect();
            let key = (text, (size * s * 8.0) as u32);
            if let Some(found) = self.emoji.get(&key) {
                return *found;
            }
            let found = crate::platform::emoji(&key.0, size * s, max_w * s, max_h * s).and_then(|(w, h, rgba)| {
                let (x, y) = match self.color_atlas.allocate(w, h) {
                    Some(slot) => slot,
                    None => {
                        // Full: start over; emoji come back as they are drawn.
                        self.emoji.clear();
                        self.pictures.clear();
                        self.color_atlas.clear();
                        self.color_atlas.allocate(w, h)?
                    }
                };
                self.color_atlas.write(x, y, w, h, &rgba);
                let n = COLOR_ATLAS_SIZE as f32;
                let uv = [x as f32 / n, y as f32 / n, (x + w) as f32 / n, (y + h) as f32 / n];
                Some((uv, w as f32 / s, h as f32 / s))
            });
            self.emoji.insert(key, found);
            found
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (c, marks, size, max_w, max_h);
            None
        }
    }

    /// Lays out proportional text on a baseline; returns the advance.
    pub fn draw_text(
        &mut self,
        scene: &mut Scene,
        text: &str,
        x: f32,
        baseline: f32,
        font: FontId,
        size: f32,
        color: Color,
    ) -> f32 {
        let mut pen = x;
        for c in text.chars() {
            if let Some((uv, w, h)) = self.color_emoji(c, &[], size, size * 1.4, size * 1.4) {
                let top = baseline - self.ui_ascent(size) * 0.72 / 2.0 - h / 2.0;
                scene.color_glyph(Rect::new(self.snap(pen), self.snap(top), w, h), uv, color.a);
                pen += w;
                continue;
            }
            let (face, index) = self.resolve(c, font);
            let Some(glyph) = self.glyph(face, index, size) else { continue };
            if glyph.width > 0.0 {
                let rect =
                    Rect::new(self.snap(pen + glyph.left), self.snap(baseline + glyph.top), glyph.width, glyph.height);
                scene.glyph(rect, glyph.uv, color);
            }
            pen += glyph.advance;
        }
        pen - x
    }

    /// `line` cut to fit `width`, with an ellipsis where it was cut.
    pub fn elide(&mut self, line: &str, font: FontId, size: f32, width: f32) -> String {
        if self.measure(line, font, size) <= width {
            return line.to_owned();
        }
        let chars: Vec<char> = line.chars().collect();
        let (mut low, mut high) = (0, chars.len());
        while low < high {
            let mid = (low + high).div_ceil(2);
            let candidate: String = chars[..mid].iter().collect::<String>() + "…";
            if self.measure(&candidate, font, size) <= width {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        if low == 0 {
            return String::new();
        }
        chars[..low].iter().collect::<String>().trim_end().to_owned() + "…"
    }

    pub fn measure(&mut self, text: &str, font: FontId, size: f32) -> f32 {
        let mut width = 0.0;
        for c in text.chars() {
            if let Some((_, w, _)) = self.color_emoji(c, &[], size, size * 1.4, size * 1.4) {
                width += w;
                continue;
            }
            let (face, index) = self.resolve(c, font);
            if let Some(glyph) = self.glyph(face, index, size) {
                width += glyph.advance;
            }
        }
        width
    }

    /// Mono text on the cell grid, each character in the cells
    /// `Cells::of` gives it (an emoji sequence drawn as one); returns the
    /// width.
    pub fn draw_mono(&mut self, scene: &mut Scene, text: &str, x: f32, y: f32, style: Style, color: Color) -> f32 {
        let mut pen = x;
        if text.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
            let chars: Vec<char> = text.chars().collect();
            let ligatures = self.ligatures(&chars, style);
            for (c, ligature) in chars.into_iter().zip(ligatures) {
                match ligature {
                    Some(glyph) => self.draw_mono_glyph(scene, glyph, pen, y, style, color),
                    None => self.draw_cluster(scene, c, &[], pen, y, style, color, Cells::ONE),
                }
                pen += self.cell.width;
            }
            return pen - x;
        }
        for (piece, span) in pieces(text) {
            self.draw_piece(scene, piece, pen, y, style, color, span);
            pen += span.in_points(self.cell.width);
        }
        pen - x
    }

    /// One of `crate::units::pieces`: its character with the marks on it,
    /// in `span` cells (nothing for a piece that takes none).
    pub fn draw_piece(
        &mut self,
        scene: &mut Scene,
        piece: &str,
        x: f32,
        y: f32,
        style: Style,
        color: Color,
        span: Cells,
    ) {
        if span == Cells::ZERO {
            return;
        }
        let mut chars = piece.chars();
        let Some(c) = chars.next() else { return };
        let marks: Vec<char> = chars.collect();
        self.draw_cluster(scene, c, &marks, x, y, style, color, span);
    }

    /// Ascent of the UI font at `size`, for vertical centering.
    pub fn ui_ascent(&self, size: f32) -> f32 {
        self.fonts[UI as usize].horizontal_line_metrics(size).map(|m| m.ascent).unwrap_or(size * 0.8)
    }

    /// A procedurally drawn cell-sized glyph for box drawing and blocks.
    fn builtin(&mut self, c: char) -> Option<CachedGlyph> {
        let code = c as u32;
        if !(0x2500..=0x259f).contains(&code) {
            return None;
        }
        let s = self.scale;
        let key = GlyphKey { font: BUILTIN, glyph: code, size: (self.cell.size * s * 8.0) as u32 };
        if let Some(cached) = self.cache.get(&key) {
            return *cached;
        }
        let w = (self.cell.width * s).round() as usize;
        let h = (self.cell.height * s).round() as usize;
        let coverage = draw_builtin(code, w, h, (self.cell.stroke * s).round() as usize)?;
        let entry = self.store(w, h, &coverage).map(|uv| CachedGlyph {
            uv,
            width: w as f32 / s,
            height: h as f32 / s,
            left: 0.0,
            top: 0.0,
            advance: w as f32 / s,
        });
        self.cache.insert(key, entry);
        entry
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    /// Off macOS there's no color atlas: a picture is a mosaic of fills,
    /// one per physical pixel, or a 20 pt face at 2x came out in 2 px blocks.
    #[test]
    fn a_picture_without_the_color_atlas_gets_a_square_per_pixel() {
        let mut text = TextSystem::new(14.0);
        text.color_atlas = Atlas::new(0, 4);
        text.set_scale(Scale::new(2.0));
        let photo = crate::picture::Picture::new(96, 96, vec![255; 96 * 96 * 4]).expect("picture");
        let mut scene = Scene::new();
        scene.reset(200.0, 200.0, Scale::new(2.0), Color::hex(0x000000));
        // Off the pixel grid on purpose.
        text.draw_picture(&mut scene, &photo, Rect::new(10.3, 10.1, 20.0, 20.0));
        let rects: Vec<_> = scene.layers.iter().flat_map(|layer| layer.rects.iter()).collect();
        assert_eq!(rects.len(), 40 * 40);
        assert!(rects.iter().all(|r| r.bounds[2] == 1.0 && r.bounds[3] == 1.0), "every square one pixel");
    }

    /// A new text size empties the color atlas; a picture drawn before it
    /// must be written again, not drawn from its old, now blank, spot.
    #[test]
    fn a_picture_survives_a_text_size_change() {
        let mut text = TextSystem::new(14.0);
        text.color_atlas = Atlas::new(COLOR_ATLAS_SIZE, 4);
        let photo = crate::picture::Picture::new(96, 96, vec![255; 96 * 96 * 4]).expect("picture");
        let mut scene = Scene::new();
        scene.reset(200.0, 200.0, Scale::new(2.0), Color::hex(0x000000));
        text.draw_picture(&mut scene, &photo, Rect::new(0.0, 0.0, 20.0, 20.0));
        text.set_size(16.0);
        text.draw_picture(&mut scene, &photo, Rect::new(0.0, 0.0, 20.0, 20.0));
        assert!(text.color_atlas.pixels.iter().any(|&p| p != 0), "the photo is back in the atlas");
    }
}

#[cfg(all(test, target_os = "macos"))]
mod fallback_tests {
    use super::*;

    /// The Apple logo (U+F8FF) is private use, drawn only by Apple's own
    /// faces: it came out blank until SF Mono joined the fallbacks.
    #[test]
    fn the_apple_logo_finds_a_face_on_macos() {
        let mut text = TextSystem::new(14.0);
        assert!(text.has_glyph('\u{f8ff}', 0));
    }
}
