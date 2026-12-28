use skrifa::Font;
use skrifa::font::glyph::bitmap::{BitmapGlyph, Origin, Pixels};
use skrifa::font::glyph::color::{Brush, ColorStop, CompositeMode, Extend, PaintSink};
use skrifa::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use skrifa::raw::types::{BoundingBox, GlyphId, Matrix};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Transform,
};

use crate::image::{decode_png_rgba, premultiply, resize_rgba};

/// A rasterized color glyph positioned relative to the text origin/baseline.
pub(crate) struct ColorSprite {
    pub pixmap: Pixmap,
    /// Left edge of the sprite relative to the glyph origin.
    pub x: f32,
    /// Top edge of the sprite relative to the baseline (y grows downward).
    pub y: f32,
    /// Draw scale used when the sprite was rasterized smaller than requested.
    pub scale: f32,
}

const MAX_SPRITE_DIMENSION: f32 = 512.0;

pub(crate) fn render_color_sprite(
    font: &Font,
    glyph_id: GlyphId,
    size: f32,
) -> Option<ColorSprite> {
    if let Some(sprite) = render_colr(font, glyph_id, size) {
        return Some(sprite);
    }
    render_bitmap(font, glyph_id, size)
}

fn outline_path(font: &Font, glyph_id: GlyphId) -> Option<Path> {
    let outline = font.outline_glyphs().get(glyph_id)?;
    let mut builder = PathBuilderSink {
        builder: PathBuilder::new(),
    };
    outline
        .draw(&DrawOptions::new(), DrawMemory::Scratch, &mut builder)
        .ok()?;
    builder.builder.finish()
}

struct PathBuilderSink {
    builder: PathBuilder,
}

impl PathSink for PathBuilderSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.builder.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.builder.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

fn matrix_to_transform(matrix: Matrix<f32>) -> Transform {
    let [xx, yx, xy, yy, dx, dy] = matrix.elements();
    Transform::from_row(xx, yx, xy, yy, dx, dy)
}

fn spread_mode(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Pad | Extend::Unknown => SpreadMode::Pad,
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
    }
}

fn palette_color(font: &Font, palette_index: u16, alpha: f32) -> Option<Color> {
    let palette = font.palettes().get(0)?;
    let colors = palette.colors();
    if palette_index == u16::MAX {
        return None;
    }
    let record = colors.get(palette_index as usize)?;
    let alpha = (f32::from(record.alpha()) * alpha.clamp(0.0, 1.0)).round() as u8;
    Some(Color::from_rgba8(
        record.red(),
        record.green(),
        record.blue(),
        alpha,
    ))
}

fn gradient_stops(font: &Font, stops: &[ColorStop]) -> Vec<GradientStop> {
    let mut out = Vec::with_capacity(stops.len());
    let mut last = 0.0_f32;
    for stop in stops {
        let Some(color) = palette_color(font, stop.palette_index, stop.alpha) else {
            continue;
        };
        let position = stop.offset.clamp(0.0, 1.0).max(last);
        last = position;
        out.push(GradientStop::new(position, color));
    }
    out
}

fn solid_paint(font: &Font, palette_index: u16, alpha: f32) -> Option<Paint<'static>> {
    let color = palette_color(font, palette_index, alpha)?;
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color(color);
    Some(paint)
}

fn brush_paint(font: &Font, brush: &Brush<'_>, transform: Transform) -> Option<Paint<'static>> {
    match brush {
        Brush::Solid {
            palette_index,
            alpha,
        } => solid_paint(font, *palette_index, *alpha),
        Brush::LinearGradient {
            p0,
            p1,
            color_stops,
            extend,
        } => {
            let stops = gradient_stops(font, color_stops);
            let shader = LinearGradient::new(
                Point::from_xy(p0.x, p0.y),
                Point::from_xy(p1.x, p1.y),
                stops,
                spread_mode(*extend),
                transform,
            )?;
            Some(Paint {
                shader,
                anti_alias: true,
                ..Default::default()
            })
        }
        Brush::RadialGradient {
            c0,
            r0,
            c1,
            r1,
            color_stops,
            extend,
        } => {
            let stops = gradient_stops(font, color_stops);
            let shader = RadialGradient::new(
                Point::from_xy(c0.x, c0.y),
                r0.max(0.0),
                Point::from_xy(c1.x, c1.y),
                r1.max(0.0),
                stops,
                spread_mode(*extend),
                transform,
            )?;
            Some(Paint {
                shader,
                anti_alias: true,
                ..Default::default()
            })
        }
        Brush::SweepGradient { .. } => None,
    }
}

fn composite_blend_mode(mode: CompositeMode) -> BlendMode {
    match mode {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::SrcOver => BlendMode::SourceOver,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => BlendMode::Hue,
        CompositeMode::HslSaturation => BlendMode::Saturation,
        CompositeMode::HslColor => BlendMode::Color,
        CompositeMode::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}

struct Clip {
    path: Path,
    transform: Transform,
}

struct ColrPainter<'a> {
    font: &'a Font,
    width: u32,
    height: u32,
    canvas: Pixmap,
    layers: Vec<(Pixmap, CompositeMode)>,
    transforms: Vec<Transform>,
    current: Transform,
    clips: Vec<Clip>,
}

impl<'a> ColrPainter<'a> {
    fn new(font: &'a Font, width: u32, height: u32, base: Transform) -> Option<Self> {
        Some(Self {
            font,
            width,
            height,
            canvas: Pixmap::new(width, height)?,
            layers: Vec::new(),
            transforms: vec![base],
            current: base,
            clips: Vec::new(),
        })
    }

    fn target_mut(&mut self) -> &mut Pixmap {
        match self.layers.last_mut() {
            Some((pixmap, _)) => pixmap,
            None => &mut self.canvas,
        }
    }

    fn apply_clips(&self, pixmap: &mut Pixmap) {
        for clip in &self.clips {
            let Some(mut mask) = Mask::new(self.width, self.height) else {
                continue;
            };
            mask.fill_path(&clip.path, FillRule::Winding, true, clip.transform);
            pixmap.apply_mask(&mask);
        }
    }

    fn composite_scratch(&mut self, mut scratch: Pixmap) {
        if !self.clips.is_empty() {
            self.apply_clips(&mut scratch);
        }
        let paint = PixmapPaint {
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Nearest,
            opacity: 1.0,
        };
        self.target_mut()
            .draw_pixmap(0, 0, scratch.as_ref(), &paint, Transform::identity(), None);
    }

    fn fill_rect_with_brush(&mut self, paint: &Paint<'_>) {
        let Some(scratch) = Pixmap::new(self.width, self.height) else {
            return;
        };
        let mut scratch = scratch;
        if let Some(rect) = Rect::from_xywh(0.0, 0.0, self.width as f32, self.height as f32) {
            scratch.fill_rect(rect, paint, Transform::identity(), None);
        }
        self.composite_scratch(scratch);
    }

    fn fill_path_with_paint(&mut self, path: &Path, transform: Transform, paint: &Paint<'_>) {
        let Some(mut scratch) = Pixmap::new(self.width, self.height) else {
            return;
        };
        scratch.fill_path(path, paint, FillRule::Winding, transform, None);
        self.composite_scratch(scratch);
    }
}

impl PaintSink for ColrPainter<'_> {
    fn push_transform(&mut self, transform: Matrix<f32>) {
        self.current = self.current.pre_concat(matrix_to_transform(transform));
        self.transforms.push(self.current);
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
            self.current = *self.transforms.last().unwrap_or(&Transform::identity());
        }
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        if let Some(path) = outline_path(self.font, glyph_id) {
            self.clips.push(Clip {
                path,
                transform: self.current,
            });
        } else {
            // An empty clip keeps the previous clip stack balanced.
            let empty = PathBuilder::new().finish().unwrap_or_else(|| {
                // PathBuilder::finish returns None for an empty builder; use a
                // degenerate empty path built from a close command.
                let mut builder = PathBuilder::new();
                builder.move_to(0.0, 0.0);
                builder.close();
                builder.finish().expect("non-empty path")
            });
            self.clips.push(Clip {
                path: empty,
                transform: Transform::identity(),
            });
        }
    }

    fn push_clip_box(&mut self, clip_box: BoundingBox<f32>) {
        let mut builder = PathBuilder::new();
        builder.move_to(clip_box.x_min, clip_box.y_min);
        builder.line_to(clip_box.x_max, clip_box.y_min);
        builder.line_to(clip_box.x_max, clip_box.y_max);
        builder.line_to(clip_box.x_min, clip_box.y_max);
        builder.close();
        if let Some(path) = builder.finish() {
            self.clips.push(Clip {
                path,
                transform: self.current,
            });
        }
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        if let Some(paint) = brush_paint(self.font, &brush, self.current) {
            self.fill_rect_with_brush(&paint);
        }
    }

    fn fill_glyph(
        &mut self,
        glyph_id: GlyphId,
        brush_transform: Option<Matrix<f32>>,
        brush: Brush<'_>,
    ) {
        let Some(path) = outline_path(self.font, glyph_id) else {
            return;
        };
        let brush_ts = match brush_transform {
            Some(matrix) => self.current.pre_concat(matrix_to_transform(matrix)),
            None => self.current,
        };
        if let Some(paint) = brush_paint(self.font, &brush, brush_ts) {
            self.fill_path_with_paint(&path, self.current, &paint);
        }
    }

    fn push_layer(&mut self, composite_mode: CompositeMode) {
        if let Some(pixmap) = Pixmap::new(self.width, self.height) {
            self.layers.push((pixmap, composite_mode));
        }
    }

    fn pop_layer_with_mode(&mut self, composite_mode: CompositeMode) {
        let Some((mut layer, _)) = self.layers.pop() else {
            return;
        };
        if !self.clips.is_empty() {
            self.apply_clips(&mut layer);
        }
        let paint = PixmapPaint {
            blend_mode: composite_blend_mode(composite_mode),
            quality: FilterQuality::Nearest,
            opacity: 1.0,
        };
        self.target_mut()
            .draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
    }
}

fn render_colr(font: &Font, glyph_id: GlyphId, size: f32) -> Option<ColorSprite> {
    let color_glyph = font.color_glyphs().get(glyph_id)?;
    let extents = color_glyph.extents().ok()?;
    if !(extents.width.is_finite()
        && extents.height.is_finite()
        && extents.width > 0.0
        && extents.height > 0.0)
    {
        return None;
    }
    let upem = f32::from(font.units_per_em());
    if upem <= 0.0 {
        return None;
    }
    let scale = size / upem;
    let max_extent = extents.width.max(extents.height);
    let render_scale = (max_extent * scale).clamp(1.0, MAX_SPRITE_DIMENSION) / max_extent;
    let pad = 1.0_f32;
    let width = (extents.width * render_scale).ceil().max(1.0) as u32 + (2.0 * pad) as u32;
    let height = (extents.height * render_scale).ceil().max(1.0) as u32 + (2.0 * pad) as u32;
    let base = Transform::from_row(
        render_scale,
        0.0,
        0.0,
        -render_scale,
        -extents.x_bearing * render_scale + pad,
        extents.y_bearing * render_scale + pad,
    );
    let mut painter = ColrPainter::new(font, width, height, base)?;
    color_glyph.paint(&mut painter).ok()?;
    let scale_back = scale / render_scale;
    Some(ColorSprite {
        pixmap: painter.canvas,
        x: extents.x_bearing * scale - pad * scale_back,
        y: -extents.y_bearing * scale - pad * scale_back,
        scale: scale_back,
    })
}

fn straight_rgba_to_pixmap(mut rgba: Vec<u8>, width: u32, height: u32) -> Option<Pixmap> {
    premultiply(&mut rgba);
    let size = tiny_skia::IntSize::from_wh(width, height)?;
    Pixmap::from_vec(rgba, size)
}

fn bgra_premultiplied_to_straight_rgba(data: &[u8]) -> Vec<u8> {
    let (pixels, _) = data.as_chunks::<4>();
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for &[b, g, r, a] in pixels {
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let alpha = u32::from(a);
        let unpremultiply =
            |channel: u8| -> u8 { ((u32::from(channel) * 255 + alpha / 2) / alpha).min(255) as u8 };
        out.extend_from_slice(&[unpremultiply(r), unpremultiply(g), unpremultiply(b), a]);
    }
    out
}

fn render_bitmap(font: &Font, glyph_id: GlyphId, size: f32) -> Option<ColorSprite> {
    let bitmap: BitmapGlyph<'_> = font.bitmap_strikes().select_bitmap(glyph_id, Some(size))?;
    let ppem_x = f32::from(bitmap.ppem_x());
    let ppem_y = f32::from(bitmap.ppem_y());
    if ppem_x <= 0.0 || ppem_y <= 0.0 {
        return None;
    }
    let desired_w = (bitmap.width() as f32 * size / ppem_x).max(1.0);
    let desired_h = (bitmap.height() as f32 * size / ppem_y).max(1.0);
    let factor = (desired_w.max(desired_h) / MAX_SPRITE_DIMENSION).max(1.0);
    let render_width = (desired_w / factor).ceil().max(1.0) as u32;
    let render_height = (desired_h / factor).ceil().max(1.0) as u32;

    let pixmap = match bitmap.pixels() {
        Pixels::Png(data) => {
            let decoded = decode_png_rgba(data).ok()?;
            let resized = resize_rgba(
                &decoded.rgba,
                decoded.width,
                decoded.height,
                render_width,
                render_height,
                true,
            )
            .ok()?;
            straight_rgba_to_pixmap(resized, render_width, render_height)?
        }
        Pixels::Bgra(bgra) => {
            let data = bgra.data();
            let mut expected_w = bgra.width();
            let mut expected_h = bgra.height();
            let mut straight = bgra_premultiplied_to_straight_rgba(data);
            if expected_w != render_width || expected_h != render_height {
                straight = resize_rgba(
                    &straight,
                    expected_w,
                    expected_h,
                    render_width,
                    render_height,
                    true,
                )
                .ok()?;
                expected_w = render_width;
                expected_h = render_height;
            }
            straight_rgba_to_pixmap(straight, expected_w, expected_h)?
        }
        Pixels::Mask(_) => return None,
    };

    let upem = f32::from(font.units_per_em());
    let scale = size / upem;
    let (x, y) = match bitmap.origin() {
        Origin::TopLeft => (
            bitmap.inner_x_bearing() as f32 * size / ppem_x,
            -(bitmap.inner_y_bearing() as f32) * size / ppem_y,
        ),
        Origin::BottomLeft => (
            bitmap.x_bearing() as f32 * scale + bitmap.inner_x_bearing() as f32 * size / ppem_x,
            -(bitmap.y_bearing() as f32) * scale
                - (bitmap.height() as f32 + bitmap.inner_y_bearing() as f32) * size / ppem_y,
        ),
    };

    Some(ColorSprite {
        pixmap,
        x,
        y,
        scale: factor,
    })
}
