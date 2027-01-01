use std::io::Cursor;

use core_types::AppError;
use png::{BitDepth, ColorType, Decoder, Transformations};

use super::super::PNG_MAGIC;
use super::remote::MAX_SKIN_BYTES;

const MAX_DECODED_SKIN_BUFFER_BYTES: usize = 1024 * 1024 * 4;

pub(super) fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// Validates that a PNG is a valid Minecraft skin texture (64x64, legacy 64x32, or HD 1:1 / 2:1).
pub fn validate_skin_png_bytes(bytes: &[u8]) -> Result<(u32, u32), AppError> {
    if bytes.len() > MAX_SKIN_BYTES {
        return Err(AppError::Validation(
            "皮肤 PNG 文件过大（上限 512 KiB）".to_string(),
        ));
    }
    let Some((w, h)) = parse_png_dimensions(bytes) else {
        return Err(AppError::Validation("不是有效的 PNG 图片文件".to_string()));
    };
    let valid_ratio = (w == h || w == h * 2) && (64..=1024).contains(&w) && w % 64 == 0;
    if !valid_ratio {
        return Err(AppError::Validation(format!(
            "皮肤尺寸 {w}×{h} 不符合 Minecraft 皮肤规范（需为 64×64、64×32 或同比例高清皮肤）"
        )));
    }
    Ok((w, h))
}

/// Inspects a Minecraft skin PNG's actual pixel UV geometry to detect 3px Slim (Alex) arms,
/// matching `skinview-utils`'s `inferModelType` standard used across Minecraft launchers:
///
/// Compared with 4px Classic arms, 3px Slim arms leave 2px-wide unused columns at:
/// - Right arm: `(50, 16, 2, 4)` and `(54, 20, 2, 12)`
/// - Left arm (on 1:1 64x64 skins): `(42, 48, 2, 4)` and `(46, 52, 2, 12)`
///
/// Because first-layer skin pixels cannot be transparent on a 4px Classic skin, any transparent
/// pixel (`alpha < 255`) in those unused columns — or all-black / all-white filler across all
/// unused columns — identifies a 3px Slim skin even when Mojang/Yggdrasil omits `metadata.model`.
pub fn infer_skin_png_is_slim(bytes: &[u8]) -> bool {
    let Ok((w, h)) = validate_skin_png_bytes(bytes) else {
        return false;
    };
    // Legacy 2:1 (64x32 pre-1.8) skins only define 4px Classic Steve arms
    if h != w {
        return false;
    }

    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };

    let Some(buf_len) = reader.output_buffer_size() else {
        return false;
    };
    if buf_len == 0 || buf_len > MAX_DECODED_SKIN_BUFFER_BYTES {
        return false;
    }

    let mut buf = vec![0u8; buf_len];
    let Ok(info) = reader.next_frame(&mut buf) else {
        return false;
    };
    if info.width != w || info.height != h || info.bit_depth != BitDepth::Eight {
        return false;
    }

    let pixel_bytes = &buf[..info.buffer_size()];
    let width = w as usize;
    let scale = width / 64;

    let get_rgba = |x: usize, y: usize| -> Option<[u8; 4]> {
        let idx = y.checked_mul(width)?.checked_add(x)?;
        match info.color_type {
            ColorType::Rgba => {
                let off = idx.checked_mul(4)?;
                let s = pixel_bytes.get(off..off + 4)?;
                Some([s[0], s[1], s[2], s[3]])
            }
            ColorType::Rgb => {
                let off = idx.checked_mul(3)?;
                let s = pixel_bytes.get(off..off + 3)?;
                Some([s[0], s[1], s[2], 0xff])
            }
            ColorType::GrayscaleAlpha => {
                let off = idx.checked_mul(2)?;
                let s = pixel_bytes.get(off..off + 2)?;
                Some([s[0], s[0], s[0], s[1]])
            }
            ColorType::Grayscale => {
                let v = *pixel_bytes.get(idx)?;
                Some([v, v, v, 0xff])
            }
            ColorType::Indexed => None,
        }
    };

    let rects: &[(usize, usize, usize, usize)] = &[
        (50, 16, 2, 4),
        (54, 20, 2, 12),
        (42, 48, 2, 4),
        (46, 52, 2, 12),
    ];

    let rect_has_transparency = |&(x0, y0, rw, rh): &(usize, usize, usize, usize)| -> bool {
        for y in (y0 * scale)..((y0 + rh) * scale) {
            for x in (x0 * scale)..((x0 + rw) * scale) {
                if get_rgba(x, y).is_some_and(|px| px[3] != 0xff) {
                    return true;
                }
            }
        }
        false
    };

    let rect_all_equal =
        |&(x0, y0, rw, rh): &(usize, usize, usize, usize), target: [u8; 4]| -> bool {
            for y in (y0 * scale)..((y0 + rh) * scale) {
                for x in (x0 * scale)..((x0 + rw) * scale) {
                    if get_rgba(x, y) != Some(target) {
                        return false;
                    }
                }
            }
            true
        };

    rects.iter().any(rect_has_transparency)
        || rects.iter().all(|r| rect_all_equal(r, [0, 0, 0, 0xff]))
        || rects
            .iter()
            .all(|r| rect_all_equal(r, [0xff, 0xff, 0xff, 0xff]))
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64_STD;

    use super::*;
    use crate::visual_assets::procedural_blocks::{
        encode_rgba_png, generate_procedural_skin_data_url,
    };

    #[test]
    fn validates_dimensions_and_infers_slim_vs_wide_uv_layout() {
        let valid_64 = encode_rgba_png(64, 64, &[255u8; 64 * 64 * 4]);
        let valid_legacy = encode_rgba_png(64, 32, &[180, 140, 100, 255].repeat(64 * 32));
        let valid_hd = encode_rgba_png(128, 128, &[180, 140, 100, 255].repeat(128 * 128));
        let invalid_odd = encode_rgba_png(50, 50, &[255u8; 50 * 50 * 4]);

        assert_eq!(validate_skin_png_bytes(&valid_64).unwrap(), (64, 64));
        assert_eq!(validate_skin_png_bytes(&valid_legacy).unwrap(), (64, 32));
        assert_eq!(validate_skin_png_bytes(&valid_hd).unwrap(), (128, 128));
        assert!(validate_skin_png_bytes(&invalid_odd).is_err());

        // Classic 4px Steve procedural skin fills all 4px arm faces opaquely -> NOT slim
        let steve_url = generate_procedural_skin_data_url("steve-seed", false);
        let steve_bytes = BASE64_STD
            .decode(steve_url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        assert_eq!(parse_png_dimensions(&steve_bytes), Some((64, 64)));
        assert!(!infer_skin_png_is_slim(&steve_bytes));

        // Slim 3px Alex procedural skin leaves (50..52,16..20) & (54..56,20..32) transparent -> SLIM
        let alex_url = generate_procedural_skin_data_url("alex-seed", true);
        let alex_bytes = BASE64_STD
            .decode(alex_url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        assert_eq!(parse_png_dimensions(&alex_bytes), Some((64, 64)));
        assert!(infer_skin_png_is_slim(&alex_bytes));

        // Solid non-black/non-white opaque 64x32 and 128x128 -> NOT slim
        assert!(!infer_skin_png_is_slim(&valid_legacy));
        assert!(!infer_skin_png_is_slim(&valid_hd));

        // Opaque pure-white filler across unused strips -> SLIM (matches skinview-utils)
        assert!(infer_skin_png_is_slim(&valid_64));
    }
}
