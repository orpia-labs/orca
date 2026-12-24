use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex as StdMutex, Weak};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use orca_sync_protocol::dto::{
    CommitMediaResponse, MediaMetadataResponse, MediaStatus, MediaVisibility, PresignUploadRequest,
    PresignUploadResponse, SyncEntityType,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use crate::media::{
    inspect_and_validate_image, mime_to_ext, validate_sha256_hex, validate_uuid, MediaUrlOp,
    MAX_MEDIA_BYTES, MAX_MEDIA_DIMENSION, MEDIA_DOWNLOAD_TTL_SECS, MEDIA_UPLOAD_TTL_SECS,
};
use crate::rate_limit::RateLimitBucket;
use crate::routes::{
    authenticate, check_rate_limit, now_ms, now_secs, origin_device_id, publish_change, ApiError,
};
use crate::store::{CommitMediaInput, CreatePendingMediaInput};
use crate::AppState;

#[derive(Debug, Default)]
pub struct MediaLockMap {
    locks: StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

impl MediaLockMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn acquire(self: &Arc<Self>, media_id: &str) -> MediaLockGuard {
        let mutex = {
            let mut map = self.locks.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(media_id.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };
        let weak = Arc::downgrade(&mutex);
        let guard = mutex.lock_owned().await;
        MediaLockGuard {
            map: Arc::clone(self),
            key: media_id.to_string(),
            weak,
            guard: Some(guard),
        }
    }

    pub fn active_count(&self) -> usize {
        self.locks.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

pub struct MediaLockGuard {
    map: Arc<MediaLockMap>,
    key: String,
    weak: Weak<AsyncMutex<()>>,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for MediaLockGuard {
    fn drop(&mut self) {
        // Release the async mutex guard before checking strong_count under the map lock.
        drop(self.guard.take());
        let mut map = self.map.locks.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = map.get(&self.key) {
            if Weak::as_ptr(&self.weak) == Arc::as_ptr(current) && Arc::strong_count(current) == 1 {
                map.remove(&self.key);
            }
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SignedMediaQuery {
    pub exp: i64,
    pub sig: String,
}

#[derive(Debug, Deserialize)]
pub struct CommitMediaQuery {
    pub origin_device_id: Option<String>,
}

pub async fn presign_upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PresignUploadRequest>,
) -> Result<Json<PresignUploadResponse>, ApiError> {
    let user = authenticate(&state, "POST", "/api/v1/media/presign-upload", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::Media, &user.user_id)?;

    let media_uuid = validate_uuid(&req.media_id)?;
    let media_id = media_uuid.hyphenated().to_string();
    let _ = mime_to_ext(&req.mime_type)?;
    if req.size_bytes == 0 {
        return Err(ApiError::bad_request(
            "invalid_media",
            "sizeBytes must be greater than zero",
        ));
    }
    if req.size_bytes > MAX_MEDIA_BYTES as u64 {
        return Err(ApiError::payload_too_large(
            "Image exceeds maximum size of 5 MiB",
        ));
    }
    let sha256 = validate_sha256_hex(&req.sha256)?;
    if let Some(w) = req.width {
        if w == 0 || w > MAX_MEDIA_DIMENSION {
            return Err(ApiError::bad_request(
                "dimensions_exceeded",
                "Declared image width is out of range",
            ));
        }
    }
    if let Some(h) = req.height {
        if h == 0 || h > MAX_MEDIA_DIMENSION {
            return Err(ApiError::bad_request(
                "dimensions_exceeded",
                "Declared image height is out of range",
            ));
        }
    }

    let object_key =
        state
            .media
            .build_object_key(req.visibility, &user.user_id, &media_id, &req.mime_type)?;
    state
        .store
        .create_pending_media(&CreatePendingMediaInput {
            id: media_id.clone(),
            owner_user_id: user.user_id,
            visibility: req.visibility,
            object_key,
            mime_type: req.mime_type.clone(),
            sha256,
            size_bytes: req.size_bytes,
            width: req.width,
            height: req.height,
            chart_meta: req.chart_meta,
            created_at_ms: now_ms(),
        })
        .await?;

    let signed = state
        .media
        .sign_upload_url(&media_id, MEDIA_UPLOAD_TTL_SECS, now_secs())?;
    let mut upload_headers = BTreeMap::new();
    upload_headers.insert("Content-Type".to_string(), req.mime_type);

    Ok(Json(PresignUploadResponse {
        media_id,
        upload_url: signed.url,
        upload_method: "PUT".to_string(),
        upload_headers,
        expires_at_ms: signed.expires_at_ms,
    }))
}

pub async fn upload_media(
    State(state): State<Arc<AppState>>,
    Path(media_id_raw): Path<String>,
    Query(query): Query<SignedMediaQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    state.media.verify_signed_url(
        MediaUrlOp::Upload,
        &media_id_raw,
        query.exp,
        &query.sig,
        now_secs(),
    )?;
    if body.len() > MAX_MEDIA_BYTES {
        return Err(ApiError::payload_too_large(
            "Image exceeds maximum size of 5 MiB",
        ));
    }

    let media_id = validate_uuid(&media_id_raw)?.hyphenated().to_string();
    let _media_lock = state.media_locks.acquire(&media_id).await;
    let record = state
        .store
        .get_media(&media_id)
        .await?
        .ok_or_else(|| ApiError::not_found("Media not found"))?;
    if record.status == MediaStatus::Ready {
        return Err(ApiError::conflict(
            "media_immutable",
            "Media asset is already committed",
        ));
    }

    state.media.write_object(&record.object_key, &body).await?;
    Ok(Json(json!({
        "uploaded": true,
        "mediaId": media_id,
        "sizeBytes": body.len(),
    })))
}

pub async fn commit_media(
    State(state): State<Arc<AppState>>,
    Path(media_id_raw): Path<String>,
    headers: HeaderMap,
    Query(query): Query<CommitMediaQuery>,
) -> Result<Json<CommitMediaResponse>, ApiError> {
    let auth_path = format!("/api/v1/media/{media_id_raw}/commit");
    let user = authenticate(&state, "POST", &auth_path, &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::Media, &user.user_id)?;

    let media_id = validate_uuid(&media_id_raw)?.hyphenated().to_string();
    let _media_lock = state.media_locks.acquire(&media_id).await;
    let record = state
        .store
        .get_media(&media_id)
        .await?
        .ok_or_else(|| ApiError::not_found("Media not found"))?;
    if record.owner_user_id != user.user_id {
        return Err(ApiError::forbidden("Media belongs to another user"));
    }

    let device_id = origin_device_id(&headers, query.origin_device_id.as_deref());
    let ts = now_ms();

    if record.status == MediaStatus::Ready {
        if let (Some(width), Some(height)) = (record.width, record.height) {
            let res = state
                .store
                .commit_media_ready(&CommitMediaInput {
                    media_id,
                    user_id: user.user_id,
                    width,
                    height,
                    size_bytes: record.size_bytes,
                    sha256: record.sha256,
                    origin_device_id: device_id,
                    now_ms: ts,
                })
                .await?;
            return Ok(Json(res.response));
        }
    }

    let bytes = state.media.read_object(&record.object_key).await?;
    let (width, height) =
        match inspect_and_validate_image(&bytes, &record.mime_type, &record.sha256) {
            Ok(dims) => dims,
            Err(err) => {
                let _ = state.media.delete_object(&record.object_key).await;
                return Err(err.into());
            }
        };
    if bytes.len() as u64 != record.size_bytes {
        let _ = state.media.delete_object(&record.object_key).await;
        return Err(ApiError::bad_request(
            "size_mismatch",
            "Uploaded image byte length does not match declared sizeBytes",
        ));
    }

    let res = state
        .store
        .commit_media_ready(&CommitMediaInput {
            media_id: media_id.clone(),
            user_id: user.user_id.clone(),
            width,
            height,
            size_bytes: bytes.len() as u64,
            sha256: record.sha256,
            origin_device_id: device_id.clone(),
            now_ms: ts,
        })
        .await?;
    drop(_media_lock);
    if res.applied {
        publish_change(
            &state,
            &user.user_id,
            res.response.server_seq,
            SyncEntityType::Media,
            media_id,
            device_id,
            ts,
        );
    }
    Ok(Json(res.response))
}

pub async fn get_media_metadata(
    State(state): State<Arc<AppState>>,
    Path(media_id_raw): Path<String>,
    headers: HeaderMap,
) -> Result<Json<MediaMetadataResponse>, ApiError> {
    let auth_path = format!("/api/v1/media/{media_id_raw}");
    let user = authenticate(&state, "GET", &auth_path, &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let media_id = validate_uuid(&media_id_raw)?.hyphenated().to_string();
    let record = state
        .store
        .get_media(&media_id)
        .await?
        .ok_or_else(|| ApiError::not_found("Media not found"))?;
    if record.owner_user_id != user.user_id
        && !(record.visibility == MediaVisibility::Community && record.status == MediaStatus::Ready)
    {
        return Err(ApiError::forbidden("Media belongs to another user"));
    }

    let signed = state
        .media
        .sign_download_url(&media_id, MEDIA_DOWNLOAD_TTL_SECS, now_secs())?;
    Ok(Json(MediaMetadataResponse {
        media_id: record.id,
        mime_type: record.mime_type,
        size_bytes: record.size_bytes,
        width: record.width,
        height: record.height,
        sha256: record.sha256,
        chart_meta: record.chart_meta,
        download_url: signed.url,
        expires_at_ms: signed.expires_at_ms,
    }))
}

pub async fn download_media(
    State(state): State<Arc<AppState>>,
    Path(media_id_raw): Path<String>,
    Query(query): Query<SignedMediaQuery>,
) -> Result<Response, ApiError> {
    state.media.verify_signed_url(
        MediaUrlOp::Download,
        &media_id_raw,
        query.exp,
        &query.sig,
        now_secs(),
    )?;

    let media_id = validate_uuid(&media_id_raw)?.hyphenated().to_string();
    let record = state
        .store
        .get_media(&media_id)
        .await?
        .ok_or_else(|| ApiError::not_found("Media not found"))?;
    if record.status != MediaStatus::Ready {
        return Err(ApiError::not_found("Media is not ready for download"));
    }

    let bytes = state.media.read_object(&record.object_key).await?;
    let cache_control = match record.visibility {
        MediaVisibility::Private => "private, max-age=3600",
        MediaVisibility::Community => "public, immutable",
    };

    let mut resp = (StatusCode::OK, bytes).into_response();
    if let Ok(ct) = HeaderValue::from_str(&record.mime_type) {
        resp.headers_mut().insert(CONTENT_TYPE, ct);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    resp.headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(resp)
}
