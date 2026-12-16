//! Guarded writes to regular text files on the shown worktree side.
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex;

use super::edit_metadata;

use super::{ApiDeps, ApiError, ApiResult, body, query};
use crate::git::WORKTREE;

static EDIT_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Deserialize)]
struct EditQuery {
    path: String,
}
#[derive(Deserialize)]
struct EditRequest {
    path: String,
    original: String,
    identity: String,
    contents: String,
}

pub fn routes() -> Router<Arc<ApiDeps>> {
    Router::new().route("/api/edit", get(load).put(save))
}

async fn target(d: &ApiDeps, path: &str) -> ApiResult<PathBuf> {
    let snap = d.session.snapshotter()?.current().await?;
    if snap.new_sha != WORKTREE || !snap.tree.iter().any(|p| p == path) {
        return Err(ApiError::bad_request("File is not on the shown working tree"));
    }
    let relative = Path::new(path);
    if relative.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(ApiError::bad_request("Invalid file path"));
    }
    let mut absolute = d.session.repo.root.clone();
    for component in relative.components() {
        absolute.push(component);
        let metadata = tokio::fs::symlink_metadata(&absolute).await.map_err(io_error)?;
        if metadata.file_type().is_symlink() {
            return Err(ApiError::bad_request("Symbolic links cannot be edited"));
        }
    }
    let meta = tokio::fs::metadata(&absolute).await.map_err(io_error)?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err(ApiError::bad_request("File is not a writable regular file"));
    }
    Ok(absolute)
}

fn io_error(e: std::io::Error) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, e.to_string())
}

fn read_text(bytes: Vec<u8>) -> ApiResult<String> {
    if bytes.contains(&0) || bytes.len() > 400_000 {
        return Err(ApiError::bad_request("File is binary or too large to edit"));
    }
    let text = String::from_utf8(bytes).map_err(|_| ApiError::bad_request("File is not UTF-8"))?;
    if text.replace("\r\n", "").contains('\r') || (text.contains("\r\n") && text.replace("\r\n", "").contains('\n')) {
        return Err(ApiError::bad_request("Mixed or unsupported line endings"));
    }
    Ok(text)
}

fn options() -> tokio::fs::OpenOptions {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true).write(true);
    #[cfg(target_os = "linux")]
    options.custom_flags(libc::O_NOFOLLOW);
    options
}

async fn load(State(d): State<Arc<ApiDeps>>, RawQuery(raw): RawQuery) -> ApiResult {
    let q: EditQuery = query(raw.as_deref())?;
    let _lock = EDIT_LOCK.lock().await;
    let path = target(&d, &q.path).await?;
    let mut file = options().open(path).await.map_err(io_error)?;
    let meta = edit_metadata::check(&file).await?;
    edit_metadata::attributes(&file)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).await.map_err(io_error)?;
    let contents = read_text(bytes)?;
    Ok(Json(serde_json::json!({ "contents": contents, "identity": edit_metadata::identity(&meta) })).into_response())
}

async fn save(State(d): State<Arc<ApiDeps>>, raw: Bytes) -> ApiResult {
    let req: EditRequest = body(&raw)?;
    let _lock = EDIT_LOCK.lock().await;
    let lock = d.session.repo.git_dir.join("diffle/edit");
    crate::persist::with_file_lock(&lock, || async { Ok(save_locked(&d, req).await) }).await?
}

async fn save_locked(d: &Arc<ApiDeps>, req: EditRequest) -> ApiResult {
    let path = target(d, &req.path).await?;
    if req.contents.contains(['\r', '\0']) || req.contents.len() > 400_000 {
        return Err(ApiError::bad_request("Unsupported contents"));
    }
    let options = options();
    let mut original = options.open(&path).await.map_err(io_error)?;
    let meta = edit_metadata::check(&original).await?;
    let attributes = edit_metadata::attributes(&original)?;
    let mut bytes = Vec::new();
    original.read_to_end(&mut bytes).await.map_err(io_error)?;
    if bytes != req.original.as_bytes() || edit_metadata::identity(&meta) != req.identity {
        return Err(ApiError(StatusCode::CONFLICT, "File changed on disk; your draft was kept".into()));
    }
    // Reject an unsupported source even if a caller bypassed the editor's load request.
    read_text(bytes.clone())?;
    let contents = if req.original.contains("\r\n") { req.contents.replace('\n', "\r\n") } else { req.contents };
    let tmp = path.with_file_name(format!(".diffle-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result: ApiResult<String> = async {
        let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await.map_err(io_error)?;
        let created = edit_metadata::check(&out).await?;
        if !edit_metadata::preserves_owner(&meta, &created) {
            return Err(ApiError::bad_request("Cannot preserve file owner and group"));
        }
        tokio::io::AsyncWriteExt::write_all(&mut out, contents.as_bytes()).await.map_err(io_error)?;
        out.set_permissions(meta.permissions()).await.map_err(io_error)?;
        out.sync_all().await.map_err(io_error)?;
        let final_meta = edit_metadata::check(&out).await?;
        if !edit_metadata::preserves_owner(&meta, &final_meta)
            || !edit_metadata::preserves_permissions(&meta, &final_meta)
        {
            return Err(ApiError::bad_request("Cannot preserve file ownership or permissions"));
        }
        if edit_metadata::attributes(&out)? != attributes {
            return Err(ApiError::bad_request("Cannot preserve extended attributes or ACLs"));
        }
        // The lock coordinates Diffle processes; arbitrary external writers can still race the final rename.
        let current_path = target(d, &req.path).await?;
        let mut current = options.open(&current_path).await.map_err(io_error)?;
        let current_meta = edit_metadata::check(&current).await?;
        let mut current_bytes = Vec::new();
        current.read_to_end(&mut current_bytes).await.map_err(io_error)?;
        if current_path != path
            || !edit_metadata::same(&meta, &current_meta)
            || current_bytes != bytes
            || edit_metadata::attributes(&current)? != attributes
        {
            return Err(ApiError(StatusCode::CONFLICT, "File changed on disk; your draft was kept".into()));
        }
        drop(current);
        drop(original);
        tokio::fs::rename(&tmp, &path).await.map_err(io_error)?;
        let new_identity = edit_metadata::identity(&out.metadata().await.map_err(io_error)?);
        Ok(new_identity)
    }
    .await;
    let identity = match result {
        Ok(identity) => identity,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
    };
    d.session.refresh().await;
    Ok(Json(serde_json::json!({ "contents": contents, "identity": identity })).into_response())
}
