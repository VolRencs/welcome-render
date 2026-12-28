use crate::color::{ColorU8, blend_channel};
use crate::encode::{OutputFormat, encode_rgb_jpeg, encode_rgb_png, rgba_to_rgb};
use crate::error::RenderResult;
use crate::image::{
    ImageLimits, decode_image_raw, fit_dimensions, orient_rgba, resize_rgba, swaps_dimensions,
};

const INPUT_MAX_DIMENSION: u32 = 16_384;
const INPUT_MAX_PIXELS: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct NormalizeOptions {
    pub max_dimension: u32,
    pub max_pixels: u64,
    pub format: OutputFormat,
    pub quality: u8,
    pub background: ColorU8,
}

impl Default for NormalizeOptions {
    fn default() -> Self {
        Self {
            max_dimension: 2560,
            max_pixels: 4_000_000,
            format: OutputFormat::Jpeg,
            quality: 88,
            background: ColorU8::BASE,
        }
    }
}

#[derive(Debug)]
pub struct NormalizedImage {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: &'static str,
    pub original_width: u32,
    pub original_height: u32,
    pub orientation: u8,
}

pub fn normalize_image(data: &[u8], options: NormalizeOptions) -> RenderResult<NormalizedImage> {
    let (decoded, orientation) = decode_image_raw(
        data,
        ImageLimits {
            max_dimension: INPUT_MAX_DIMENSION,
            max_pixels: INPUT_MAX_PIXELS,
        },
    )?;

    let original_width = decoded.width;
    let original_height = decoded.height;
    let (oriented_width, oriented_height) = if swaps_dimensions(orientation) {
        (original_height, original_width)
    } else {
        (original_width, original_height)
    };
    let (width, height) = fit_dimensions(
        oriented_width,
        oriented_height,
        options.max_dimension,
        options.max_pixels,
    );
    let (resize_width, resize_height) = if swaps_dimensions(orientation) {
        (height, width)
    } else {
        (width, height)
    };

    let mut rgba = decoded.rgba;
    flatten_alpha(&mut rgba, options.background);
    let resized = resize_opaque_rgba(
        &rgba,
        original_width,
        original_height,
        resize_width,
        resize_height,
    )?;
    drop(rgba);
    let (oriented, width, height) = orient_rgba(resized, resize_width, resize_height, orientation);
    let rgb = rgba_to_rgb(&oriented);
    drop(oriented);
    let encoded = match options.format {
        OutputFormat::Png => encode_rgb_png(width, height, &rgb)?,
        OutputFormat::Jpeg => encode_rgb_jpeg(width, height, &rgb, options.quality)?,
    };

    Ok(NormalizedImage {
        data: encoded,
        width,
        height,
        format: options.format.as_str(),
        original_width,
        original_height,
        orientation,
    })
}

fn flatten_alpha(rgba: &mut [u8], background: ColorU8) {
    let (pixels, rest) = rgba.as_chunks_mut::<4>();
    debug_assert!(rest.is_empty(), "RGBA buffer must be pixel aligned");
    for pixel in pixels {
        let alpha = u32::from(pixel[3]);
        if alpha == 255 {
            continue;
        }
        pixel[0] = blend_channel(pixel[0], background.r, pixel[3]);
        pixel[1] = blend_channel(pixel[1], background.g, pixel[3]);
        pixel[2] = blend_channel(pixel[2], background.b, pixel[3]);
        pixel[3] = 255;
    }
}

fn resize_opaque_rgba(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    target_width: u32,
    target_height: u32,
) -> RenderResult<Vec<u8>> {
    if target_width >= source_width && target_height >= source_height {
        return Ok(source.to_vec());
    }
    resize_rgba(
        source,
        source_width,
        source_height,
        target_width,
        target_height,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_without_upscaling() {
        let source = vec![255_u8; 4 * 4 * 4];
        assert_eq!(resize_opaque_rgba(&source, 4, 4, 4, 4).unwrap(), source);
        assert_eq!(resize_opaque_rgba(&source, 4, 4, 8, 8).unwrap(), source);
    }

    #[test]
    fn downscales_with_convolution() {
        let source = vec![
            0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ];
        let resized = resize_opaque_rgba(&source, 2, 2, 1, 1).unwrap();
        assert_eq!(resized.len(), 4);
        assert_eq!(resized[3], 255);
        assert!((170..=220).contains(&resized[0]), "got {}", resized[0]);
    }

    #[test]
    fn flattens_transparency_over_background() {
        let mut rgba = vec![10, 20, 30, 128];
        flatten_alpha(
            &mut rgba,
            ColorU8 {
                r: 100,
                g: 100,
                b: 100,
                a: 255,
            },
        );
        assert_eq!(rgba[3], 255);
        assert!(rgba[0] > 50 && rgba[0] < 70);
    }
}
