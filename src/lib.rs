mod cache;
mod color;
mod encode;
mod error;
mod font;
mod image;
mod normalize;
mod render;
mod scene;
mod text;

use std::sync::Arc;

use napi::bindgen_prelude::{AsyncTask, Buffer, Env, Task};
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

#[napi(object)]
pub struct NativeFonts {
    pub regular: Buffer,
    pub bold: Option<Buffer>,
    pub fallback: Option<Vec<Buffer>>,
}

#[napi(object)]
pub struct NativeRendererOptions {
    pub system_fonts: Option<bool>,
    pub cache_bytes: Option<u32>,
    pub max_dimension: Option<u32>,
    pub max_pixels: Option<u32>,
}

impl From<NativeRendererOptions> for RendererOptions {
    fn from(value: NativeRendererOptions) -> Self {
        let defaults = Self::default();
        let default_max_pixels = u32::try_from(defaults.limits.max_pixels).unwrap_or(u32::MAX);
        Self {
            system_fonts: value.system_fonts.unwrap_or(defaults.system_fonts),
            cache_bytes: value
                .cache_bytes
                .map_or(defaults.cache_bytes, |bytes| bytes as usize),
            limits: ImageLimits {
                max_dimension: value
                    .max_dimension
                    .unwrap_or(defaults.limits.max_dimension)
                    .max(1),
                max_pixels: u64::from(value.max_pixels.unwrap_or(default_max_pixels).max(1)),
            },
        }
    }
}

#[napi(object)]
pub struct NativeNormalizeOptions {
    pub max_dimension: Option<u32>,
    pub max_pixels: Option<u32>,
    pub format: Option<String>,
    pub quality: Option<u32>,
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
    pub weight: Option<u32>,
}

#[napi(object)]
pub struct NativeScene {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub background: Option<Buffer>,
    pub background_key: Option<String>,
    pub overlay: Option<NativeOverlay>,
    pub avatar: Option<Buffer>,
    pub avatar_ellipse: Option<NativeEllipse>,
    pub texts: Vec<NativeText>,
    pub format: Option<String>,
    pub quality: Option<u32>,
    pub strict_background: Option<bool>,
}

impl From<NativeScene> for SceneData {
    fn from(value: NativeScene) -> Self {
        Self {
            width: value.width,
            height: value.height,
            background: value.background.map(|buffer| buffer.to_vec()),
            background_key: value.background_key,
            overlay: value.overlay.map(|overlay| OverlayData {
                color: overlay.color,
                opacity: overlay.opacity as f32,
            }),
            avatar: value.avatar.map(|buffer| buffer.to_vec()),
            avatar_ellipse: value.avatar_ellipse.map(|ellipse| EllipseData {
                cx: ellipse.cx as f32,
                cy: ellipse.cy as f32,
                rx: ellipse.rx as f32,
                ry: ellipse.ry as f32,
            }),
            texts: value
                .texts
                .into_iter()
                .map(|text| TextSpecData {
                    text: text.text,
                    x: text.x as f32,
                    y: text.y as f32,
                    size: text.size as f32,
                    color: text.color,
                    bold: text.weight.unwrap_or(NORMAL_TEXT_WEIGHT) >= BOLD_TEXT_WEIGHT,
                })
                .collect(),
            format: value.format,
            quality: value.quality,
            strict_background: value.strict_background.unwrap_or(false),
        }
    }
}

#[napi(object)]
pub struct NativeStats {
    pub renders: f64,
    pub cache_hits: f64,
    pub cache_misses: f64,
    pub cache_bytes: f64,
    pub cache_entries: f64,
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

fn catch_napi<T>(context: &str, value: impl FnOnce() -> RenderResult<T>) -> napi::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(value))
        .map_err(|_| RenderError::internal(format!("{context} panicked")).into_napi())?
        .map_err(napi::Error::from)
}

fn parse_normalize_options(
    options: Option<NativeNormalizeOptions>,
) -> napi::Result<NormalizeOptions> {
    let defaults = NormalizeOptions::default();
    let Some(options) = options else {
        return Ok(defaults);
    };
    let format = match options.format.as_deref() {
        Some(format) => OutputFormat::parse(format).map_err(napi::Error::from)?,
        None => defaults.format,
    };
    let quality = match options.quality {
        Some(quality) => parse_quality(quality).map_err(napi::Error::from)?,
        None => defaults.quality,
    };
    let background = match options.background {
        Some(background) => ColorU8::parse(&background).map_err(napi::Error::from)?,
        None => defaults.background,
    };
    Ok(NormalizeOptions {
        max_dimension: options
            .max_dimension
            .unwrap_or(defaults.max_dimension)
            .max(1),
        max_pixels: u64::from(
            options
                .max_pixels
                .unwrap_or_else(|| u32::try_from(defaults.max_pixels).unwrap_or(u32::MAX))
                .max(1),
        ),
        format,
        quality,
        background,
    })
}

#[napi]
pub fn probe_image(data: Buffer) -> napi::Result<NativeImageInfo> {
    let info = catch_napi("image probe", || probe_image_data(&data))?;
    Ok(info.into())
}

#[napi(ts_return_type = "Promise<NativeNormalizedImage>")]
pub fn normalize_image(
    data: Buffer,
    options: Option<NativeNormalizeOptions>,
) -> napi::Result<AsyncTask<NormalizeTask>> {
    let options = parse_normalize_options(options)?;
    Ok(AsyncTask::new(NormalizeTask {
        data: data.to_vec(),
        options,
    }))
}

#[napi(js_name = "NativeWelcomeRenderer")]
pub struct NativeWelcomeRenderer {
    inner: Arc<RendererInner>,
}

#[napi]
impl NativeWelcomeRenderer {
    #[napi(constructor)]
    pub fn new(fonts: NativeFonts, options: Option<NativeRendererOptions>) -> napi::Result<Self> {
        let options = options.map_or_else(RendererOptions::default, Into::into);
        let fallback = fonts
            .fallback
            .unwrap_or_default()
            .into_iter()
            .map(|buffer| buffer.to_vec())
            .collect();

        let inner = catch_napi("renderer initialization", || {
            RendererInner::new(
                fonts.regular.to_vec(),
                fonts.bold.map(|buffer| buffer.to_vec()),
                fallback,
                options,
            )
        })?;

        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    #[napi]
    pub fn render(&self, scene: NativeScene) -> napi::Result<Buffer> {
        let scene = SceneData::from(scene);
        let output = guarded_render(&self.inner, &scene)?;
        Ok(Buffer::from(output))
    }

    #[napi(ts_return_type = "Promise<Buffer>")]
    pub fn render_async(&self, scene: NativeScene) -> AsyncTask<RenderTask> {
        AsyncTask::new(RenderTask {
            inner: Arc::clone(&self.inner),
            scene: scene.into(),
        })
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
    data: Vec<u8>,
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
