use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tiny_skia::{FillRule, FilterQuality, Mask, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};
use xxhash_rust::xxh3::{Xxh3, xxh3_128};

use crate::cache::LruCache;
use crate::color::{ColorU8, blend_channel};
use crate::encode::{
    DEFAULT_JPEG_QUALITY, OutputFormat, encode_rgb_jpeg_pixmap, encode_rgb_png_pixmap,
    parse_quality,
};
use crate::error::{RenderError, RenderResult};
use crate::font::FontStore;
use crate::image::{
    DecodedImage, ImageLimits, decode_image, fit_dimensions, premultiply, resize_rgba_cover,
};
use crate::scene::{EllipseData, SceneData};
use crate::text::{TextEngine, validate_text_length};

const DESIGN_WIDTH: u32 = 900;
const DESIGN_HEIGHT: u32 = 480;
const DEFAULT_CACHE_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_OUTPUT_CACHE_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_AVATAR_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TEXTS: usize = 16;

#[derive(Debug, Clone, Copy)]
pub struct RendererOptions {
    pub system_fonts: bool,
    pub cache_bytes: usize,
    pub output_cache_bytes: usize,
    pub avatar_cache_bytes: usize,
    pub limits: ImageLimits,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            system_fonts: true,
            cache_bytes: DEFAULT_CACHE_BYTES,
            output_cache_bytes: DEFAULT_OUTPUT_CACHE_BYTES,
            avatar_cache_bytes: DEFAULT_AVATAR_CACHE_BYTES,
            limits: ImageLimits::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RendererStats {
    pub renders: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cache_bytes: u64,
    pub cache_entries: u64,
    pub output_cache_hits: u64,
    pub output_cache_misses: u64,
    pub output_cache_bytes: u64,
    pub output_cache_entries: u64,
    pub avatar_cache_hits: u64,
    pub avatar_cache_misses: u64,
    pub avatar_cache_bytes: u64,
    pub avatar_cache_entries: u64,
    pub background_failures: u64,
    pub avatar_failures: u64,
}

pub struct RendererInner {
    fonts: FontStore,
    text: TextEngine,
    base_cache: LruCache<Pixmap>,
    avatar_cache: LruCache<Pixmap>,
    output_cache: LruCache<Vec<u8>>,
    limits: ImageLimits,
    renders: AtomicU64,
    background_failures: AtomicU64,
    avatar_failures: AtomicU64,
}

struct SceneHasher(Xxh3);

impl SceneHasher {
    fn new() -> Self {
        Self(Xxh3::new())
    }

    fn bytes(&mut self, data: &[u8]) {
        self.0.update(&(data.len() as u64).to_le_bytes());
        self.0.update(data);
    }

    fn str(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.update(&value.to_le_bytes());
    }

    fn u128(&mut self, value: u128) {
        self.0.update(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.0.update(&value.to_bits().to_le_bytes());
    }

    fn finish(&self) -> u128 {
        self.0.digest128()
    }
}

impl RendererInner {
    pub fn new(
        regular: Vec<u8>,
        bold: Option<Vec<u8>>,
        fallback: Vec<Vec<u8>>,
        options: RendererOptions,
    ) -> RenderResult<Self> {
        let fonts = FontStore::new(regular, bold, fallback, options.system_fonts)?;
        Ok(Self {
            fonts,
            text: TextEngine::new(),
            base_cache: LruCache::new(options.cache_bytes),
            avatar_cache: LruCache::new(options.avatar_cache_bytes),
            output_cache: LruCache::new(options.output_cache_bytes),
            limits: options.limits,
            renders: AtomicU64::new(0),
            background_failures: AtomicU64::new(0),
            avatar_failures: AtomicU64::new(0),
        })
    }

    pub fn render(&self, scene: &SceneData) -> RenderResult<Vec<u8>> {
        self.renders.fetch_add(1, Ordering::Relaxed);

        if scene.texts.len() > MAX_TEXTS {
            return Err(RenderError::invalid(format!(
                "at most {MAX_TEXTS} text layers are supported, got {}",
                scene.texts.len()
            )));
        }
        let (overlay_color, overlay_opacity) = overlay_params(scene)?;
        let format = output_format(scene)?;
        let quality = output_quality(scene)?;
        validate_texts(scene)?;
        if scene.avatar.is_some()
            && let Some(ellipse) = scene.avatar_ellipse
        {
            validate_ellipse(ellipse)?;
        }

        let mut predecoded: Option<DecodedImage> = None;
        let mut background_failed = false;
        let mut background_error: Option<RenderError> = None;
        let (width, height) = match (scene.width, scene.height) {
            (Some(width), Some(height)) => (width, height),
            (None, None) => match scene.background.as_deref() {
                Some(data) => match decode_image(data, self.limits) {
                    Ok(decoded) => {
                        let dimensions = (decoded.width, decoded.height);
                        predecoded = Some(decoded);
                        dimensions
                    }
                    Err(error) => {
                        background_failed = true;
                        background_error = Some(error);
                        (DESIGN_WIDTH, DESIGN_HEIGHT)
                    }
                },
                None => (DESIGN_WIDTH, DESIGN_HEIGHT),
            },
            _ => {
                return Err(RenderError::invalid(
                    "width and height must be provided together",
                ));
            }
        };

        if width == 0 || height == 0 {
            return Err(RenderError::invalid("canvas dimensions must be positive"));
        }
        let (width, height) = fit_dimensions(
            width,
            height,
            self.limits.max_dimension,
            self.limits.max_pixels,
        );

        if background_failed {
            self.background_failures.fetch_add(1, Ordering::Relaxed);
            if scene.strict_background {
                return Err(strict_background_error(background_error));
            }
        }

        let background_hash = scene.background.as_deref().map(xxh3_128);
        let background_part = match (scene.background.as_deref(), background_hash) {
            (Some(data), Some(hash)) => format!("bg:{hash:032x}:{}", data.len()),
            _ => "gradient".to_owned(),
        };
        let base_key = format!(
            "base|{width}x{height}|{}|{:08x}|{background_part}",
            overlay_color.to_hex(),
            overlay_opacity.to_bits()
        );
        let avatar_hash = scene.avatar.as_deref().map(xxh3_128);
        let output_key = output_cache_key(scene, &base_key, avatar_hash, format, quality);

        if self.output_cache.max_bytes() > 0
            && let Some(cached) = self.output_cache.get(&output_key)
        {
            return Ok(cached.as_ref().clone());
        }

        let mut background_failure = background_failed;
        let base = match if self.base_cache.max_bytes() > 0 {
            self.base_cache.get(&base_key)
        } else {
            None
        } {
            Some(cached) => cached,
            None => {
                let mut failure_here = background_failed;
                let background = if let Some(decoded) = predecoded.take() {
                    Some(decoded)
                } else if !background_failed {
                    match scene.background.as_deref() {
                        Some(data) => match decode_image(data, self.limits) {
                            Ok(decoded) => Some(decoded),
                            Err(error) => {
                                failure_here = true;
                                background_failure = true;
                                self.background_failures.fetch_add(1, Ordering::Relaxed);
                                if scene.strict_background {
                                    return Err(strict_background_error(Some(error)));
                                }
                                None
                            }
                        },
                        None => None,
                    }
                } else {
                    None
                };
                let built = Arc::new(self.build_base(
                    width,
                    height,
                    background,
                    overlay_color,
                    overlay_opacity,
                )?);
                if !failure_here && self.base_cache.max_bytes() > 0 {
                    let bytes = width as usize * height as usize * 4;
                    self.base_cache
                        .insert(base_key.clone(), Arc::clone(&built), bytes);
                }
                built
            }
        };

        let mut canvas = (*base).clone();

        if let Some(avatar) = scene.avatar.as_deref()
            && let Some(ellipse) = scene.avatar_ellipse
            && let Some(hash) = avatar_hash
        {
            self.draw_avatar(&mut canvas, avatar, hash, ellipse)?;
        }

        for text in &scene.texts {
            self.text.draw_text(&self.fonts, &mut canvas, text)?;
        }

        let output = match format {
            OutputFormat::Png => encode_rgb_png_pixmap(&canvas)?,
            OutputFormat::Jpeg => encode_rgb_jpeg_pixmap(&canvas, quality)?,
        };
        if self.output_cache.max_bytes() > 0 && !background_failure {
            self.output_cache
                .insert(output_key, Arc::new(output.clone()), output.len());
        }
        Ok(output)
    }

    pub fn clear_cache(&self) -> u64 {
        self.base_cache.clear() + self.avatar_cache.clear() + self.output_cache.clear()
    }

    #[must_use]
    pub fn stats(&self) -> RendererStats {
        let base = self.base_cache.stats();
        let output = self.output_cache.stats();
        let avatar = self.avatar_cache.stats();
        RendererStats {
            renders: self.renders.load(Ordering::Relaxed),
            cache_hits: base.hits,
            cache_misses: base.misses,
            cache_bytes: base.bytes,
            cache_entries: base.entries,
            output_cache_hits: output.hits,
            output_cache_misses: output.misses,
            output_cache_bytes: output.bytes,
            output_cache_entries: output.entries,
            avatar_cache_hits: avatar.hits,
            avatar_cache_misses: avatar.misses,
            avatar_cache_bytes: avatar.bytes,
            avatar_cache_entries: avatar.entries,
            background_failures: self.background_failures.load(Ordering::Relaxed),
            avatar_failures: self.avatar_failures.load(Ordering::Relaxed),
        }
    }

    fn build_base(
        &self,
        width: u32,
        height: u32,
        background: Option<DecodedImage>,
        overlay_color: ColorU8,
        overlay_opacity: f32,
    ) -> RenderResult<Pixmap> {
        let mut canvas = Pixmap::new(width, height)
            .ok_or_else(|| RenderError::internal("failed to allocate base canvas"))?;

        match background {
            Some(background) if background.width == width && background.height == height => {
                composite_background_pixels(&mut canvas, &background.rgba);
            }
            Some(background) => {
                let rgba = resize_rgba_cover(
                    &background.rgba,
                    background.width,
                    background.height,
                    width,
                    height,
                    true,
                )?;
                composite_background_pixels(&mut canvas, &rgba);
            }
            None => fill_gradient(&mut canvas),
        }

        apply_overlay(&mut canvas, overlay_color, overlay_opacity);
        Ok(canvas)
    }

    fn draw_avatar(
        &self,
        canvas: &mut Pixmap,
        data: &[u8],
        hash: u128,
        ellipse: EllipseData,
    ) -> RenderResult<()> {
        let left = ellipse.cx - ellipse.rx;
        let top = ellipse.cy - ellipse.ry;
        let right = ellipse.cx + ellipse.rx;
        let bottom = ellipse.cy + ellipse.ry;
        if right <= 0.0
            || bottom <= 0.0
            || left >= canvas.width() as f32
            || top >= canvas.height() as f32
        {
            return Ok(());
        }

        let target_width = (ellipse.rx * 2.0).ceil();
        let target_height = (ellipse.ry * 2.0).ceil();
        if !target_width.is_finite()
            || !target_height.is_finite()
            || target_width < 1.0
            || target_height < 1.0
        {
            return Err(RenderError::invalid("avatar ellipse is too small"));
        }
        let target_width = target_width as u32;
        let target_height = target_height as u32;
        if target_width > self.limits.max_dimension
            || target_height > self.limits.max_dimension
            || u64::from(target_width) * u64::from(target_height) > self.limits.max_pixels
        {
            self.avatar_failures.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }

        let key = format!(
            "avatar|{hash:032x}:{}|{target_width}x{target_height}",
            data.len()
        );
        let sprite = match if self.avatar_cache.max_bytes() > 0 {
            self.avatar_cache.get(&key)
        } else {
            None
        } {
            Some(sprite) => sprite,
            None => match self.build_avatar_sprite(data, target_width, target_height) {
                Ok(sprite) => {
                    let sprite = Arc::new(sprite);
                    if self.avatar_cache.max_bytes() > 0 {
                        self.avatar_cache.insert(
                            key,
                            Arc::clone(&sprite),
                            target_width as usize * target_height as usize * 4,
                        );
                    }
                    sprite
                }
                Err(_) => {
                    self.avatar_failures.fetch_add(1, Ordering::Relaxed);
                    return Ok(());
                }
            },
        };

        let x = ellipse.cx - target_width as f32 / 2.0;
        let y = ellipse.cy - target_height as f32 / 2.0;
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        canvas.draw_pixmap(
            0,
            0,
            sprite.as_ref().as_ref(),
            &paint,
            Transform::from_translate(x, y),
            None,
        );
        Ok(())
    }

    fn build_avatar_sprite(
        &self,
        data: &[u8],
        target_width: u32,
        target_height: u32,
    ) -> RenderResult<Pixmap> {
        let image = decode_image(data, self.limits)?;
        let mut rgba = resize_rgba_cover(
            &image.rgba,
            image.width,
            image.height,
            target_width,
            target_height,
            true,
        )?;
        premultiply(&mut rgba);
        let size = tiny_skia::IntSize::from_wh(target_width, target_height)
            .ok_or_else(|| RenderError::internal("invalid avatar target size"))?;
        let mut avatar = Pixmap::from_vec(rgba, size)
            .ok_or_else(|| RenderError::internal("failed to create avatar pixmap"))?;
        let oval = Rect::from_ltrb(0.0, 0.0, target_width as f32, target_height as f32)
            .ok_or_else(|| RenderError::internal("invalid avatar oval"))?;
        let path = PathBuilder::from_oval(oval)
            .ok_or_else(|| RenderError::internal("failed to build avatar ellipse"))?;
        let mut mask = Mask::new(target_width, target_height)
            .ok_or_else(|| RenderError::internal("failed to allocate avatar mask"))?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        avatar.apply_mask(&mask);
        Ok(avatar)
    }
}

fn validate_ellipse(ellipse: EllipseData) -> RenderResult<()> {
    if !ellipse.cx.is_finite()
        || !ellipse.cy.is_finite()
        || !ellipse.rx.is_finite()
        || !ellipse.ry.is_finite()
        || ellipse.rx <= 0.0
        || ellipse.ry <= 0.0
    {
        return Err(RenderError::invalid(
            "avatar ellipse must have finite positive radii",
        ));
    }
    Ok(())
}

fn validate_texts(scene: &SceneData) -> RenderResult<()> {
    for text in &scene.texts {
        if !text.x.is_finite() || !text.y.is_finite() {
            return Err(RenderError::invalid("text position must be finite"));
        }
        if !text.size.is_finite() || text.size <= 0.0 || text.size > 4096.0 {
            return Err(RenderError::invalid(format!(
                "text size must be in (0, 4096], got {}",
                text.size
            )));
        }
        ColorU8::parse(&text.color)?;
        validate_text_length(&text.text)?;
    }
    Ok(())
}

fn output_cache_key(
    scene: &SceneData,
    base_key: &str,
    avatar_hash: Option<u128>,
    format: OutputFormat,
    quality: u8,
) -> String {
    let mut hasher = SceneHasher::new();
    hasher.str(base_key);
    match (scene.avatar.as_deref(), avatar_hash) {
        (Some(data), Some(hash)) => {
            hasher.u32(1);
            hasher.u128(hash);
            hasher.u32(data.len() as u32);
        }
        _ => hasher.u32(0),
    }
    if let Some(ellipse) = scene.avatar_ellipse {
        hasher.u32(1);
        hasher.f32(ellipse.cx);
        hasher.f32(ellipse.cy);
        hasher.f32(ellipse.rx);
        hasher.f32(ellipse.ry);
    } else {
        hasher.u32(0);
    }
    hasher.u32(scene.texts.len() as u32);
    for text in &scene.texts {
        hasher.str(&text.text);
        hasher.f32(text.x);
        hasher.f32(text.y);
        hasher.f32(text.size);
        hasher.str(&text.color);
        hasher.u32(u32::from(text.bold));
    }
    hasher.str(format.as_str());
    hasher.u32(u32::from(quality));
    format!("out|{:032x}", hasher.finish())
}

fn overlay_params(scene: &SceneData) -> RenderResult<(ColorU8, f32)> {
    match &scene.overlay {
        Some(overlay) => {
            let color = ColorU8::parse(&overlay.color)?;
            if !overlay.opacity.is_finite() {
                return Err(RenderError::invalid("overlay opacity must be finite"));
            }
            Ok((color, overlay.opacity.clamp(0.0, 1.0)))
        }
        None => Ok((ColorU8::BLACK, 0.25)),
    }
}

fn strict_background_error(error: Option<RenderError>) -> RenderError {
    let detail = error.map_or_else(|| "unknown error".to_owned(), |error| error.to_string());
    RenderError::image(format!("background: {detail}"))
}

fn output_format(scene: &SceneData) -> RenderResult<OutputFormat> {
    scene
        .format
        .as_deref()
        .map_or(Ok(OutputFormat::Png), OutputFormat::parse)
}

fn output_quality(scene: &SceneData) -> RenderResult<u8> {
    parse_quality(scene.quality.unwrap_or(DEFAULT_JPEG_QUALITY))
}

fn composite_background_pixels(canvas: &mut Pixmap, source: &[u8]) {
    let data = canvas.data_mut();
    let (source_pixels, source_rest) = source.as_chunks::<4>();
    let (target_pixels, target_rest) = data.as_chunks_mut::<4>();
    debug_assert!(source_rest.is_empty(), "background must be pixel aligned");
    debug_assert!(target_rest.is_empty(), "canvas must be pixel aligned");
    debug_assert_eq!(
        source_pixels.len(),
        target_pixels.len(),
        "background and canvas sizes must match"
    );

    let base = ColorU8::BASE;
    for (source, target) in source_pixels.iter().zip(target_pixels) {
        let alpha = u32::from(source[3]);
        if alpha == 255 {
            target.copy_from_slice(source);
            continue;
        }
        if alpha == 0 {
            target.copy_from_slice(&[base.r, base.g, base.b, 255]);
            continue;
        }
        target[0] = blend_channel(source[0], base.r, source[3]);
        target[1] = blend_channel(source[1], base.g, source[3]);
        target[2] = blend_channel(source[2], base.b, source[3]);
        target[3] = 255;
    }
}

fn fill_gradient(canvas: &mut Pixmap) {
    let width = canvas.width();
    let height = canvas.height();
    let data = canvas.data_mut();
    let start = ColorU8::BASE;
    let end = ColorU8::GRADIENT_END;

    let mut row = Vec::with_capacity(width as usize * 4);
    for x in 0..width {
        let t = if width <= 1 {
            0.0
        } else {
            x as f32 / (width - 1) as f32
        };
        row.push(lerp_u8(start.r, end.r, t));
        row.push(lerp_u8(start.g, end.g, t));
        row.push(lerp_u8(start.b, end.b, t));
        row.push(255);
    }

    for y in 0..height {
        let offset = y as usize * width as usize * 4;
        data[offset..offset + row.len()].copy_from_slice(&row);
    }
}

fn apply_overlay(canvas: &mut Pixmap, color: ColorU8, opacity: f32) {
    let alpha = (opacity * f32::from(color.a)).round() as u32;
    if alpha == 0 {
        return;
    }
    let inverse = 255 - alpha;

    let (pixels, rest) = canvas.data_mut().as_chunks_mut::<4>();
    debug_assert!(rest.is_empty(), "canvas must be pixel aligned");

    if color.r == 0 && color.g == 0 && color.b == 0 {
        for pixel in pixels {
            pixel[0] = ((u32::from(pixel[0]) * inverse + 127) / 255) as u8;
            pixel[1] = ((u32::from(pixel[1]) * inverse + 127) / 255) as u8;
            pixel[2] = ((u32::from(pixel[2]) * inverse + 127) / 255) as u8;
            pixel[3] = 255;
        }
        return;
    }

    for pixel in pixels {
        pixel[0] = ((u32::from(pixel[0]) * inverse + u32::from(color.r) * alpha + 127) / 255) as u8;
        pixel[1] = ((u32::from(pixel[1]) * inverse + u32::from(color.g) * alpha + 127) / 255) as u8;
        pixel[2] = ((u32::from(pixel[2]) * inverse + u32::from(color.b) * alpha + 127) / 255) as u8;
        pixel[3] = 255;
    }
}

fn lerp_u8(from: u8, to: u8, t: f32) -> u8 {
    (f32::from(from) + (f32::from(to) - f32::from(from)) * t).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_row_is_opaque() {
        let mut pixmap = Pixmap::new(2, 1).unwrap();
        fill_gradient(&mut pixmap);
        assert_eq!(pixmap.data()[3], 255);
        assert_eq!(pixmap.data()[7], 255);
    }

    #[test]
    fn cover_resize_fills_target() {
        let source = vec![255_u8; 8];
        let out = resize_rgba_cover(&source, 2, 1, 2, 2, true).unwrap();
        assert_eq!(out.len(), 2 * 2 * 4);
    }
}
