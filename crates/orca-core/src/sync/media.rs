use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, ImageReader, Limits};
use orca_sync_protocol::{MAX_MEDIA_BYTES, MAX_MEDIA_DIMENSION, NORMALIZED_MAX_EDGE};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn skip_gif_sub_blocks(bytes: &[u8], mut offset: usize) -> Result<usize, String> {
    loop {
        let &block_len = bytes
            .get(offset)
            .ok_or_else(|| "Malformed GIF: truncated sub-block".to_string())?;
        offset += 1;
        if block_len == 0 {
            return Ok(offset);
        }
        offset = offset
            .checked_add(usize::from(block_len))
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| "Malformed GIF: sub-block exceeds buffer".to_string())?;
    }
}

fn check_gif_not_animated(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 13 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
        return Err("Malformed GIF header".to_string());
    }
    let mut offset = 13usize;
    let lsd_packed = bytes[10];
    if (lsd_packed & 0x80) != 0 {
        let gct_size = 3usize << ((lsd_packed & 0x07) + 1);
        offset = offset
            .checked_add(gct_size)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| "Malformed GIF: global color table exceeds buffer".to_string())?;
    }

    let mut frame_count = 0usize;
    while let Some(&introducer) = bytes.get(offset) {
        offset += 1;
        match introducer {
            0x2C => {
                frame_count += 1;
                if frame_count > 1 {
                    return Err("Animated GIF images are not supported".to_string());
                }
                let packed_idx = offset
                    .checked_add(8)
                    .filter(|&idx| idx < bytes.len())
                    .ok_or_else(|| "Malformed GIF: truncated image descriptor".to_string())?;
                let img_packed = bytes[packed_idx];
                offset += 9;
                if (img_packed & 0x80) != 0 {
                    let lct_size = 3usize << ((img_packed & 0x07) + 1);
                    offset = offset
                        .checked_add(lct_size)
                        .filter(|&end| end <= bytes.len())
                        .ok_or_else(|| {
                            "Malformed GIF: local color table exceeds buffer".to_string()
                        })?;
                }
                if offset >= bytes.len() {
                    return Err("Malformed GIF: missing LZW minimum code size".to_string());
                }
                offset += 1;
                offset = skip_gif_sub_blocks(bytes, offset)?;
            }
            0x21 => {
                if offset >= bytes.len() {
                    return Err("Malformed GIF: truncated extension introducer".to_string());
                }
                offset += 1;
                offset = skip_gif_sub_blocks(bytes, offset)?;
            }
            0x3B => return Ok(()),
            _ => return Err("Malformed GIF: unexpected block introducer".to_string()),
        }
    }

    if frame_count == 0 {
        return Err("Malformed GIF: contains no image frames".to_string());
    }
    Ok(())
}

fn check_header_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("Image dimensions must be greater than zero".to_string());
    }
    if width > MAX_MEDIA_DIMENSION || height > MAX_MEDIA_DIMENSION {
        return Err(format!(
            "Image dimensions {width}x{height} exceed maximum {MAX_MEDIA_DIMENSION}x{MAX_MEDIA_DIMENSION}"
        ));
    }
    Ok(())
}

fn peek_png_ihdr_dimensions(raw: &[u8]) -> Option<(u32, u32)> {
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if raw.len() < 33 || &raw[..8] != PNG_MAGIC {
        return None;
    }
    let ihdr_len = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
    if ihdr_len != 13 || &raw[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
    let height = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
    Some((width, height))
}

pub fn normalize_image_bytes(raw: &[u8]) -> Result<NormalizedImage, String> {
    if raw.is_empty() {
        return Err("Image payload is empty".to_string());
    }

    if let Some((ihdr_w, ihdr_h)) = peek_png_ihdr_dimensions(raw) {
        check_header_dimensions(ihdr_w, ihdr_h)?;
    }

    let header_reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| format!("Failed to inspect image format: {e}"))?;
    let format = header_reader
        .format()
        .ok_or_else(|| "Unsupported or unrecognized image format".to_string())?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
    ) {
        return Err(format!("Unsupported image format: {format:?}"));
    }

    let (header_w, header_h) = header_reader
        .into_dimensions()
        .map_err(|e| format!("Failed to read image header dimensions: {e}"))?;
    check_header_dimensions(header_w, header_h)?;

    if format == ImageFormat::Gif {
        check_gif_not_animated(raw)?;
    }

    let mut decode_reader = ImageReader::new(Cursor::new(raw));
    decode_reader.set_format(format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_MEDIA_DIMENSION);
    limits.max_image_height = Some(MAX_MEDIA_DIMENSION);
    limits.max_alloc = Some(512 * 1024 * 1024);
    decode_reader.limits(limits);

    let decoded = decode_reader
        .decode()
        .map_err(|e| format!("Failed to decode image: {e}"))?;

    let resized = if decoded.width() > NORMALIZED_MAX_EDGE || decoded.height() > NORMALIZED_MAX_EDGE
    {
        decoded.resize(NORMALIZED_MAX_EDGE, NORMALIZED_MAX_EDGE, FilterType::Lanczos3)
    } else {
        decoded
    };

    let (out_w, out_h, raw_pixels, color_type) = if resized.color().has_alpha() {
        let rgba = resized.to_rgba8();
        (
            rgba.width(),
            rgba.height(),
            rgba.into_raw(),
            ExtendedColorType::Rgba8,
        )
    } else {
        let rgb = resized.to_rgb8();
        (
            rgb.width(),
            rgb.height(),
            rgb.into_raw(),
            ExtendedColorType::Rgb8,
        )
    };
    if out_w == 0 || out_h == 0 {
        return Err("Normalized image dimensions must be greater than zero".to_string());
    }

    // Re-encoding from raw RGB/RGBA pixels strips EXIF, ICC, XMP, and PNG text metadata.
    let mut webp_bytes = Vec::new();
    let webp_res = WebPEncoder::new_lossless(&mut webp_bytes).encode(
        &raw_pixels,
        out_w,
        out_h,
        color_type,
    );

    let (bytes, mime_type, ext) = match webp_res {
        Ok(()) if webp_bytes.len() <= MAX_MEDIA_BYTES => {
            (webp_bytes, "image/webp".to_string(), "webp")
        }
        _ => {
            let mut png_bytes = Vec::new();
            PngEncoder::new_with_quality(
                &mut png_bytes,
                CompressionType::Best,
                PngFilterType::Adaptive,
            )
            .write_image(&raw_pixels, out_w, out_h, color_type)
            .map_err(|e| format!("Failed to encode normalized PNG fallback: {e}"))?;
            if png_bytes.len() > MAX_MEDIA_BYTES {
                return Err(format!(
                    "Normalized image exceeds maximum size of {MAX_MEDIA_BYTES} bytes"
                ));
            }
            (png_bytes, "image/png".to_string(), "png")
        }
    };

    let sha256 = sha256_hex(&bytes);
    Ok(NormalizedImage {
        bytes,
        mime_type,
        ext,
        width: out_w,
        height: out_h,
        sha256,
    })
}

fn validate_cache_media_id(media_id: &str) -> Result<(), String> {
    if media_id.is_empty()
        || media_id.len() > 128
        || !media_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("Invalid media_id for cache path".to_string());
    }
    Ok(())
}

pub fn save_normalized_media_to_cache(
    cache_dir: &Path,
    media_id: &str,
    normalized: &NormalizedImage,
) -> Result<PathBuf, String> {
    validate_cache_media_id(media_id)?;
    if !matches!(normalized.ext, "webp" | "png" | "jpg") {
        return Err(format!("Unsupported cache extension: {}", normalized.ext));
    }
    if normalized.bytes.len() > MAX_MEDIA_BYTES {
        return Err(format!(
            "Normalized image exceeds maximum size of {MAX_MEDIA_BYTES} bytes"
        ));
    }

    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("Failed to create media cache directory: {e}"))?;

    let target_path = cache_dir.join(format!("{media_id}.{}", normalized.ext));
    let tmp_path = cache_dir.join(format!(
        ".{media_id}.{}.{}.tmp",
        uuid::Uuid::new_v4(),
        normalized.ext
    ));

    let write_res = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("Failed to create temp cache file: {e}"))?;
        file.write_all(&normalized.bytes)
            .map_err(|e| format!("Failed to write temp cache file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync temp cache file: {e}"))?;
        drop(file);
        fs::rename(&tmp_path, &target_path)
            .map_err(|e| format!("Failed to commit cache file: {e}"))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(target_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                if (crc & 1) != 0 {
                    crc = (crc >> 1) ^ 0xEDB8_8320;
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    fn inject_png_chunk_before_iend(png: &[u8], chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let iend_offset = png.len() - 12;
        assert_eq!(&png[iend_offset + 4..iend_offset + 8], b"IEND");
        let mut out = Vec::with_capacity(png.len() + 12 + data.len());
        out.extend_from_slice(&png[..iend_offset]);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let crc_start = out.len();
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        let crc = crc32(&out[crc_start..]);
        out.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&png[iend_offset..]);
        out
    }

    fn build_header_only_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&13u32.to_be_bytes());
        let crc_start = out.len();
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        let crc = crc32(&out[crc_start..]);
        out.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        let iend_crc = crc32(b"IEND");
        out.extend_from_slice(b"IEND");
        out.extend_from_slice(&iend_crc.to_be_bytes());
        out
    }

    fn build_two_frame_animated_gif() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"GIF89a");
        // Logical screen descriptor: 2x2, GCT flag set (2 colors)
        out.extend_from_slice(&[2, 0, 2, 0, 0x80, 0, 0]);
        // Global color table (2 colors: black, white)
        out.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        // Graphic control extension + image descriptor frame 1
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x00, 10, 0, 0, 0x00]);
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0]);
        out.extend_from_slice(&[0x02, 0x02, 0x4C, 0x01, 0x00]);
        // Graphic control extension + image descriptor frame 2
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x00, 10, 0, 0, 0x00]);
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 2, 0, 2, 0, 0]);
        out.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00]);
        // Trailer
        out.push(0x3B);
        out
    }

    #[test]
    fn test_normalize_resizes_strips_png_text_and_validates_limits() {
        let img = ImageBuffer::from_fn(2400, 1200, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
        });
        let mut raw_png = Vec::new();
        img.write_to(&mut Cursor::new(&mut raw_png), ImageFormat::Png)
            .expect("encode source png");
        let with_meta = inject_png_chunk_before_iend(&raw_png, b"tEXt", b"Comment\0secret-exif");

        let norm = normalize_image_bytes(&with_meta).expect("normalize succeeds");
        assert_eq!(norm.width, NORMALIZED_MAX_EDGE);
        assert_eq!(norm.height, 960);
        assert!(norm.bytes.len() <= MAX_MEDIA_BYTES);
        assert_eq!(norm.sha256, sha256_hex(&norm.bytes));
        assert!(norm.mime_type == "image/webp" || norm.mime_type == "image/png");
        for forbidden in [b"tEXt", b"eXIf", b"iTXt", b"zTXt", b"EXIF", b"XMP "] {
            assert!(
                !norm.bytes.windows(forbidden.len()).any(|w| w == forbidden),
                "unexpected metadata signature {:?} found in normalized bytes",
                std::str::from_utf8(forbidden)
            );
        }
        assert!(
            !norm
                .bytes
                .windows(b"secret-exif".len())
                .any(|w| w == b"secret-exif")
        );

        if norm.mime_type == "image/webp" && norm.bytes.len() >= 21 && &norm.bytes[12..16] == b"VP8X"
        {
            let flags = norm.bytes[20];
            assert_eq!(flags & (0x08 | 0x04), 0, "VP8X metadata bits must be cleared");
        }

        // Header declaring 9000x100 must be rejected before full decode.
        let oversized = build_header_only_png(9000, 100);
        let err = normalize_image_bytes(&oversized).expect_err("oversized image rejected");
        assert!(
            err.contains("9000") || err.contains("8192"),
            "unexpected error for oversized image: {err}"
        );

        // Animated GIF must be rejected.
        let gif = build_two_frame_animated_gif();
        let gif_err = normalize_image_bytes(&gif).expect_err("animated gif rejected");
        assert!(
            gif_err.to_ascii_lowercase().contains("animated"),
            "unexpected error for animated gif: {gif_err}"
        );
    }

    #[test]
    fn test_save_normalized_media_to_cache_atomic_and_rejects_traversal() {
        let dir = std::env::temp_dir().join(format!("orca-media-cache-{}", uuid::Uuid::new_v4()));
        let img = NormalizedImage {
            bytes: b"RIFFxxxxWEBP".to_vec(),
            mime_type: "image/webp".to_string(),
            ext: "webp",
            width: 10,
            height: 10,
            sha256: sha256_hex(b"RIFFxxxxWEBP"),
        };

        let id = uuid::Uuid::new_v4().to_string();
        let saved = save_normalized_media_to_cache(&dir, &id, &img).expect("cache write succeeds");
        assert_eq!(saved, dir.join(format!("{id}.webp")));
        assert_eq!(fs::read(&saved).expect("read cached"), img.bytes);

        let updated = NormalizedImage {
            bytes: b"RIFFyyyyWEBP".to_vec(),
            sha256: sha256_hex(b"RIFFyyyyWEBP"),
            ..img.clone()
        };
        let saved_again =
            save_normalized_media_to_cache(&dir, &id, &updated).expect("atomic overwrite succeeds");
        assert_eq!(saved_again, saved);
        assert_eq!(fs::read(&saved_again).expect("read overwritten"), updated.bytes);

        for bad_id in ["../evil", "..\\evil", "a/b", "a\\b", "", "foo.webp", "id with space"] {
            assert!(
                save_normalized_media_to_cache(&dir, bad_id, &img).is_err(),
                "expected rejection for media_id={bad_id:?}"
            );
        }

        let entries: Vec<_> = fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(entries.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
