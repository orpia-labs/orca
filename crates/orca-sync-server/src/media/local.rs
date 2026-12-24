use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use aws_lc_rs::hmac::{self, Key, HMAC_SHA256};
use orca_sync_protocol::dto::MediaVisibility;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::media::{mime_to_ext, validate_uuid, BoxFuture, MediaStore, MediaStoreError, MediaUrlOp, SignedUrl};

pub struct LocalMediaStore {
    root_dir: PathBuf,
    signing_secret: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for LocalMediaStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalMediaStore")
            .field("root_dir", &self.root_dir)
            .field("signing_secret", &"[REDACTED]")
            .finish()
    }
}

impl LocalMediaStore {
    pub fn new(root_dir: impl Into<PathBuf>, signing_secret: Vec<u8>) -> Result<Self, MediaStoreError> {
        let root_dir = root_dir.into();
        if root_dir.as_os_str().is_empty() {
            return Err(MediaStoreError::InvalidKey(
                "SYNC_MEDIA_DIR must not be empty".to_string(),
            ));
        }
        if signing_secret.is_empty() {
            return Err(MediaStoreError::InvalidKey(
                "SYNC_MEDIA_SIGNING_SECRET must not be empty".to_string(),
            ));
        }
        fs::create_dir_all(&root_dir)
            .map_err(|e| MediaStoreError::Io(format!("Failed to create media directory: {e}")))?;
        Ok(Self {
            root_dir,
            signing_secret: Zeroizing::new(signing_secret),
        })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    fn compute_sig(&self, op: MediaUrlOp, media_id_lower: &str, exp: i64) -> String {
        let canonical = format!("{}\n{media_id_lower}\n{exp}", op.as_str());
        let key = Key::new(HMAC_SHA256, &self.signing_secret);
        let tag = hmac::sign(&key, canonical.as_bytes());
        hex::encode(tag.as_ref())
    }

    fn sign_url(
        &self,
        op: MediaUrlOp,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError> {
        let uuid = validate_uuid(media_id)?;
        let media_id_lower = uuid.hyphenated().to_string();
        let ttl_i64 = i64::try_from(ttl_secs)
            .map_err(|_| MediaStoreError::InvalidKey("Media URL TTL overflow".to_string()))?;
        let exp = now_secs
            .checked_add(ttl_i64)
            .ok_or_else(|| MediaStoreError::InvalidKey("Media URL expiry overflow".to_string()))?;
        let expires_at_ms = exp
            .checked_mul(1000)
            .ok_or_else(|| MediaStoreError::InvalidKey("Media URL expiry overflow".to_string()))?;
        let sig = self.compute_sig(op, &media_id_lower, exp);
        let path_prefix = match op {
            MediaUrlOp::Upload => "/api/v1/media/upload",
            MediaUrlOp::Download => "/api/v1/media/download",
        };
        Ok(SignedUrl {
            url: format!("{path_prefix}/{media_id_lower}?exp={exp}&sig={sig}"),
            expires_at_ms,
        })
    }

    fn resolve_safe_path(&self, object_key: &str) -> Result<PathBuf, MediaStoreError> {
        if object_key.is_empty()
            || object_key.contains('\0')
            || object_key.contains('\\')
            || object_key.contains(':')
            || object_key.starts_with('/')
        {
            return Err(MediaStoreError::InvalidKey("Invalid media object key".to_string()));
        }
        let parts: Vec<&str> = object_key.split('/').collect();
        if parts.len() != 3 {
            return Err(MediaStoreError::InvalidKey("Invalid media object key".to_string()));
        }
        let [visibility, owner, filename] = [parts[0], parts[1], parts[2]];
        if !matches!(visibility, "private" | "community") {
            return Err(MediaStoreError::InvalidKey("Invalid media visibility segment".to_string()));
        }
        if !is_safe_owner_segment(owner) {
            return Err(MediaStoreError::InvalidKey("Invalid media owner segment".to_string()));
        }
        let Some((stem, ext)) = filename.split_once('.') else {
            return Err(MediaStoreError::InvalidKey("Invalid media filename".to_string()));
        };
        let _ = validate_uuid(stem)?;
        if !matches!(ext, "webp" | "png" | "jpg") {
            return Err(MediaStoreError::InvalidKey("Invalid media file extension".to_string()));
        }

        let candidate = self.root_dir.join(visibility).join(owner).join(filename);
        if !candidate.starts_with(&self.root_dir) {
            return Err(MediaStoreError::InvalidKey(
                "Resolved media path escapes root directory".to_string(),
            ));
        }
        Ok(candidate)
    }
}

impl MediaStore for LocalMediaStore {
    fn store_name(&self) -> &'static str {
        "local"
    }

    fn build_object_key(
        &self,
        visibility: MediaVisibility,
        owner_user_id: &str,
        media_id: &str,
        mime_type: &str,
    ) -> Result<String, MediaStoreError> {
        if owner_user_id.trim().is_empty() {
            return Err(MediaStoreError::InvalidKey(
                "owner_user_id must not be empty".to_string(),
            ));
        }
        let uuid = validate_uuid(media_id)?;
        let ext = mime_to_ext(mime_type)
            .map_err(|e| MediaStoreError::InvalidKey(e.to_string()))?;
        let owner_seg = safe_owner_segment(owner_user_id);
        Ok(format!(
            "{}/{}/{}.{}",
            visibility.as_str(),
            owner_seg,
            uuid.hyphenated(),
            ext
        ))
    }

    fn sign_upload_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError> {
        self.sign_url(MediaUrlOp::Upload, media_id, ttl_secs, now_secs)
    }

    fn sign_download_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError> {
        self.sign_url(MediaUrlOp::Download, media_id, ttl_secs, now_secs)
    }

    fn verify_signed_url(
        &self,
        op: MediaUrlOp,
        media_id: &str,
        exp: i64,
        sig: &str,
        now_secs: i64,
    ) -> Result<(), MediaStoreError> {
        let uuid = validate_uuid(media_id)
            .map_err(|_| MediaStoreError::Forbidden("Invalid media identifier".to_string()))?;
        if exp < now_secs {
            return Err(MediaStoreError::Forbidden("Signed media URL expired".to_string()));
        }
        if sig.len() != 64 || !sig.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(MediaStoreError::Forbidden("Invalid signed media URL signature".to_string()));
        }
        let provided = hex::decode(sig)
            .map_err(|_| MediaStoreError::Forbidden("Invalid signed media URL signature".to_string()))?;
        let media_id_lower = uuid.hyphenated().to_string();
        let canonical = format!("{}\n{media_id_lower}\n{exp}", op.as_str());
        let key = Key::new(HMAC_SHA256, &self.signing_secret);
        let expected = hmac::sign(&key, canonical.as_bytes());
        if !bool::from(provided.as_slice().ct_eq(expected.as_ref())) {
            return Err(MediaStoreError::Forbidden("Invalid signed media URL signature".to_string()));
        }
        Ok(())
    }

    fn write_object<'a>(
        &'a self,
        object_key: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<(), MediaStoreError>> {
        let target_result = self.resolve_safe_path(object_key);
        let data = bytes.to_vec();
        Box::pin(async move {
            let target = target_result?;
            tokio::task::spawn_blocking(move || {
                let parent = target.parent().ok_or_else(|| {
                    MediaStoreError::InvalidKey("Media target missing parent directory".to_string())
                })?;
                fs::create_dir_all(parent).map_err(|e| {
                    MediaStoreError::Io(format!("Failed to create media subdirectory: {e}"))
                })?;
                let tmp_path = parent.join(format!(".tmp-{}", Uuid::new_v4()));
                let write_res = (|| -> std::io::Result<()> {
                    let mut file = File::create(&tmp_path)?;
                    file.write_all(&data)?;
                    file.sync_all()?;
                    Ok(())
                })();
                if let Err(e) = write_res {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(MediaStoreError::Io(format!("Failed to write media object: {e}")));
                }
                if let Err(e) = fs::rename(&tmp_path, &target) {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(MediaStoreError::Io(format!("Failed to finalize media object: {e}")));
                }
                Ok(())
            })
            .await
            .map_err(|e| MediaStoreError::Io(format!("Media write worker failed: {e}")))?
        })
    }

    fn read_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<Vec<u8>, MediaStoreError>> {
        let target_result = self.resolve_safe_path(object_key);
        Box::pin(async move {
            let target = target_result?;
            tokio::task::spawn_blocking(move || {
                fs::read(&target).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        MediaStoreError::NotFound
                    } else {
                        MediaStoreError::Io(format!("Failed to read media object: {e}"))
                    }
                })
            })
            .await
            .map_err(|e| MediaStoreError::Io(format!("Media read worker failed: {e}")))?
        })
    }

    fn delete_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<(), MediaStoreError>> {
        let target_result = self.resolve_safe_path(object_key);
        Box::pin(async move {
            let target = target_result?;
            tokio::task::spawn_blocking(move || match fs::remove_file(&target) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(MediaStoreError::Io(format!("Failed to delete media object: {e}"))),
            })
            .await
            .map_err(|e| MediaStoreError::Io(format!("Media delete worker failed: {e}")))?
        })
    }
}

fn is_safe_owner_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 128
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn safe_owner_segment(owner_user_id: &str) -> String {
    if is_safe_owner_segment(owner_user_id) {
        owner_user_id.to_string()
    } else {
        let digest = Sha256::digest(owner_user_id.as_bytes());
        format!("h_{}", &hex::encode(digest)[..32])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_traversal_and_scopes_hmac_to_op_id_and_expiry() {
        let dir = std::env::temp_dir().join(format!("orca-local-media-{}", Uuid::new_v4()));
        let store = LocalMediaStore::new(&dir, b"media-secret-012345".to_vec()).unwrap();
        let dbg = format!("{store:?}");
        assert!(!dbg.contains("media-secret-012345"));

        let id = Uuid::new_v4().to_string();
        assert!(store.resolve_safe_path("../secret/file.png").is_err());
        assert!(store
            .resolve_safe_path(&format!("private/../../{id}.png"))
            .is_err());
        assert!(store
            .resolve_safe_path(&format!("private/user-1/{id}.svg"))
            .is_err());
        assert!(store
            .build_object_key(MediaVisibility::Private, "user-1", "../escape", "image/png")
            .is_err());

        // Hostile user IDs with traversal chars get hashed into a safe segment.
        let key = store
            .build_object_key(MediaVisibility::Private, "../etc/passwd", &id, "image/png")
            .unwrap();
        assert!(key.starts_with("private/h_"));
        assert!(store.resolve_safe_path(&key).is_ok());

        let signed = store.sign_upload_url(&id, 60, 1000).unwrap();
        let sig = signed
            .url
            .split("&sig=")
            .nth(1)
            .expect("sig query parameter");
        assert!(store
            .verify_signed_url(MediaUrlOp::Upload, &id, 1060, sig, 1000)
            .is_ok());
        // Download op must reject upload signature.
        assert!(store
            .verify_signed_url(MediaUrlOp::Download, &id, 1060, sig, 1000)
            .is_err());
        // Expired URL must fail.
        assert!(store
            .verify_signed_url(MediaUrlOp::Upload, &id, 1060, sig, 1061)
            .is_err());
        // Different media ID must fail.
        assert!(store
            .verify_signed_url(MediaUrlOp::Upload, &Uuid::new_v4().to_string(), 1060, sig, 1000)
            .is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
