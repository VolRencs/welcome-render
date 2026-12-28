use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont, shape};
use skrifa::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use skrifa::raw::types::GlyphId;
use tiny_skia::{
    FillRule, FilterQuality, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Transform,
};
use unicode_bidi::BidiInfo;
use unicode_segmentation::UnicodeSegmentation;

use crate::color::ColorU8;
use crate::color_glyph::render_color_sprite;
use crate::error::{RenderError, RenderResult};
use crate::font::FontStore;
use crate::scene::TextSpecData;

const MAX_TEXT_CHARS: usize = 4096;
const MAX_LAYOUT_CACHE: usize = 256;

enum LayoutItem {
    Path(Path),
    Sprite {
        pixmap: Pixmap,
        x: f32,
        y: f32,
        scale: f32,
    },
}

#[derive(Default)]
struct TextLayout {
    items: Vec<LayoutItem>,
    width: f32,
}

#[derive(Debug, Hash, PartialEq, Eq)]
struct TextKey {
    text: String,
    size_bits: u32,
    bold: bool,
}

pub struct TextEngine {
    cache: Mutex<HashMap<TextKey, Arc<TextLayout>>>,
}

impl TextEngine {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn draw_text(
        &self,
        fonts: &FontStore,
        canvas: &mut Pixmap,
        spec: &TextSpecData,
    ) -> RenderResult<()> {
        if !spec.x.is_finite() || !spec.y.is_finite() {
            return Err(RenderError::invalid("text position must be finite"));
        }
        let color = ColorU8::parse(&spec.color)?;
        let layout = self.layout(fonts, &spec.text, spec.size, spec.bold)?;
        if layout.items.is_empty() || color.a == 0 {
            return Ok(());
        }

        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        let sprite_paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        let left = spec.x - layout.width / 2.0;

        for item in &layout.items {
            match item {
                LayoutItem::Path(path) => {
                    canvas.fill_path(
                        path,
                        &paint,
                        FillRule::Winding,
                        Transform::from_translate(left, spec.y),
                        None,
                    );
                }
                LayoutItem::Sprite {
                    pixmap,
                    x,
                    y,
                    scale,
                } => {
                    let translation = Transform::from_translate(left + *x, spec.y + *y);
                    let transform = if (*scale - 1.0).abs() > f32::EPSILON {
                        translation.pre_concat(Transform::from_scale(*scale, *scale))
                    } else {
                        translation
                    };
                    canvas.draw_pixmap(0, 0, pixmap.as_ref(), &sprite_paint, transform, None);
                }
            }
        }
        Ok(())
    }

    fn layout(
        &self,
        fonts: &FontStore,
        text: &str,
        size: f32,
        bold: bool,
    ) -> RenderResult<Arc<TextLayout>> {
        if !size.is_finite() || size <= 0.0 || size > 4096.0 {
            return Err(RenderError::invalid(format!(
                "text size must be in (0, 4096], got {size}"
            )));
        }

        let normalized = normalize_text(text)?;
        let key = TextKey {
            text: normalized.clone(),
            size_bits: size.to_bits(),
            bold,
        };

        {
            let cache = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(layout) = cache.get(&key) {
                return Ok(Arc::clone(layout));
            }
        }

        let layout = Arc::new(self.build_layout(fonts, &normalized, size, bold)?);
        {
            let mut cache = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if cache.len() >= MAX_LAYOUT_CACHE {
                cache.clear();
            }
            cache.insert(key, Arc::clone(&layout));
        }
        Ok(layout)
    }

    fn build_layout(
        &self,
        fonts: &FontStore,
        text: &str,
        size: f32,
        bold: bool,
    ) -> RenderResult<TextLayout> {
        if text.is_empty() {
            return Ok(TextLayout::default());
        }

        let mut items = Vec::new();
        let mut outline_builder: Option<PathBuilder> = None;
        let mut pen_x = 0.0_f32;

        let bidi = BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
        for paragraph in &bidi.paragraphs {
            let (_, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
            for run in runs {
                if run.start >= run.end || run.end > text.len() {
                    continue;
                }
                let rtl = bidi
                    .levels
                    .get(run.start)
                    .copied()
                    .is_some_and(|level| level.is_rtl());
                self.shape_run(
                    fonts,
                    &text[run.clone()],
                    rtl,
                    size,
                    bold,
                    &mut pen_x,
                    &mut items,
                    &mut outline_builder,
                )?;
            }
        }
        flush_outline(&mut outline_builder, &mut items);

        let width = pen_x;
        Ok(TextLayout { items, width })
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_run(
        &self,
        fonts: &FontStore,
        text: &str,
        rtl: bool,
        size: f32,
        bold: bool,
        pen_x: &mut f32,
        output: &mut Vec<LayoutItem>,
        outline_builder: &mut Option<PathBuilder>,
    ) -> RenderResult<()> {
        if text.is_empty() {
            return Ok(());
        }

        let mut segments: Vec<(usize, Range<usize>)> = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        for (offset, grapheme) in text.grapheme_indices(true) {
            let base = grapheme
                .chars()
                .find(|ch| !matches!(*ch, '\u{fe0e}' | '\u{fe0f}' | '\u{200d}' | '\u{200c}'))
                .unwrap_or('\u{fffd}');
            let face = fonts.face_for_char(base, bold);
            match current {
                Some((current_face, _)) if current_face == face => {}
                Some((current_face, start)) => {
                    segments.push((current_face, start..offset));
                    current = Some((face, offset));
                }
                None => current = Some((face, offset)),
            }
        }
        if let Some((face, start)) = current {
            segments.push((face, start..text.len()));
        }

        if rtl {
            segments.reverse();
        }

        for (face, range) in segments {
            self.shape_segment(
                fonts,
                &text[range],
                face,
                size,
                rtl,
                pen_x,
                output,
                outline_builder,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_segment(
        &self,
        fonts: &FontStore,
        text: &str,
        face_index: usize,
        size: f32,
        rtl: bool,
        pen_x: &mut f32,
        output: &mut Vec<LayoutItem>,
        outline_builder: &mut Option<PathBuilder>,
    ) -> RenderResult<()> {
        if text.is_empty() {
            return Ok(());
        }
        let Some(font) = fonts.face(face_index).and_then(|face| face.font()) else {
            return Err(RenderError::font("failed to load shaped font face"));
        };
        let upem = f32::from(font.units_per_em());
        if upem <= 0.0 {
            return Err(RenderError::font("font has invalid units per em"));
        }
        let scale = size / upem;

        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        });
        let shaper_font = ShaperFont::new(font);
        shape(&shaper_font, &mut buffer, ShapeOptions::new())
            .map_err(|error| RenderError::font(format!("text shaping failed: {error}")))?;

        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        for (info, position) in infos.iter().zip(positions) {
            let glyph_id = GlyphId::new(info.glyph_id);
            let x_offset = position.x_offset as f32 * scale;
            let y_offset = position.y_offset as f32 * scale;
            let x_advance = position.x_advance as f32 * scale;
            let origin_x = *pen_x + x_offset;
            let origin_y = -y_offset;

            if let Some(sprite) = render_color_sprite(font, glyph_id, size) {
                flush_outline(outline_builder, output);
                output.push(LayoutItem::Sprite {
                    pixmap: sprite.pixmap,
                    x: origin_x + sprite.x,
                    y: origin_y + sprite.y,
                    scale: sprite.scale,
                });
            } else if let Some(glyph) = font.outline_glyphs().get(glyph_id) {
                let builder = outline_builder.get_or_insert_with(PathBuilder::new);
                let mut sink = GlyphPathSink {
                    builder,
                    x: origin_x,
                    y: origin_y,
                };
                let _ = glyph.draw(
                    &DrawOptions::new().with_ppem(Some(size)),
                    DrawMemory::Scratch,
                    &mut sink,
                );
            }
            *pen_x += x_advance;
        }

        Ok(())
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn flush_outline(builder: &mut Option<PathBuilder>, output: &mut Vec<LayoutItem>) {
    if let Some(builder) = builder.take()
        && let Some(path) = builder.finish()
    {
        output.push(LayoutItem::Path(path));
    }
}

pub(crate) fn validate_text_length(text: &str) -> RenderResult<()> {
    if text.len() > MAX_TEXT_CHARS * 4
        || text.chars().take(MAX_TEXT_CHARS + 1).count() > MAX_TEXT_CHARS
    {
        return Err(RenderError::invalid(format!(
            "text is longer than {MAX_TEXT_CHARS} characters"
        )));
    }
    Ok(())
}

fn normalize_text(text: &str) -> RenderResult<String> {
    validate_text_length(text)?;
    let mut output = String::with_capacity(text.len());
    let mut pending_space = false;

    for ch in text.chars() {
        if matches!(ch, ' ' | '\t' | '\n' | '\r') {
            if !output.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                output.push(' ');
                pending_space = false;
            }
            output.push(ch);
        }
    }

    Ok(output)
}

struct GlyphPathSink<'a> {
    builder: &'a mut PathBuilder,
    x: f32,
    y: f32,
}

impl PathSink for GlyphPathSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(self.x + x, self.y - y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(self.x + x, self.y - y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.builder
            .quad_to(self.x + cx0, self.y - cy0, self.x + x, self.y - y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.builder.cubic_to(
            self.x + cx0,
            self.y - cy0,
            self.x + cx1,
            self.y - cy1,
            self.x + x,
            self.y - y,
        );
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_whitespace() {
        assert_eq!(normalize_text("  hello\n\tworld  ").unwrap(), "hello world");
        assert_eq!(normalize_text("a\u{a0}b").unwrap(), "a\u{a0}b");
        assert_eq!(normalize_text("").unwrap(), "");
    }

    #[test]
    fn rejects_oversized_text_before_allocating() {
        let huge = " ".repeat(MAX_TEXT_CHARS + 1);
        assert!(normalize_text(&huge).is_err());
        let huge_mb = "a".repeat(MAX_TEXT_CHARS * 4 + 1);
        assert!(normalize_text(&huge_mb).is_err());
    }
}
