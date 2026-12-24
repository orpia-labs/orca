pub mod local;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use orca_sync_protocol::dto::MediaVisibility;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub const MAX_MEDIA_BYTES: usize = orca_sync_protocol::MAX_MEDIA_BYTES;
pub const MAX_MEDIA_DIMENSION: u32 = orca_sync_protocol::MAX_MEDIA_DIMENSION;
pub const ALLOWED_MEDIA_MIMES: [&str; 3] = ["image/webp", "image/png", "image/jpeg"];
pub const MEDIA_UPLOAD_TTL_SECS: u64 = 600;
pub const MEDIA_DOWNLOAD_TTL_SECS: u64 = 3600;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaUrlOp {
    Upload,
    Download,
}

impl MediaUrlOp {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedUrl {
    pub url: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaValidationError {
    TooLarge,
    UnsupportedMime(String),
    InvalidSha256(String),
    MagicMismatch(String),
    MalformedImage(String),
    DimensionsExceeded { width: u32, height: u32 },
    MetadataNotStripped(String),
}

impl fmt::Display for MediaValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "Image exceeds maximum size of {MAX_MEDIA_BYTES} bytes"),
            Self::UnsupportedMime(msg)
            | Self::InvalidSha256(msg)
            | Self::MagicMismatch(msg)
            | Self::MalformedImage(msg)
            | Self::MetadataNotStripped(msg) => f.write_str(msg),
            Self::DimensionsExceeded { width, height } => write!(
                f,
                "Image dimensions {width}x{height} exceed maximum {MAX_MEDIA_DIMENSION}x{MAX_MEDIA_DIMENSION}"
            ),
        }
    }
}

impl std::error::Error for MediaValidationError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaStoreError {
    InvalidKey(String),
    NotFound,
    Forbidden(String),
    Io(String),
}

impl fmt::Display for MediaStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("Media object not found"),
            Self::Forbidden(msg) => f.write_str(msg),
            Self::Io(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for MediaStoreError {}

pub trait MediaStore: Send + Sync {
    fn store_name(&self) -> &'static str;

    fn build_object_key(
        &self,
        visibility: MediaVisibility,
        owner_user_id: &str,
        media_id: &str,
        mime_type: &str,
    ) -> Result<String, MediaStoreError>;

    fn sign_upload_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError>;

    fn sign_download_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError>;

    fn verify_signed_url(
        &self,
        op: MediaUrlOp,
        media_id: &str,
        exp: i64,
        sig: &str,
        now_secs: i64,
    ) -> Result<(), MediaStoreError>;

    fn write_object<'a>(
        &'a self,
        object_key: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<(), MediaStoreError>>;

    fn read_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<Vec<u8>, MediaStoreError>>;

    fn delete_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<(), MediaStoreError>>;
}

pub fn validate_uuid(id: &str) -> Result<Uuid, MediaStoreError> {
    if id.len() != 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(MediaStoreError::InvalidKey(
            "media_id must be a canonical UUID".to_string(),
        ));
    }
    let parsed = Uuid::parse_str(id)
        .map_err(|_| MediaStoreError::InvalidKey("media_id must be a valid UUID".to_string()))?;
    if !id.eq_ignore_ascii_case(&parsed.hyphenated().to_string()) {
        return Err(MediaStoreError::InvalidKey(
            "media_id must be a canonical hyphenated UUID".to_string(),
        ));
    }
    Ok(parsed)
}

pub fn mime_to_ext(mime: &str) -> Result<&'static str, MediaValidationError> {
    match mime {
        "image/webp" => Ok("webp"),
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpg"),
        _ => Err(MediaValidationError::UnsupportedMime(
            "Unsupported media MIME type (allowed: image/webp, image/png, image/jpeg)".to_string(),
        )),
    }
}

pub fn validate_sha256_hex(hex_str: &str) -> Result<String, MediaValidationError> {
    if hex_str.len() != 64 || !hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(MediaValidationError::InvalidSha256(
            "sha256 must be a 64-character hex string".to_string(),
        ));
    }
    Ok(hex_str.to_ascii_lowercase())
}

pub fn inspect_and_validate_image(
    bytes: &[u8],
    declared_mime: &str,
    declared_sha256: &str,
) -> Result<(u32, u32), MediaValidationError> {
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(MediaValidationError::TooLarge);
    }
    let _ = mime_to_ext(declared_mime)?;
    let expected_sha = validate_sha256_hex(declared_sha256)?;
    let expected_bytes = hex::decode(&expected_sha).map_err(|_| {
        MediaValidationError::InvalidSha256("sha256 must be a valid hex string".to_string())
    })?;
    let actual_bytes = Sha256::digest(bytes);
    if !bool::from(expected_bytes.as_slice().ct_eq(actual_bytes.as_slice())) {
        return Err(MediaValidationError::InvalidSha256(
            "Uploaded image SHA-256 does not match declared digest".to_string(),
        ));
    }

    let (width, height) = match declared_mime {
        "image/png" => inspect_png(bytes)?,
        "image/jpeg" => inspect_jpeg(bytes)?,
        "image/webp" => inspect_webp(bytes)?,
        _ => unreachable!(),
    };

    validate_dimensions(width, height)?;
    Ok((width, height))
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), MediaValidationError> {
    if width == 0 || height == 0 {
        return Err(MediaValidationError::MalformedImage(
            "Image dimensions must be greater than zero".to_string(),
        ));
    }
    if width > MAX_MEDIA_DIMENSION || height > MAX_MEDIA_DIMENSION {
        return Err(MediaValidationError::DimensionsExceeded { width, height });
    }
    Ok(())
}

fn inspect_png(bytes: &[u8]) -> Result<(u32, u32), MediaValidationError> {
    const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < PNG_MAGIC.len() || &bytes[..8] != PNG_MAGIC {
        return Err(MediaValidationError::MagicMismatch(
            "Image bytes do not match image/png magic header".to_string(),
        ));
    }

    let mut offset = 8usize;
    let mut dims: Option<(u32, u32)> = None;
    let mut seen_iend = false;

    while offset < bytes.len() {
        if bytes.len() - offset < 12 {
            return Err(MediaValidationError::MalformedImage(
                "Truncated PNG chunk header".to_string(),
            ));
        }
        let chunk_len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let data_end = data_start
            .checked_add(chunk_len)
            .ok_or_else(|| MediaValidationError::MalformedImage("PNG chunk overflow".to_string()))?;
        let next_offset = data_end
            .checked_add(4)
            .ok_or_else(|| MediaValidationError::MalformedImage("PNG chunk overflow".to_string()))?;
        if next_offset > bytes.len() {
            return Err(MediaValidationError::MalformedImage(
                "Truncated PNG chunk payload".to_string(),
            ));
        }
        let data = &bytes[data_start..data_end];

        if offset == 8 && chunk_type != b"IHDR" {
            return Err(MediaValidationError::MalformedImage(
                "PNG must start with IHDR chunk".to_string(),
            ));
        }

        match chunk_type {
            b"IHDR" => {
                if dims.is_some() || chunk_len != 13 {
                    return Err(MediaValidationError::MalformedImage(
                        "Invalid or duplicate PNG IHDR chunk".to_string(),
                    ));
                }
                let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                validate_dimensions(width, height)?;
                dims = Some((width, height));
            }
            b"eXIf" | b"tEXt" | b"iTXt" | b"zTXt" => {
                return Err(MediaValidationError::MetadataNotStripped(
                    "PNG contains unstripped metadata chunk".to_string(),
                ));
            }
            b"IEND" => {
                if chunk_len != 0 {
                    return Err(MediaValidationError::MalformedImage(
                        "PNG IEND chunk must be empty".to_string(),
                    ));
                }
                if next_offset != bytes.len() {
                    return Err(MediaValidationError::MalformedImage(
                        "PNG contains trailing bytes after IEND".to_string(),
                    ));
                }
                seen_iend = true;
                break;
            }
            _ => {}
        }

        offset = next_offset;
    }

    if !seen_iend {
        return Err(MediaValidationError::MalformedImage(
            "PNG is missing IEND chunk".to_string(),
        ));
    }
    dims.ok_or_else(|| MediaValidationError::MalformedImage("PNG is missing IHDR chunk".to_string()))
}

fn inspect_jpeg(bytes: &[u8]) -> Result<(u32, u32), MediaValidationError> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 || bytes[2] != 0xFF {
        return Err(MediaValidationError::MagicMismatch(
            "Image bytes do not match image/jpeg magic header".to_string(),
        ));
    }

    let mut offset = 2usize;
    let mut dims: Option<(u32, u32)> = None;
    let mut seen_eoi = false;

    while offset < bytes.len() {
        if bytes[offset] != 0xFF {
            return Err(MediaValidationError::MalformedImage(
                "Invalid JPEG marker alignment".to_string(),
            ));
        }
        while offset < bytes.len() && bytes[offset] == 0xFF {
            offset += 1;
        }
        if offset >= bytes.len() {
            return Err(MediaValidationError::MalformedImage(
                "Truncated JPEG marker".to_string(),
            ));
        }
        let marker = bytes[offset];
        offset += 1;

        match marker {
            0xD9 => {
                if offset != bytes.len() {
                    return Err(MediaValidationError::MalformedImage(
                        "JPEG contains trailing bytes after EOI".to_string(),
                    ));
                }
                seen_eoi = true;
                break;
            }
            0x00 => {
                return Err(MediaValidationError::MalformedImage(
                    "Unexpected byte-stuffed marker outside JPEG scan".to_string(),
                ));
            }
            0x01 | 0xD0..=0xD7 => {
                continue;
            }
            0xE1 => {
                return Err(MediaValidationError::MetadataNotStripped(
                    "JPEG contains unstripped APP1/EXIF/XMP metadata".to_string(),
                ));
            }
            0xED => {
                return Err(MediaValidationError::MetadataNotStripped(
                    "JPEG contains unstripped APP13/IPTC metadata".to_string(),
                ));
            }
            _ => {
                if bytes.len() - offset < 2 {
                    return Err(MediaValidationError::MalformedImage(
                        "Truncated JPEG segment length".to_string(),
                    ));
                }
                let seg_len = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
                if seg_len < 2 || bytes.len() - offset < seg_len {
                    return Err(MediaValidationError::MalformedImage(
                        "Invalid JPEG segment length".to_string(),
                    ));
                }
                let seg_data = &bytes[offset + 2..offset + seg_len];

                if matches!(marker, 0xC0..=0xC3) {
                    if seg_data.len() < 5 {
                        return Err(MediaValidationError::MalformedImage(
                            "Truncated JPEG SOF header".to_string(),
                        ));
                    }
                    let height = u32::from(u16::from_be_bytes([seg_data[1], seg_data[2]]));
                    let width = u32::from(u16::from_be_bytes([seg_data[3], seg_data[4]]));
                    validate_dimensions(width, height)?;
                    dims = Some((width, height));
                }

                offset += seg_len;

                if marker == 0xDA {
                    // Advance across entropy-coded scan data to the next non-RST marker so
                    // trailing APP1/APP13 metadata or polyglot bytes after EOI are detected.
                    loop {
                        let Some(rel_ff) = bytes[offset..].iter().position(|&b| b == 0xFF) else {
                            return Err(MediaValidationError::MalformedImage(
                                "JPEG scan data missing EOI marker".to_string(),
                            ));
                        };
                        let marker_start = offset + rel_ff;
                        let mut next_idx = marker_start;
                        while next_idx < bytes.len() && bytes[next_idx] == 0xFF {
                            next_idx += 1;
                        }
                        if next_idx >= bytes.len() {
                            return Err(MediaValidationError::MalformedImage(
                                "Truncated JPEG marker inside scan".to_string(),
                            ));
                        }
                        let scan_marker = bytes[next_idx];
                        if scan_marker == 0x00 || (0xD0..=0xD7).contains(&scan_marker) {
                            offset = next_idx + 1;
                            continue;
                        }
                        offset = marker_start;
                        break;
                    }
                }
            }
        }
    }

    if !seen_eoi {
        return Err(MediaValidationError::MalformedImage(
            "JPEG is missing EOI marker".to_string(),
        ));
    }
    dims.ok_or_else(|| {
        MediaValidationError::MalformedImage("JPEG is missing SOF dimension header".to_string())
    })
}

fn inspect_webp(bytes: &[u8]) -> Result<(u32, u32), MediaValidationError> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return Err(MediaValidationError::MagicMismatch(
            "Image bytes do not match image/webp magic header".to_string(),
        ));
    }
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let riff_end = 8usize
        .checked_add(riff_size)
        .ok_or_else(|| MediaValidationError::MalformedImage("WebP RIFF size overflow".to_string()))?;
    if riff_size < 4 || riff_end != bytes.len() {
        return Err(MediaValidationError::MalformedImage(
            "WebP RIFF container length does not match payload size".to_string(),
        ));
    }

    let mut offset = 12usize;
    let mut dims: Option<(u32, u32)> = None;

    while offset < riff_end {
        if riff_end - offset < 8 {
            return Err(MediaValidationError::MalformedImage(
                "Truncated WebP chunk header".to_string(),
            ));
        }
        let fourcc = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let data_start = offset + 8;
        let data_end = data_start
            .checked_add(chunk_size)
            .ok_or_else(|| MediaValidationError::MalformedImage("WebP chunk overflow".to_string()))?;
        let padded_size = chunk_size
            .checked_add(chunk_size & 1)
            .ok_or_else(|| MediaValidationError::MalformedImage("WebP chunk overflow".to_string()))?;
        let next_offset = data_start
            .checked_add(padded_size)
            .ok_or_else(|| MediaValidationError::MalformedImage("WebP chunk overflow".to_string()))?;
        if data_end > riff_end || next_offset > riff_end {
            return Err(MediaValidationError::MalformedImage(
                "Truncated WebP chunk payload".to_string(),
            ));
        }
        let data = &bytes[data_start..data_end];

        match fourcc {
            b"EXIF" | b"XMP " => {
                return Err(MediaValidationError::MetadataNotStripped(
                    "WebP contains unstripped EXIF or XMP metadata chunk".to_string(),
                ));
            }
            b"VP8X" => {
                if data.len() < 10 {
                    return Err(MediaValidationError::MalformedImage(
                        "Truncated WebP VP8X chunk".to_string(),
                    ));
                }
                let flags = data[0];
                if (flags & 0x08) != 0 || (flags & 0x04) != 0 {
                    return Err(MediaValidationError::MetadataNotStripped(
                        "WebP VP8X flags indicate unstripped EXIF or XMP metadata".to_string(),
                    ));
                }
                let width = u24_le(&data[4..7]) + 1;
                let height = u24_le(&data[7..10]) + 1;
                validate_dimensions(width, height)?;
                dims = Some((width, height));
            }
            b"VP8 " => {
                if data.len() < 10 || (data[0] & 1) != 0 || data[3..6] != [0x9D, 0x01, 0x2A] {
                    return Err(MediaValidationError::MalformedImage(
                        "Invalid WebP VP8 keyframe header".to_string(),
                    ));
                }
                let width = u32::from(u16::from_le_bytes([data[6], data[7]]) & 0x3FFF);
                let height = u32::from(u16::from_le_bytes([data[8], data[9]]) & 0x3FFF);
                validate_dimensions(width, height)?;
                if dims.is_none() {
                    dims = Some((width, height));
                }
            }
            b"VP8L" => {
                if data.len() < 5 || data[0] != 0x2F {
                    return Err(MediaValidationError::MalformedImage(
                        "Invalid WebP VP8L header".to_string(),
                    ));
                }
                let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
                let width = (bits & 0x3FFF) + 1;
                let height = ((bits >> 14) & 0x3FFF) + 1;
                validate_dimensions(width, height)?;
                if dims.is_none() {
                    dims = Some((width, height));
                }
            }
            _ => {}
        }

        offset = next_offset;
    }

    dims.ok_or_else(|| {
        MediaValidationError::MalformedImage("WebP is missing image header chunk".to_string())
    })
}

fn u24_le(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn png_chunk(chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + data.len());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        out.extend_from_slice(&0u32.to_be_bytes());
        out
    }

    fn sample_png(w: u32, h: u32, extra: Option<(&[u8; 4], &[u8])>) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        if let Some((ct, d)) = extra {
            out.extend_from_slice(&png_chunk(ct, d));
        }
        out.extend_from_slice(&png_chunk(b"IEND", &[]));
        out
    }

    fn sample_webp_vp8x(w: u32, h: u32, flags: u8) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        let mut vp8x = [0u8; 10];
        vp8x[0] = flags;
        let wm1 = w - 1;
        let hm1 = h - 1;
        vp8x[4..7].copy_from_slice(&wm1.to_le_bytes()[..3]);
        vp8x[7..10].copy_from_slice(&hm1.to_le_bytes()[..3]);
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&(10u32).to_le_bytes());
        body.extend_from_slice(&vp8x);
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn rejects_all_png_metadata_chunks_and_oversize_dimensions() {
        for tag in [b"eXIf", b"tEXt", b"iTXt", b"zTXt"] {
            let png = sample_png(2, 2, Some((tag, b"meta")));
            assert!(matches!(
                inspect_and_validate_image(&png, "image/png", &sha(&png)),
                Err(MediaValidationError::MetadataNotStripped(_))
            ));
        }
        let too_wide = sample_png(8193, 1, None);
        assert!(matches!(
            inspect_and_validate_image(&too_wide, "image/png", &sha(&too_wide)),
            Err(MediaValidationError::DimensionsExceeded {
                width: 8193,
                height: 1
            })
        ));
    }

    #[test]
    fn rejects_webp_vp8x_metadata_flags_and_validates_vp8l_and_vp8x() {
        let clean = sample_webp_vp8x(16, 8, 0);
        assert_eq!(
            inspect_and_validate_image(&clean, "image/webp", &sha(&clean)).unwrap(),
            (16, 8)
        );
        for flag in [0x04, 0x08] {
            let dirty = sample_webp_vp8x(16, 8, flag);
            assert!(matches!(
                inspect_and_validate_image(&dirty, "image/webp", &sha(&dirty)),
                Err(MediaValidationError::MetadataNotStripped(_))
            ));
        }
    }

    #[test]
    fn rejects_jpeg_app1_after_scan_and_app13() {
        let mut app13 = vec![0xFF, 0xD8, 0xFF, 0xED, 0x00, 0x04, 0x01, 0x02];
        app13.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x02, 0x00, 0x02, 1, 1, 0x11, 0]);
        app13.extend_from_slice(&[0xFF, 0xD9]);
        assert!(matches!(
            inspect_and_validate_image(&app13, "image/jpeg", &sha(&app13)),
            Err(MediaValidationError::MetadataNotStripped(_))
        ));

        let mut app1_after_scan = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x02, 0x00, 0x02, 1, 1, 0x11, 0,
            0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x12, 0xFF, 0x00, 0x34,
        ];
        app1_after_scan.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x06, b'E', b'x', b'i', b'f']);
        app1_after_scan.extend_from_slice(&[0xFF, 0xD9]);
        assert!(matches!(
            inspect_and_validate_image(&app1_after_scan, "image/jpeg", &sha(&app1_after_scan)),
            Err(MediaValidationError::MetadataNotStripped(_))
        ));
    }

    #[test]
    fn validate_uuid_rejects_traversal_and_non_canonical_forms() {
        assert!(validate_uuid(&Uuid::new_v4().to_string()).is_ok());
        assert!(validate_uuid("../etc/passwd").is_err());
        assert!(validate_uuid("not-a-uuid").is_err());
        assert!(validate_uuid(&Uuid::new_v4().simple().to_string()).is_err());
    }
}
