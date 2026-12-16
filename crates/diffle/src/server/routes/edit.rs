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
use tokio::sync::Mutex;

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

async fn read_text(path: &Path) -> ApiResult<String> {
    let bytes = tokio::fs::read(path).await.map_err(io_error)?;
    if bytes.contains(&0) || bytes.len() > 400_000 {
        return Err(ApiError::bad_request("File is binary or too large to edit"));
    }
    let text = String::from_utf8(bytes).map_err(|_| ApiError::bad_request("File is not UTF-8"))?;
    if text.replace("\r\n", "").contains('\r') || (text.contains("\r\n") && text.replace("\r\n", "").contains('\n')) {
        return Err(ApiError::bad_request("Mixed or unsupported line endings"));
    }
    Ok(text)
}

async fn load(State(d): State<Arc<ApiDeps>>, RawQuery(raw): RawQuery) -> ApiResult {
    let q: EditQuery = query(raw.as_deref())?;
    let _lock = EDIT_LOCK.lock().await;
    let path = target(&d, &q.path).await?;
    Ok(Json(serde_json::json!({ "contents": read_text(&path).await? })).into_response())
}

async fn save(State(d): State<Arc<ApiDeps>>, raw: Bytes) -> ApiResult {
    let req: EditRequest = body(&raw)?;
    let _lock = EDIT_LOCK.lock().await;
    let path = target(&d, &req.path).await?;
    if read_text(&path).await? != req.original {
        return Err(ApiError(StatusCode::CONFLICT, "File changed on disk; your draft was kept".into()));
    }
    if req.contents.contains(['\r', '\0']) || req.contents.len() > 400_000 {
        return Err(ApiError::bad_request("Unsupported contents"));
    }
    let contents = if req.original.contains("\r\n") { req.contents.replace('\n', "\r\n") } else { req.contents };
    let meta = tokio::fs::metadata(&path).await.map_err(io_error)?;
    drop(tokio::fs::OpenOptions::new().write(true).open(&path).await.map_err(io_error)?);
    let tmp = path.with_file_name(format!(".diffle-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = async {
        let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await?;
        tokio::fs::set_permissions(&tmp, meta.permissions()).await?;
        tokio::io::AsyncWriteExt::write_all(&mut out, contents.as_bytes()).await?;
        out.sync_all().await?;
        drop(out);
        // Recheck immediately before replacement, including the current review and path.
        if target(&d, &req.path).await.map_err(|e| std::io::Error::other(e.1))? != path
            || tokio::fs::read(&path).await? != req.original.as_bytes()
        {
            return Err(std::io::Error::other("File or review changed; your draft was kept"));
        }
        tokio::fs::rename(&tmp, &path).await
    }
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(io_error(e));
    }
    d.session.refresh().await;
    Ok(Json(serde_json::json!({ "contents": contents })).into_response())
}
