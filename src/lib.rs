mod cache;
mod color;
mod color_glyph;
mod encode;
mod error;
mod font;
mod image;
mod normalize;
mod render;
mod scene;
mod text;

use std::sync::Arc;

use napi::bindgen_prelude::{AsyncTask, Buffer, Env, Task, Uint8Array};
use napi_derive::napi;

use crate::color::ColorU8;
use crate::encode::{OutputFormat, parse_quality};
use crate::error::{RenderError, RenderResult};
use crate::image::{ImageInfo, ImageLimits, probe_image as probe_image_data};
use crate::normalize::{
    NormalizeOptions, NormalizedImage, normalize_image as normalize_image_data,
};
use crate::render::{RendererInner, RendererOptions, RendererStats};
use crate::scene::{EllipseData, OverlayData, SceneData, TextSpecData};

const NORMAL_TEXT_WEIGHT: u32 = 400;
const BOLD_TEXT_WEIGHT: u32 = 600;
const MAX_TEXT_WEIGHT: u32 = 1000;

#[napi(object)]
pub struct NativeFonts {
    pub regular: Uint8Array,
    pub bold: Option<Uint8Array>,
    pub fallback: Option<Vec<Uint8Array>>,
}

#[napi(object)]
pub struct NativeRendererOptions {
    pub system_fonts: Option<bool>,
    pub cache_bytes: Option<f64>,
    pub output_cache_bytes: Option<f64>,
    pub avatar_cache_bytes: Option<f64>,
    pub max_dimension: Option<f64>,
    pub max_pixels: Option<f64>,
}

fn integer_value(value: f64, label: &str, min: u64, max: u64) -> RenderResult<u64> {
    if !value.is_finite() || value.fract() != 0.0 || value < min as f64 || value > max as f64 {
        return Err(RenderError::invalid(format!(
            "{label} must be an integer between {min} and {max}"
        )));
    }
    Ok(value as u64)
}

fn renderer_options(value: NativeRendererOptions) -> RenderResult<RendererOptions> {
    let defaults = RendererOptions::default();
    let max_value = u64::from(u32::MAX);
    let cache_bytes = match value.cache_bytes {
        Some(v) => integer_value(v, "cacheBytes", 0, max_value)? as usize,
        None => defaults.cache_bytes,
    };
    let output_cache_bytes = match value.output_cache_bytes {
        Some(v) => integer_value(v, "outputCacheBytes", 0, max_value)? as usize,
        None => defaults.output_cache_bytes,
    };
    let avatar_cache_bytes = match value.avatar_cache_bytes {
        Some(v) => integer_value(v, "avatarCacheBytes", 0, max_value)? as usize,
        None => defaults.avatar_cache_bytes,
    };
    let max_dimension = match value.max_dimension {
        Some(v) => integer_value(v, "maxDimension", 1, max_value)? as u32,
        None => defaults.limits.max_dimension,
    };
    let max_pixels = match value.max_pixels {
        Some(v) => integer_value(v, "maxPixels", 1, max_value)?,
        None => defaults.limits.max_pixels,
    };
    Ok(RendererOptions {
        system_fonts: value.system_fonts.unwrap_or(defaults.system_fonts),
        cache_bytes,
        output_cache_bytes,
        avatar_cache_bytes,
        limits: ImageLimits {
            max_dimension,
            max_pixels,
        },
    })
}

#[napi(object)]
pub struct NativeNormalizeOptions {
    pub max_dimension: Option<f64>,
    pub max_pixels: Option<f64>,
    pub format: Option<String>,
    pub quality: Option<f64>,
    pub background: Option<String>,
}

#[napi(object)]
pub struct NativeNormalizedImage {
    pub data: Buffer,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub original_width: u32,
    pub original_height: u32,
    pub orientation: u32,
}

#[napi(object)]
pub struct NativeImageInfo {
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub orientation: u32,
}

#[napi(object)]
pub struct NativeOverlay {
    pub color: String,
    pub opacity: f64,
}

#[napi(object)]
pub struct NativeEllipse {
    pub cx: f64,
    pub cy: f64,
    pub rx: f64,
    pub ry: f64,
}

#[napi(object)]
pub struct NativeText {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub color: String,
    pub weight: Option<f64>,
}

#[napi(object)]
pub struct NativeScene {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub background: Option<Uint8Array>,
    pub overlay: Option<NativeOverlay>,
    pub avatar: Option<Uint8Array>,
    pub avatar_ellipse: Option<NativeEllipse>,
    pub texts: Vec<NativeText>,
    pub format: Option<String>,
    pub quality: Option<f64>,
    pub strict_background: Option<bool>,
}

#[napi(object)]
pub struct NativeStats {
    pub renders: f64,
    pub cache_hits: f64,
    pub cache_misses: f64,
    pub cache_bytes: f64,
    pub cache_entries: f64,
    pub output_cache_hits: f64,
    pub output_cache_misses: f64,
    pub output_cache_bytes: f64,
    pub output_cache_entries: f64,
    pub avatar_cache_hits: f64,
    pub avatar_cache_misses: f64,
    pub avatar_cache_bytes: f64,
    pub avatar_cache_entries: f64,
    pub background_failures: f64,
    pub avatar_failures: f64,
}

impl From<RendererStats> for NativeStats {
    fn from(stats: RendererStats) -> Self {
        Self {
            renders: stats.renders as f64,
            cache_hits: stats.cache_hits as f64,
            cache_misses: stats.cache_misses as f64,
            cache_bytes: stats.cache_bytes as f64,
            cache_entries: stats.cache_entries as f64,
            output_cache_hits: stats.output_cache_hits as f64,
            output_cache_misses: stats.output_cache_misses as f64,
            output_cache_bytes: stats.output_cache_bytes as f64,
            output_cache_entries: stats.output_cache_entries as f64,
            avatar_cache_hits: stats.avatar_cache_hits as f64,
            avatar_cache_misses: stats.avatar_cache_misses as f64,
            avatar_cache_bytes: stats.avatar_cache_bytes as f64,
            avatar_cache_entries: stats.avatar_cache_entries as f64,
            background_failures: stats.background_failures as f64,
            avatar_failures: stats.avatar_failures as f64,
        }
    }
}

impl From<ImageInfo> for NativeImageInfo {
    fn from(info: ImageInfo) -> Self {
        Self {
            width: info.width,
            height: info.height,
            format: info.format.to_owned(),
            orientation: u32::from(info.orientation),
        }
    }
}

impl From<NormalizedImage> for NativeNormalizedImage {
    fn from(image: NormalizedImage) -> Self {
        Self {
            data: Buffer::from(image.data),
            width: image.width,
            height: image.height,
            format: image.format.to_owned(),
            original_width: image.original_width,
            original_height: image.original_height,
            orientation: u32::from(image.orientation),
        }
    }
}

fn finite_f32(value: f64, label: &str) -> RenderResult<f32> {
    if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
        return Err(RenderError::invalid(format!("{label} must be finite")));
    }
    Ok(value as f32)
}

fn scene_from_native(value: NativeScene) -> RenderResult<SceneData> {
    let overlay = match value.overlay {
        Some(overlay) => Some(OverlayData {
            color: overlay.color,
            opacity: finite_f32(overlay.opacity, "overlay opacity")?,
        }),
        None => None,
    };
    let avatar_ellipse = match value.avatar_ellipse {
        Some(ellipse) => Some(EllipseData {
            cx: finite_f32(ellipse.cx, "avatar ellipse cx")?,
            cy: finite_f32(ellipse.cy, "avatar ellipse cy")?,
            rx: finite_f32(ellipse.rx, "avatar ellipse rx")?,
            ry: finite_f32(ellipse.ry, "avatar ellipse ry")?,
        }),
        None => None,
    };
    let width = match value.width {
        Some(width) => Some(integer_value(width, "width", 1, u64::from(u32::MAX))? as u32),
        None => None,
    };
    let height = match value.height {
        Some(height) => Some(integer_value(height, "height", 1, u64::from(u32::MAX))? as u32),
        None => None,
    };
    let quality = match value.quality {
        Some(quality) => Some(integer_value(quality, "quality", 1, 100)? as u32),
        None => None,
    };
    let mut texts = Vec::with_capacity(value.texts.len());
    for text in value.texts {
        let weight = match text.weight {
            Some(weight) => {
                integer_value(weight, "text weight", 1, u64::from(MAX_TEXT_WEIGHT))? as u32
            }
            None => NORMAL_TEXT_WEIGHT,
        };
        texts.push(TextSpecData {
            text: text.text,
            x: finite_f32(text.x, "text x")?,
            y: finite_f32(text.y, "text y")?,
            size: finite_f32(text.size, "text size")?,
            color: text.color,
            bold: weight >= BOLD_TEXT_WEIGHT,
        });
    }
    Ok(SceneData {
        width,
        height,
        background: value.background,
        overlay,
        avatar: value.avatar,
        avatar_ellipse,
        texts,
        format: value.format,
        quality,
        strict_background: value.strict_background.unwrap_or(false),
    })
}

fn catch_napi<T>(context: &str, value: impl FnOnce() -> RenderResult<T>) -> napi::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(value))
        .map_err(|_| RenderError::internal(format!("{context} panicked")).into_napi())?
        .map_err(napi::Error::from)
}

fn parse_normalize_options(
    options: Option<NativeNormalizeOptions>,
) -> RenderResult<NormalizeOptions> {
    let defaults = NormalizeOptions::default();
    let Some(options) = options else {
        return Ok(defaults);
    };
    let format = match options.format.as_deref() {
        Some(format) => OutputFormat::parse(format)?,
        None => defaults.format,
    };
    let quality = match options.quality {
        Some(quality) => {
            let value = integer_value(quality, "quality", 1, 100)? as u32;
            parse_quality(value)?
        }
        None => defaults.quality,
    };
    let background = match options.background {
        Some(background) => ColorU8::parse(&background)?,
        None => defaults.background,
    };
    let max_value = u64::from(u32::MAX);
    let max_dimension = match options.max_dimension {
        Some(v) => integer_value(v, "maxDimension", 1, max_value)? as u32,
        None => defaults.max_dimension,
    };
    let max_pixels = match options.max_pixels {
        Some(v) => integer_value(v, "maxPixels", 1, max_value)?,
        None => defaults.max_pixels,
    };
    Ok(NormalizeOptions {
        max_dimension,
        max_pixels,
        format,
        quality,
        background,
    })
}

#[napi]
pub fn probe_image(data: Uint8Array) -> napi::Result<NativeImageInfo> {
    let info = catch_napi("image probe", || probe_image_data(&data))?;
    Ok(info.into())
}

#[napi(ts_return_type = "Promise<NativeNormalizedImage>")]
pub fn normalize_image(
    data: Uint8Array,
    options: Option<NativeNormalizeOptions>,
) -> napi::Result<AsyncTask<NormalizeTask>> {
    let options = parse_normalize_options(options).map_err(napi::Error::from)?;
    Ok(AsyncTask::new(NormalizeTask { data, options }))
}

#[napi(js_name = "NativeWelcomeRenderer")]
pub struct NativeWelcomeRenderer {
    inner: Arc<RendererInner>,
}

#[napi]
impl NativeWelcomeRenderer {
    #[napi(constructor)]
    pub fn new(fonts: NativeFonts, options: Option<NativeRendererOptions>) -> napi::Result<Self> {
        let options = match options {
            Some(options) => renderer_options(options).map_err(napi::Error::from)?,
            None => RendererOptions::default(),
        };
        let regular = fonts.regular.to_vec();
        let bold = fonts.bold.map(|buffer| buffer.to_vec());
        let fallback = fonts
            .fallback
            .unwrap_or_default()
            .into_iter()
            .map(|buffer| buffer.to_vec())
            .collect();

        let inner = catch_napi("renderer initialization", || {
            RendererInner::new(regular, bold, fallback, options)
        })?;

        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    #[napi]
    pub fn render(&self, scene: NativeScene) -> napi::Result<Buffer> {
        let scene = scene_from_native(scene).map_err(napi::Error::from)?;
        let output = guarded_render(&self.inner, &scene)?;
        Ok(Buffer::from(output))
    }

    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn render_async(&self, scene: NativeScene) -> napi::Result<AsyncTask<RenderTask>> {
        let scene = scene_from_native(scene).map_err(napi::Error::from)?;
        Ok(AsyncTask::new(RenderTask {
            inner: Arc::clone(&self.inner),
            scene,
        }))
    }

    #[napi]
    pub fn clear_cache(&self) -> u32 {
        self.inner.clear_cache().min(u64::from(u32::MAX)) as u32
    }

    #[napi(getter)]
    pub fn stats(&self) -> NativeStats {
        self.inner.stats().into()
    }

    #[napi]
    pub fn dispose(&self) {
        self.inner.clear_cache();
    }
}

fn guarded_render(inner: &RendererInner, scene: &SceneData) -> napi::Result<Vec<u8>> {
    catch_napi("render", || inner.render(scene))
}

pub struct RenderTask {
    inner: Arc<RendererInner>,
    scene: SceneData,
}

#[napi]
impl Task for RenderTask {
    type Output = Vec<u8>;
    type JsValue = Buffer;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        guarded_render(&self.inner, &self.scene)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> napi::Result<Self::JsValue> {
        Ok(Buffer::from(output))
    }
}

pub struct NormalizeTask {
    data: Uint8Array,
    options: NormalizeOptions,
}

#[napi]
impl Task for NormalizeTask {
    type Output = NormalizedImage;
    type JsValue = NativeNormalizedImage;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        catch_napi("image normalization", || {
            normalize_image_data(&self.data, self.options)
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> napi::Result<Self::JsValue> {
        Ok(output.into())
    }
}
